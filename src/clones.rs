//! The exact-token clone inventory behind `token_clones`.
//!
//! Each Rust and Python file becomes token words (see [`crate::tokens`]), split into streams
//! wherever the code changes between production and test, so a copy never spans the two. Every
//! run of `tokens` words is fingerprinted with a rolling hash, and winnowing picks the anchors:
//! the least fingerprint of each `window` consecutive ones, per stream. A common run of
//! `tokens + window - 1` words is sure to share an anchor; shorter ones may. Every place an
//! anchor occurs is a candidate, and candidates whose words are equal, in the same language,
//! form a group: the fingerprint only finds them, so a hash collision cannot make a copy.
//!
//! Identifiers, literals and operators are kept as written, so this finds copies, not code
//! that is equivalent under renaming.

use std::collections::{HashMap, HashSet, VecDeque};

use blake2::digest::consts::U8;
use blake2::{Blake2b, Digest};
use tree_sitter::Parser;

use crate::config::{Config, TokenClones};
use crate::error::Refusal;
use crate::readings::Reading;
use crate::tokens::{self, Unreadable, Word};
use crate::tree::Tree;

/// The rolling hash's base.
const BASE: u64 = 1_000_003;

/// What the inventory will read before it gives up: an inventory past one of these is
/// incomplete, and an incomplete inventory is no reading.
#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub files: usize,
    pub bytes: u64,
    pub file_bytes: u64,
    pub tokens: usize,
    pub groups: usize,
    pub members: usize,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            files: 5_000,
            bytes: 64 * 1024 * 1024,
            file_bytes: 4 * 1024 * 1024,
            tokens: 8_000_000,
            groups: 20_000,
            members: 100_000,
        }
    }
}

/// A file to read: its path, which names its language, and its text.
#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    pub path: &'a str,
    pub text: &'a str,
}

/// One copy in a group: the source it is in, by index, and its first and last token's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub source: usize,
    pub line: u32,
    pub end_line: u32,
}

/// The groups the inventory found: how many, and every member of every one.
#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub groups: u64,
    pub members: Vec<Member>,
}

/// One run of a file's words, all production code or all test code.
struct Stream {
    source: usize,
    rust: bool,
    words: Vec<u32>,
    lines: Vec<u32>,
}

/// The token words of every source, interned, and the streams they fall into.
#[derive(Default)]
struct Streams {
    vocabulary: HashMap<String, u32>,
    runs: Vec<Stream>,
    tokens: usize,
}

/// `token_clones`: the share of in-scope lines inside a clone group's member, with every line
/// of an excluded file the tree holds counted as copied; and the number of groups. A source the
/// inventory cannot read leaves the reading missing, with the reason.
///
/// # Errors
///
/// Refuses when the Rust grammar built into this tool does not load.
pub fn reading(tree: &Tree, config: &Config) -> Result<(Reading, Option<u64>), Refusal> {
    read_with(tree, config, tokens::rust::parser(), Bounds::default())
}

/// [`reading`] with the parser and bounds given, so a test can hand it a grammar that failed to
/// load, or bounds a small tree reaches.
fn read_with(
    tree: &Tree,
    config: &Config,
    parser: Result<Parser, Refusal>,
    bounds: Bounds,
) -> Result<(Reading, Option<u64>), Refusal> {
    let mut parser = parser?;
    let settings = config.token_clones();
    let files: Vec<&str> = tree
        .files()
        .filter(|p| settings.scope.is_match(p) && !config.paths().exclude.is_match(p))
        .filter(|p| language(p).is_some())
        .collect();
    let whole = files.iter().map(|p| count(tree.lines(p).count())).sum();
    // Every exclusion the tree holds counts toward the bounds, since its lines count as copied,
    // even one `paths.exclude` keeps out of the whole.
    let hidden = settings
        .exclusions
        .keys()
        .map(String::as_str)
        .filter(|p| tree.contains(p) && !files.contains(p));
    let sources: Vec<Source<'_>> = files
        .iter()
        .copied()
        .chain(hidden)
        .map(|p| Source {
            path: p,
            text: tree.text(p),
        })
        .collect();
    let found = match inventory(&mut parser, &sources, settings, bounds) {
        Ok(found) => found,
        Err(reason) => return Ok((Reading::Missing { reason }, None)),
    };
    let mut covered: HashSet<(usize, u32)> = HashSet::new();
    for member in &found.members {
        covered.extend((member.line..=member.end_line).map(|line| (member.source, line)));
    }
    let excluded: u64 = settings
        .exclusions
        .keys()
        .filter(|p| tree.contains(p))
        .map(|p| count(tree.lines(p).count()))
        .sum();
    let part = count(covered.len()) + excluded;
    Ok((Reading::share(part, whole, 100.0), Some(found.groups)))
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// `Some(true)` for Rust, `Some(false)` for Python, by the path's extension.
fn language(path: &str) -> Option<bool> {
    if crate::readings::has_extension(path, "rs") {
        Some(true)
    } else if crate::readings::has_extension(path, "py") {
        Some(false)
    } else {
        None
    }
}

/// The clone groups among `sources`, read with `parser`. A source named in
/// `settings.exclusions` counts toward the files and bytes bounds but is not read.
///
/// # Errors
///
/// Returns why there is no inventory: a source past a bound, one under a directory named
/// `vendor`, `vendored` or `generated`, one with a generated-code header, one that does not
/// tokenize, or more tokens, groups or members than `bounds` allows.
pub fn inventory(
    parser: &mut Parser,
    sources: &[Source<'_>],
    settings: &TokenClones,
    bounds: Bounds,
) -> Result<Inventory, String> {
    check_sizes(sources, bounds)?;
    let streams = streams(parser, sources, settings, bounds)?;
    let codes = codes(&streams.vocabulary);
    groups(&streams.runs, settings, &codes, bounds)
}

/// The groups among `runs`: every place a selected anchor occurs, grouped by its exact words.
fn groups(
    runs: &[Stream],
    settings: &TokenClones,
    codes: &[u64],
    bounds: Bounds,
) -> Result<Inventory, String> {
    let selected = anchors(runs, settings, codes);
    let mut hits: HashMap<(bool, u64), Vec<(usize, usize)>> = HashMap::new();
    for (index, stream) in runs.iter().enumerate() {
        for (position, value) in fingerprints(&stream.words, settings.tokens, codes)
            .into_iter()
            .enumerate()
        {
            if selected.contains(&(stream.rust, value)) {
                hits.entry((stream.rust, value))
                    .or_default()
                    .push((index, position));
            }
        }
    }
    let mut found = Inventory::default();
    for locations in hits.values().filter(|locations| locations.len() > 1) {
        let mut exact: HashMap<&[u32], Vec<(usize, usize)>> = HashMap::new();
        for &(index, position) in locations {
            let words = &runs[index].words[position..position + settings.tokens];
            exact.entry(words).or_default().push((index, position));
        }
        for members in exact.values().filter(|members| members.len() > 1) {
            if count(found.members.len() + members.len()) > count(bounds.members)
                || found.groups >= count(bounds.groups)
            {
                return Err(format!(
                    "more than {} clone groups or {} members: the inventory is incomplete",
                    bounds.groups, bounds.members
                ));
            }
            found.groups += 1;
            found
                .members
                .extend(members.iter().map(|&(index, position)| {
                    let stream = &runs[index];
                    Member {
                        source: stream.source,
                        line: stream.lines[position],
                        end_line: stream.lines[position + settings.tokens - 1],
                    }
                }));
        }
    }
    Ok(found)
}

fn check_sizes(sources: &[Source<'_>], bounds: Bounds) -> Result<(), String> {
    if sources.len() > bounds.files {
        return Err(format!(
            "{} files to read, more than {}: the inventory is incomplete",
            sources.len(),
            bounds.files
        ));
    }
    let mut total: u64 = 0;
    for source in sources {
        let bytes = count(source.text.len());
        if bytes > bounds.file_bytes {
            return Err(format!(
                "{} holds {bytes} bytes, more than {}: the inventory is incomplete",
                source.path, bounds.file_bytes
            ));
        }
        total = total.saturating_add(bytes);
    }
    if total > bounds.bytes {
        return Err(format!(
            "the files hold {total} bytes, more than {}: the inventory is incomplete",
            bounds.bytes
        ));
    }
    Ok(())
}

/// Every source's words, split into streams where production code turns to test code or back.
fn streams(
    parser: &mut Parser,
    sources: &[Source<'_>],
    settings: &TokenClones,
    bounds: Bounds,
) -> Result<Streams, String> {
    let mut out = Streams::default();
    for (index, source) in sources.iter().enumerate() {
        let Some(rust) = language(source.path) else {
            continue;
        };
        if settings.exclusions.contains_key(source.path) {
            continue;
        }
        if source
            .path
            .split('/')
            .any(|part| matches!(part, "vendor" | "vendored" | "generated"))
        {
            return Err(format!(
                "{} looks vendored or generated: name it in token_clones.exclusions or \
                 paths.exclude",
                source.path
            ));
        }
        let words = if rust {
            tokens::rust::words(parser, source.text)
        } else {
            tokens::python_words(source.text, &settings.fixture_names)
        };
        let words = words.map_err(|Unreadable { line, what }| {
            format!("{}:{line} {what}: the inventory is incomplete", source.path)
        })?;
        let whole_file = settings.fixture_paths.is_match(source.path);
        out.add(index, rust, whole_file, words);
        if out.tokens > bounds.tokens {
            return Err(format!(
                "more than {} tokens: the inventory is incomplete",
                bounds.tokens
            ));
        }
    }
    Ok(out)
}

impl Streams {
    fn add(&mut self, source: usize, rust: bool, whole_file: bool, words: Vec<Word>) {
        let mut fixture = None;
        for word in words {
            let test = whole_file || word.fixture;
            if fixture != Some(test) {
                fixture = Some(test);
                self.runs.push(Stream {
                    source,
                    rust,
                    words: Vec::new(),
                    lines: Vec::new(),
                });
            }
            let next = u32::try_from(self.vocabulary.len()).unwrap_or(u32::MAX);
            let id = *self.vocabulary.entry(word.word).or_insert(next);
            if let Some(stream) = self.runs.last_mut() {
                stream.words.push(id);
                stream.lines.push(word.line);
            }
            self.tokens += 1;
        }
    }
}

/// Each interned word's code, by its id.
fn codes(vocabulary: &HashMap<String, u32>) -> Vec<u64> {
    let mut codes = vec![0; vocabulary.len()];
    for (word, &id) in vocabulary {
        if let Some(slot) = usize::try_from(id).ok().and_then(|id| codes.get_mut(id)) {
            *slot = code(word);
        }
    }
    codes
}

/// A word's code: its `BLAKE2b` digest at an eight-byte output size, read big-endian, as the
/// original's `hashlib.blake2b(word, digest_size=8)` gave it.
#[must_use]
pub fn code(word: &str) -> u64 {
    let digest = Blake2b::<U8>::digest(word.as_bytes());
    let mut bytes = [0_u8; 8];
    bytes.copy_from_slice(&digest);
    u64::from_be_bytes(bytes)
}

/// The rolling hash of each run of `width` words, by its first word's position, mod 2^64.
fn fingerprints(words: &[u32], width: usize, codes: &[u64]) -> Vec<u64> {
    if words.len() < width || width == 0 {
        return Vec::new();
    }
    let value_of = |id: u32| {
        usize::try_from(id)
            .ok()
            .and_then(|id| codes.get(id))
            .copied()
            .unwrap_or(0)
    };
    let factor = BASE.wrapping_pow(u32::try_from(width - 1).unwrap_or(u32::MAX));
    let mut value = words[..width].iter().fold(0_u64, |acc, &id| {
        acc.wrapping_mul(BASE).wrapping_add(value_of(id))
    });
    let mut out = Vec::with_capacity(words.len() - width + 1);
    out.push(value);
    for end in width..words.len() {
        value = value
            .wrapping_sub(value_of(words[end - width]).wrapping_mul(factor))
            .wrapping_mul(BASE)
            .wrapping_add(value_of(words[end]));
        out.push(value);
    }
    out
}

/// Winnowing: per stream, the least fingerprint of every `window` consecutive ones, the
/// leftmost on a tie, and the least of a stream's last ones, so a short stream still gives one.
fn anchors(streams: &[Stream], settings: &TokenClones, codes: &[u64]) -> HashSet<(bool, u64)> {
    let span = settings.window.max(1);
    let mut selected = HashSet::new();
    for stream in streams {
        let mut queue: VecDeque<(usize, u64)> = VecDeque::new();
        for (position, value) in fingerprints(&stream.words, settings.tokens, codes)
            .into_iter()
            .enumerate()
        {
            while queue.back().is_some_and(|&(_, last)| last > value) {
                queue.pop_back();
            }
            queue.push_back((position, value));
            while queue
                .front()
                .is_some_and(|&(first, _)| first + span <= position)
            {
                queue.pop_front();
            }
            if position + 1 >= span
                && let Some(&(_, least)) = queue.front()
            {
                selected.insert((stream.rust, least));
            }
        }
        if let Some(&(_, least)) = queue.front() {
            selected.insert((stream.rust, least));
        }
    }
    selected
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Stream, groups, read_with};
    use crate::config::{Config, TokenClones};
    use crate::error::Refusal;
    use crate::readings::Reading;
    use crate::tree::Tree;

    /// A grammar that does not load is this tool's defect: the run refuses, rather than the
    /// metric reading as missing as though the repository were unreadable.
    #[test]
    fn a_grammar_that_does_not_load_refuses() {
        let tree = Tree::from_texts("0", 0, &[("src/a.rs", "fn a() {}\n")]);
        let broken = Err(Refusal::Grammar {
            language: "Rust",
            detail: "version 0".to_owned(),
        });
        let got = read_with(&tree, &Config::default(), broken, Bounds::default());
        assert!(
            matches!(got, Err(Refusal::Grammar { .. })),
            "not refused: {got:?}"
        );
    }

    /// An excluded file is not read, but it is still one of the files and bytes the bounds
    /// count, as in the original: an inventory past a bound only because of one is incomplete.
    #[test]
    fn an_excluded_file_counts_toward_the_bounds() {
        let tree = Tree::from_texts(
            "0",
            0,
            &[("src/a.rs", "fn a() {}\n"), ("src/gen.rs", "not rust {{\n")],
        );
        let config = Config::parse(
            "[token_clones.exclusions]\n\"src/gen.rs\" = \"generated\"\n",
            "test",
        )
        .unwrap_or_else(|e| unreachable!("{e}"));
        let read = |bounds: Bounds| {
            let parser = crate::tokens::rust::parser();
            read_with(&tree, &config, parser, bounds).map(|(reading, _)| reading)
        };
        let at = Bounds {
            files: 2,
            bytes: 22,
            ..Bounds::default()
        };
        assert!(
            matches!(read(at), Ok(Reading::Value { .. })),
            "{:?}",
            read(at)
        );
        for past in [Bounds { files: 1, ..at }, Bounds { bytes: 21, ..at }] {
            let got = read(past);
            assert!(
                matches!(&got, Ok(Reading::Missing { reason }) if reason.contains("incomplete")),
                "{past:?}: {got:?}"
            );
        }
    }

    #[test]
    fn an_exclusion_the_whole_leaves_out_still_counts_toward_the_bounds() {
        let tree = Tree::from_texts(
            "0",
            0,
            &[("src/a.rs", "fn a() {}\n"), ("vendor/big.py", "x = 1\n")],
        );
        let config = Config::parse(
            "[token_clones]\nscope = [\"**/*.rs\", \"**/*.py\"]\n\
             [token_clones.exclusions]\n\"vendor/big.py\" = \"vendored\"\n",
            "test",
        )
        .unwrap_or_else(|e| unreachable!("{e}"));
        let read = |bounds: Bounds| {
            let parser = crate::tokens::rust::parser();
            read_with(&tree, &config, parser, bounds).map(|(reading, _)| reading)
        };
        let fits = Bounds {
            files: 2,
            ..Bounds::default()
        };
        assert!(
            matches!(read(fits), Ok(Reading::Value { .. })),
            "{:?}",
            read(fits)
        );
        let past = Bounds { files: 1, ..fits };
        let got = read(past);
        assert!(
            matches!(&got, Ok(Reading::Missing { reason }) if reason.contains("incomplete")),
            "{got:?}"
        );
    }

    fn run(source: usize, words: Vec<u32>) -> Stream {
        let lines = (1..).take(words.len()).collect();
        Stream {
            source,
            rust: true,
            words,
            lines,
        }
    }

    /// With every word's code zero, every fingerprint collides: only the exact words can tell
    /// two runs apart, and two runs that differ in one word are no group.
    #[test]
    fn a_fingerprint_collision_is_not_a_copy() {
        let settings = TokenClones {
            tokens: 40,
            window: 1,
            ..TokenClones::default()
        };
        let first: Vec<u32> = (0..40).collect();
        let mut second = first.clone();
        second[39] = 99;
        let codes = vec![0; 100];
        let runs = [run(0, first.clone()), run(1, second)];
        let found = groups(&runs, &settings, &codes, Bounds::default());
        assert_eq!(found.map(|f| f.groups), Ok(0));
        let runs = [run(0, first.clone()), run(1, first)];
        let found = groups(&runs, &settings, &codes, Bounds::default());
        assert_eq!(found.map(|f| (f.groups, f.members.len())), Ok((1, 2)));
    }
}
