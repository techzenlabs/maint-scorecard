//! Each metric's reading from a tree and its history.
//!
//! A reading is a value with the counts it came from, or the reason there is none. A share whose
//! whole is empty reads 0, since nothing was there to be bad. A ratio that can exceed any bound
//! (configuration comments per line, tooling per product line) reads 0 when both sides are
//! empty too, but has no reading when only its denominator is: comments with no configuration,
//! or tooling with no product, is a value no band can place. A missing reading leaves the run
//! without a score rather than a guess.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use regex::Regex;

use crate::config::{Config, PathSet, Thresholds, WindowFamily};
use crate::disk::Disk;
use crate::error::Refusal;
use crate::history::History;
use crate::lizard::{self, Function, Lizard, Outcome};
use crate::metric::Metric;
use crate::outside;
use crate::tree::{Tree, nonblank};

#[derive(Clone, Debug, PartialEq)]
pub enum Reading {
    /// A value with the counts behind it; a plain count has no denominator.
    Value {
        value: f64,
        numerator: u64,
        denominator: Option<u64>,
    },
    Missing {
        reason: String,
    },
}

impl Reading {
    pub(crate) fn count(n: u64) -> Self {
        Self::Value {
            value: as_f64(n),
            numerator: n,
            denominator: None,
        }
    }

    /// `scale × part / whole`; an empty whole reads 0.
    pub(crate) fn share(part: u64, whole: u64, scale: f64) -> Self {
        let value = if whole == 0 {
            0.0
        } else {
            scale * as_f64(part) / as_f64(whole)
        };
        Self::Value {
            value,
            numerator: part,
            denominator: Some(whole),
        }
    }

    /// `part / whole`; both empty reads 0, and an empty whole under a part has no reading.
    fn ratio(part: u64, whole: u64, empty: &str) -> Self {
        if whole == 0 && part == 0 {
            return Self::share(0, 0, 1.0);
        }
        if whole == 0 {
            return Self::Missing {
                reason: empty.to_owned(),
            };
        }
        Self::Value {
            value: as_f64(part) / as_f64(whole),
            numerator: part,
            denominator: Some(whole),
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "line and word counts stay far below 2^52"
)]
fn as_f64(n: u64) -> f64 {
    n as f64
}

pub(crate) fn len(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

/// The tree's paths a measurement may read: in `set` and not excluded.
pub(crate) fn select<'a>(
    tree: &'a Tree,
    config: &'a Config,
    set: &'a PathSet,
) -> impl Iterator<Item = &'a str> {
    tree.files()
        .filter(move |p| set.is_match(p) && !config.paths().exclude.is_match(p))
}

/// The facts the readings share and the report draws: per sized file, its nonblank lines and
/// how many of the window's commits touched it.
#[derive(Debug, Default)]
pub struct Facts {
    pub sizes: BTreeMap<String, u64>,
    pub touches: HashMap<String, u64>,
}

impl Facts {
    #[must_use]
    pub fn gather(tree: &Tree, config: &Config, history: &History) -> Self {
        let sizes = select(tree, config, &config.paths().sized)
            .map(|p| (p.to_owned(), tree.nonblank(p)))
            .collect();
        let mut touches: HashMap<String, u64> = HashMap::new();
        for path in history.commits.iter().flatten() {
            *touches.entry(path.clone()).or_default() += 1;
        }
        Self { sizes, touches }
    }
}

/// What every reading may read: the tree, its history, the configuration, the facts gathered
/// once from them, the commit on disk for a metric that runs an external tool, and lizard's
/// outcome, run by the first metric that reads it.
pub struct Inputs<'a> {
    pub tree: &'a Tree,
    pub history: &'a History,
    pub config: &'a Config,
    pub facts: &'a Facts,
    pub disk: &'a Disk<'a>,
    pub lizard: &'a Lizard,
}

/// The reading of one metric.
///
/// # Errors
///
/// Refuses when a metric's external tool fails: a failed reading is never a zero. The tool-free
/// metrics never refuse, save `token_clones` when the Rust grammar built into this tool does not
/// load; a source the token-clone inventory cannot read leaves that metric unread instead. The
/// outside ones are in [`outside`].
pub fn read(metric: Metric, inputs: &Inputs<'_>) -> Result<Reading, Refusal> {
    let Inputs {
        tree,
        history,
        config,
        facts,
        disk: _,
        lizard: _,
    } = *inputs;
    Ok(match metric {
        Metric::TokenClones => crate::clones::reading(tree, config)?.0,
        Metric::FlakeChecks => return outside::flake_checks(inputs),
        Metric::CiMinutes => return outside::ci_minutes(inputs),
        Metric::Orphans => return outside::orphans(inputs).map(|(reading, _)| reading),
        Metric::WindowClones => window_clones(tree, config),
        Metric::ComplexFunctions => match functions(inputs)? {
            Ok(functions) => {
                complex_functions(functions, config.thresholds().complex_function_ccn)?
            }
            Err(missing) => missing,
        },
        Metric::LargeFiles => large_files(facts, config.thresholds().large_file_lines),
        Metric::Hotspots => match functions(inputs)? {
            Ok(functions) => {
                Reading::count(len(hotspot_files(tree, config, facts, functions).len()))
            }
            Err(missing) => missing,
        },
        Metric::IssueCitations => issue_citations(tree, config),
        Metric::ConfigComments => config_comments(tree, config),
        Metric::DocWords => Reading::count(words(tree, docs(tree, config))),
        Metric::AgentFileWords => Reading::count(words(
            tree,
            select(tree, config, &config.paths().agent_files),
        )),
        Metric::StaleDocPaths => stale_doc_paths(tree, config),
        Metric::ToolingRatio => tooling_ratio(tree, config),
        Metric::ProcessCommits => process_commits(history, config),
        Metric::Suppressions => suppressions(tree, config),
    })
}

/// lizard's functions over the code files, or the reading a metric has without them.
fn functions<'a>(inputs: &Inputs<'a>) -> Result<Result<&'a [Function], Reading>, Refusal> {
    let Inputs {
        tree,
        config,
        disk,
        lizard,
        ..
    } = *inputs;
    let files: Vec<&str> = select(tree, config, &config.paths().code).collect();
    // A name git printed as invalid UTF-8 has no path lizard can be given, and its decoded form
    // can be another file's name, which the export holds, so the export check would pass it.
    if let Some(path) = files.iter().find(|path| tree.is_lossy(path)) {
        return Ok(Err(Reading::Missing {
            reason: format!(
                "{path:?} is the decoded name of a code file git printed as invalid UTF-8, \
                 which lizard cannot be given"
            ),
        }));
    }
    let timeout = Duration::from_secs(config.thresholds().lizard_timeout_seconds);
    Ok(match lizard.read(disk, &files, timeout)? {
        Outcome::Read { functions, .. } => Ok(functions),
        Outcome::Unread { reason } => Err(Reading::Missing {
            reason: reason.clone(),
        }),
    })
}

/// The share of function lines in functions over `threshold`. lizard's counts are summed as
/// printed, a negative one included; a sum below zero is output no share can be read from.
fn complex_functions(functions: &[Function], threshold: u64) -> Result<Reading, Refusal> {
    let sum = |complex_only: bool| {
        let lines: i64 = functions
            .iter()
            .filter(|f| !complex_only || f.ccn > threshold)
            .map(|f| f.nloc)
            .fold(0, i64::saturating_add);
        u64::try_from(lines)
            .map_err(|_| lizard::malformed(&format!("function lines summing to {lines}")))
    };
    Ok(Reading::share(sum(true)?, sum(false)?, 100.0))
}

/// The code files the window's commits changed at least `hotspot_commits` times whose functions
/// sum to a cyclomatic complexity of at least `hotspot_ccn`, sorted. Only the code files lizard
/// was given are candidates, so neither a zero threshold nor a busy document or deleted file
/// makes a hotspot of something that is not code in the tree.
#[must_use]
pub fn hotspot_files(
    tree: &Tree,
    config: &Config,
    facts: &Facts,
    functions: &[Function],
) -> Vec<String> {
    let Thresholds {
        hotspot_commits,
        hotspot_ccn,
        ..
    } = *config.thresholds();
    let ccn = lizard::ccn_by_path(functions);
    let mut files: Vec<String> = select(tree, config, &config.paths().code)
        .filter(|&path| {
            facts.touches.get(path).copied().unwrap_or(0) >= hotspot_commits
                && ccn.get(path).copied().unwrap_or(0) >= hotspot_ccn
        })
        .map(str::to_owned)
        .collect();
    files.sort_unstable();
    files
}

fn docs<'a>(tree: &'a Tree, config: &'a Config) -> impl Iterator<Item = &'a str> {
    select(tree, config, &config.paths().docs).filter(|p| !config.paths().docs_exclude.is_match(p))
}

#[must_use]
pub fn words<'a>(tree: &Tree, paths: impl Iterator<Item = &'a str>) -> u64 {
    paths
        .map(|p| len(tree.text(p).split_whitespace().count()))
        .sum()
}

fn window_clones(tree: &Tree, config: &Config) -> Reading {
    let width = config.thresholds().window_lines;
    let (mut repeated, mut total) = (0, 0);
    for family in config.window_families() {
        let (r, t) = family_windows(tree, config, family, width);
        repeated += r;
        total += t;
    }
    Reading::share(repeated, total, 100.0)
}

/// FNV-1a over `bytes`, continuing from `hash`: a stable, dependency-free key for bucketing.
fn fnv(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// One family's lines inside a repeated window, and its normalized lines.
///
/// Each window is bucketed by a hash of its lines' hashes, so memory grows with the number of
/// windows, not with their width; within a bucket, windows are compared line by line, so a
/// collision never counts two different windows as one.
fn family_windows(tree: &Tree, config: &Config, family: &WindowFamily, width: usize) -> (u64, u64) {
    let files: Vec<Vec<String>> = select(tree, config, &family.files)
        .map(|path| {
            tree.lines(path)
                .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|line| !line.is_empty() && !line.starts_with(&family.comment))
                .collect()
        })
        .collect();
    let mut buckets: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
    for (index, lines) in files.iter().enumerate() {
        let hashes: Vec<u64> = lines
            .iter()
            .map(|line| fnv(FNV_START, line.as_bytes()))
            .collect();
        for (start, window) in hashes.windows(width).enumerate() {
            let key = window
                .iter()
                .fold(FNV_START, |h, line| fnv(h, &line.to_le_bytes()));
            buckets.entry(key).or_default().push((index, start));
        }
    }
    let window = |(index, start): (usize, usize)| &files[index][start..start + width];
    let mut covered = BTreeSet::new();
    for places in buckets.values().filter(|places| places.len() > 1) {
        for &place in places {
            if places
                .iter()
                .any(|&other| other != place && window(other) == window(place))
            {
                covered.extend((place.1..place.1 + width).map(|line| (place.0, line)));
            }
        }
    }
    let total = files.iter().map(|lines| len(lines.len())).sum();
    (len(covered.len()), total)
}

fn large_files(facts: &Facts, threshold: u64) -> Reading {
    let total = facts.sizes.values().sum();
    let big = facts.sizes.values().filter(|&&n| n > threshold).sum();
    Reading::share(big, total, 100.0)
}

/// Whether `path` ends in `.ext`, in any case.
#[must_use]
pub fn has_extension(path: &str, ext: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(ext))
}

/// The comment marks a code file's line comments start with, by its extension.
fn comment_marks(path: &str) -> &'static [&'static str] {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("rs") => &["//"],
        Some("py" | "sh" | "nix" | "rb") => &["#"],
        _ => &["//", "/*", "*"],
    }
}

fn issue_citations(tree: &Tree, config: &Config) -> Reading {
    let (mut cited, mut comments) = (0, 0);
    for path in select(tree, config, &config.paths().code) {
        let marks = comment_marks(path);
        for line in tree.lines(path).map(str::trim) {
            if marks.iter().any(|mark| line.starts_with(mark)) {
                comments += 1;
                cited += u64::from(cites_issue(line));
            }
        }
    }
    Reading::share(cited, comments, 100.0)
}

/// Whether `line` holds `#` and one to five digits standing alone: not after a word character
/// or another `#`, and not followed by a word character.
#[must_use]
pub fn cites_issue(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    chars.iter().enumerate().any(|(at, &c)| {
        if c != '#'
            || at
                .checked_sub(1)
                .and_then(|b| chars.get(b))
                .is_some_and(|&b| word(b) || b == '#')
        {
            return false;
        }
        let digits = chars[at + 1..]
            .iter()
            .take_while(|d| d.is_ascii_digit())
            .count();
        (1..=5).contains(&digits) && chars.get(at + 1 + digits).is_none_or(|&next| !word(next))
    })
}

fn config_comments(tree: &Tree, config: &Config) -> Reading {
    let (mut comments, mut other) = (0, 0);
    for path in select(tree, config, &config.paths().build_config) {
        for line in tree.lines(path).map(str::trim).filter(|l| !l.is_empty()) {
            if line.starts_with('#') {
                comments += 1;
            } else {
                other += 1;
            }
        }
    }
    Reading::ratio(
        comments,
        other,
        "the build configuration has no line that is not a comment",
    )
}

fn stale_doc_paths(tree: &Tree, config: &Config) -> Reading {
    let mut known: BTreeSet<&str> = BTreeSet::new();
    for path in tree.files() {
        known.insert(path);
        known.extend(path.match_indices('/').map(|(at, _)| &path[..at]));
    }
    let roots: Vec<String> = if config.paths().path_roots.is_empty() {
        let tops: BTreeSet<&str> = tree
            .files()
            .filter_map(|p| p.split_once('/').map(|(top, _)| top))
            .collect();
        tops.into_iter().map(str::to_owned).collect()
    } else {
        config
            .paths()
            .path_roots
            .iter()
            .map(|root| root.trim_end_matches('/').to_owned())
            .collect()
    };
    if roots.is_empty() {
        return Reading::share(0, 0, 100.0);
    }
    let alternatives: Vec<String> = roots.iter().map(|root| regex::escape(root)).collect();
    let Ok(pattern) = Regex::new(&format!(r"`((?:{})/[\w./-]+)`", alternatives.join("|"))) else {
        return Reading::Missing {
            reason: "the path roots do not form a pattern".to_owned(),
        };
    };
    let (mut missing, mut found) = (0, 0);
    for path in docs(tree, config) {
        for capture in pattern.captures_iter(tree.text(path)) {
            let reference = capture[1].trim_end_matches(['/', '.']);
            found += 1;
            missing += u64::from(!known.contains(reference));
        }
    }
    Reading::share(missing, found, 100.0)
}

/// Nonblank product lines: a product file `product_rust` names up to its first `#[cfg(test)]`
/// line, and every product file `product_lines` names.
#[must_use]
pub fn product_lines(tree: &Tree, config: &Config) -> u64 {
    let mut total = 0;
    for path in select(tree, config, &config.paths().product) {
        if config.paths().product_rust.is_match(path) {
            let body = tree
                .lines(path)
                .take_while(|line| line.trim() != "#[cfg(test)]");
            total += nonblank(body);
        } else if config.paths().product_lines.is_match(path) {
            total += tree.nonblank(path);
        }
    }
    total
}

fn tooling_ratio(tree: &Tree, config: &Config) -> Reading {
    let tooling = select(tree, config, &config.paths().tooling)
        .map(|p| tree.nonblank(p))
        .sum();
    Reading::ratio(
        tooling,
        product_lines(tree, config),
        "the product holds no lines",
    )
}

/// A commit is product work when it touches a product path that is not excluded.
fn process_commits(history: &History, config: &Config) -> Reading {
    let paths = config.paths();
    let product = |p: &String| paths.product.is_match(p) && !paths.exclude.is_match(p);
    let touched: Vec<_> = history
        .commits
        .iter()
        .filter(|paths| !paths.is_empty())
        .collect();
    let process = touched
        .iter()
        .filter(|touched| !touched.iter().any(product))
        .count();
    Reading::share(len(process), len(touched.len()), 100.0)
}

fn suppressions(tree: &Tree, config: &Config) -> Reading {
    let Ok(pattern) = Regex::new(r"#!?\[allow\(|# noqa|type: ignore") else {
        return Reading::Missing {
            reason: "the suppression pattern does not compile".to_owned(),
        };
    };
    let (mut found, mut lines) = (0, 0);
    for path in select(tree, config, &config.paths().code) {
        found += len(pattern.find_iter(tree.text(path)).count());
        lines += tree.nonblank(path);
    }
    Reading::share(found, lines, 10_000.0)
}
