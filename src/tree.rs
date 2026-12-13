//! One commit's tracked regular files, read once through git and held in memory.
//!
//! Every metric reads REV's tree, never the working tree, so the same REV gives the same numbers
//! whatever is checked out or uncommitted.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use crate::error::Refusal;
use crate::git;

/// A regular file's git mode: plain or executable. Symlinks and submodules are not files here.
const REGULAR: [&str; 2] = ["100644", "100755"];

#[derive(Debug)]
pub struct Tree {
    pub sha: String,
    /// The commit time as git prints it with `%cI`, offset included.
    pub committed: String,
    /// The commit time in seconds since the epoch, which history windows count back from.
    pub commit_unix: i64,
    /// Every regular file's path, sorted, mapped to its text (invalid UTF-8 replaced).
    texts: BTreeMap<String, String>,
    /// The paths, as held in `texts`, of files whose name git printed as invalid UTF-8. Decoding
    /// replaced the invalid bytes, so such a path can be another file's name too, and one of the
    /// two is then missing from `texts`.
    lossy: BTreeSet<String>,
    /// The regular files' total size in bytes, as git recorded it.
    bytes: u64,
}

impl Tree {
    /// Read `rev`'s tree in `repo`.
    ///
    /// # Errors
    ///
    /// Refuses a `rev` that names no commit, a tree whose regular files hold more than
    /// `max_bytes`, and any git call that fails or prints what it should not.
    pub fn read(repo: &Path, rev: &str, max_bytes: u64) -> Result<Self, Refusal> {
        let sha = git::resolve(repo, rev)?;
        let shown = git::text(
            repo,
            &[
                "show",
                "-s",
                "--no-show-signature",
                "--format=%cI%n%ct",
                &sha,
            ],
        )?;
        let (committed, unix) = shown.split_once('\n').ok_or_else(|| Refusal::GitOutput {
            what: "show printed no commit time",
            detail: shown.clone(),
        })?;
        let commit_unix = unix.trim().parse().map_err(|_| Refusal::GitOutput {
            what: "show printed a commit time that is not a number",
            detail: unix.to_owned(),
        })?;
        let entries = list(repo, &sha)?;
        let bytes = entries
            .iter()
            .map(|entry| entry.size)
            .fold(0_u64, u64::saturating_add);
        if bytes > max_bytes {
            return Err(Refusal::TreeTooLarge {
                sha,
                bytes,
                limit: max_bytes,
            });
        }
        let blobs = read_blobs(repo, &entries, bytes)?;
        let lossy = entries
            .iter()
            .filter(|entry| entry.lossy)
            .map(|entry| entry.path.clone())
            .collect();
        let texts = entries
            .into_iter()
            .map(|entry| {
                let text = blobs.get(&entry.oid).cloned().unwrap_or_default();
                (entry.path, text)
            })
            .collect();
        Ok(Self {
            sha,
            committed: committed.to_owned(),
            commit_unix,
            texts,
            lossy,
            bytes,
        })
    }

    /// A tree built from paths and texts, for tests of the metrics.
    #[must_use]
    pub fn from_texts(sha: &str, commit_unix: i64, files: &[(&str, &str)]) -> Self {
        let bytes = files
            .iter()
            .map(|(_, text)| u64::try_from(text.len()).unwrap_or(u64::MAX))
            .fold(0, u64::saturating_add);
        Self {
            bytes,
            sha: sha.to_owned(),
            committed: String::new(),
            commit_unix,
            lossy: BTreeSet::new(),
            texts: files
                .iter()
                .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
                .collect(),
        }
    }

    /// Every regular file's path, sorted.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.texts.keys().map(String::as_str)
    }

    /// The regular files' total size in bytes.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// How many regular files the tree holds.
    #[must_use]
    pub fn file_count(&self) -> u64 {
        u64::try_from(self.texts.len()).unwrap_or(u64::MAX)
    }

    /// Whether git printed `path`, or a file whose name decodes to it, as invalid UTF-8.
    #[must_use]
    pub fn is_lossy(&self, path: &str) -> bool {
        self.lossy.contains(path)
    }

    #[must_use]
    pub fn contains(&self, path: &str) -> bool {
        self.texts.contains_key(path)
    }

    /// The file's text; an empty string for a path the tree does not hold.
    #[must_use]
    pub fn text(&self, path: &str) -> &str {
        self.texts.get(path).map_or("", String::as_str)
    }

    /// The file's lines, split where Unicode ends a line: see [`lines`].
    #[must_use]
    pub fn lines(&self, path: &str) -> Lines<'_> {
        lines(self.text(path))
    }

    /// The file's nonblank lines: those with anything but whitespace on them.
    #[must_use]
    pub fn nonblank(&self, path: &str) -> u64 {
        nonblank(self.lines(path))
    }
}

/// The characters that end a line besides `\n`: carriage return, vertical tab, form feed, the
/// file, group and record separators, next line, and the line and paragraph separators.
const BREAKS: [char; 9] = [
    '\r', '\u{0b}', '\u{0c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
];

/// `text`'s lines, split at `\n`, `\r\n` and each of [`BREAKS`], with no empty line after a
/// final break: Python's `str.splitlines`, so a series measured by the scorecard this was ported
/// from counts the same lines. `str::lines` splits at `\n` alone and counts fewer.
#[must_use]
pub fn lines(text: &str) -> Lines<'_> {
    Lines { rest: text }
}

/// The iterator [`lines`] returns.
#[derive(Clone, Debug)]
pub struct Lines<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        if self.rest.is_empty() {
            return None;
        }
        let Some((at, found)) = self
            .rest
            .char_indices()
            .find(|&(_, c)| c == '\n' || BREAKS.contains(&c))
        else {
            let line = self.rest;
            self.rest = "";
            return Some(line);
        };
        let line = &self.rest[..at];
        let after = at + found.len_utf8();
        let after = if found == '\r' && self.rest[after..].starts_with('\n') {
            after + 1
        } else {
            after
        };
        self.rest = &self.rest[after..];
        Some(line)
    }
}

/// Whether `text` holds a character [`lines`] would split at.
#[must_use]
pub fn has_line_break(text: &str) -> bool {
    text.contains(|c| c == '\n' || BREAKS.contains(&c))
}

/// How many of `lines` hold anything but whitespace.
pub fn nonblank<'a>(lines: impl Iterator<Item = &'a str>) -> u64 {
    lines
        .filter(|line| !line.trim().is_empty())
        .fold(0, |n, _| n + 1)
}

struct Entry {
    oid: String,
    size: u64,
    path: String,
    /// Whether git printed the path as invalid UTF-8.
    lossy: bool,
}

fn list(repo: &Path, sha: &str) -> Result<Vec<Entry>, Refusal> {
    let done = git::git(
        repo,
        &["ls-tree", "--full-tree", "-r", "-l", "-z", sha],
        git::SMALL,
    )?;
    let mut entries = Vec::new();
    for raw in done
        .stdout
        .split(|&byte| byte == 0)
        .filter(|raw| !raw.is_empty())
    {
        let record = String::from_utf8_lossy(raw);
        let record = record.as_ref();
        let malformed = || Refusal::GitOutput {
            what: "ls-tree printed",
            detail: record.to_owned(),
        };
        let (meta, path) = record.split_once('\t').ok_or_else(malformed)?;
        let fields: Vec<&str> = meta.split_whitespace().collect();
        let [mode, _kind, oid, size] = fields.as_slice() else {
            return Err(malformed());
        };
        if !REGULAR.contains(mode) {
            continue;
        }
        let size = size.parse().map_err(|_| malformed())?;
        entries.push(Entry {
            oid: (*oid).to_owned(),
            size,
            path: path.to_owned(),
            lossy: std::str::from_utf8(raw).is_err(),
        });
    }
    Ok(entries)
}

/// Each distinct blob's text, read in one `git cat-file --batch` call.
fn read_blobs(
    repo: &Path,
    entries: &[Entry],
    bytes: u64,
) -> Result<HashMap<String, String>, Refusal> {
    let mut wanted: Vec<&str> = entries.iter().map(|entry| entry.oid.as_str()).collect();
    wanted.sort_unstable();
    wanted.dedup();
    let request = wanted
        .iter()
        .flat_map(|oid| [oid.as_bytes(), b"\n"])
        .flatten()
        .copied()
        .collect();
    // Each object's header and trailing newline are under 128 bytes.
    let headers = u64::try_from(wanted.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(128);
    let done = git::git_with_input(
        repo,
        &["cat-file", "--batch"],
        Some(request),
        bytes.saturating_add(headers),
    )?;
    parse_batch(&done.stdout, wanted.len())
}

fn parse_batch(out: &[u8], expected: usize) -> Result<HashMap<String, String>, Refusal> {
    let mut blobs = HashMap::with_capacity(expected);
    let mut rest = out;
    while !rest.is_empty() {
        let malformed = |detail: &str| Refusal::GitOutput {
            what: "cat-file --batch printed",
            detail: detail.to_owned(),
        };
        let end = rest
            .iter()
            .position(|&b| b == b'\n')
            .ok_or_else(|| malformed("a header with no newline"))?;
        let header = String::from_utf8_lossy(&rest[..end]).into_owned();
        let fields: Vec<&str> = header.split(' ').collect();
        let [oid, "blob", size] = fields.as_slice() else {
            return Err(malformed(&header));
        };
        let size: usize = size.parse().map_err(|_| malformed(&header))?;
        let body_end = end.checked_add(1).and_then(|start| start.checked_add(size));
        let body = body_end
            .and_then(|stop| rest.get(end + 1..stop).map(|body| (body, stop)))
            .ok_or_else(|| malformed("a body shorter than its header said"))?;
        blobs.insert(
            (*oid).to_owned(),
            String::from_utf8_lossy(body.0).into_owned(),
        );
        // The body is followed by one newline.
        rest = rest.get(body.1 + 1..).unwrap_or_default();
    }
    if blobs.len() != expected {
        return Err(Refusal::GitOutput {
            what: "cat-file --batch returned a different number of objects than asked",
            detail: format!("{} of {expected}", blobs.len()),
        });
    }
    Ok(blobs)
}
