//! The git calls the tool makes, each with the same deadline and an output cap of its own.

use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use crate::error::Refusal;
use crate::process::{self, Done, Limits};

const TIMEOUT: Duration = Duration::from_secs(300);
/// Enough for a `git log --name-only` over a busy repository's 90 days, many times over.
pub const SMALL: u64 = 256 * 1024 * 1024;

/// `git -C repo -c core.quotePath=false ARGS`, refusing a non-zero exit.
pub fn git<S: AsRef<OsStr>>(repo: &Path, args: &[S], max_stdout: u64) -> Result<Done, Refusal> {
    git_with_input(repo, args, None, max_stdout)
}

/// [`git`] with bytes fed to its standard input.
pub fn git_with_input<S: AsRef<OsStr>>(
    repo: &Path,
    args: &[S],
    stdin: Option<Vec<u8>>,
    max_stdout: u64,
) -> Result<Done, Refusal> {
    let mut command_line: Vec<&OsStr> = vec!["-c".as_ref(), "core.quotePath=false".as_ref()];
    command_line.extend(args.iter().map(AsRef::as_ref));
    let limits = Limits {
        timeout: TIMEOUT,
        max_stdout,
    };
    process::run_ok("git", &command_line, Some(repo), stdin, limits, &[0])
}

/// [`git`]'s standard output as text, trimmed of its final newline.
pub fn text(repo: &Path, args: &[&str]) -> Result<String, Refusal> {
    let done = git(repo, args, SMALL)?;
    String::from_utf8(done.stdout)
        .map(|text| text.trim_end_matches('\n').to_owned())
        .map_err(|error| Refusal::GitOutput {
            what: "printed output that is not UTF-8",
            detail: error.to_string(),
        })
}

/// The directory every git call runs in: the work tree's top level, or the repository itself
/// when it is bare. Run from a subdirectory, `ls-tree` and `archive` would read only that
/// subdirectory's part of the commit.
///
/// # Errors
///
/// Refuses a path git does not recognize as a repository.
pub fn root(repo: &Path) -> Result<std::path::PathBuf, Refusal> {
    if text(repo, &["rev-parse", "--is-bare-repository"])? == "true" {
        return Ok(repo.to_path_buf());
    }
    text(repo, &["rev-parse", "--show-toplevel"]).map(std::path::PathBuf::from)
}

/// The full sha of the commit `rev` names.
///
/// # Errors
///
/// Refuses a `rev` that names no commit.
pub fn resolve(repo: &Path, rev: &str) -> Result<String, Refusal> {
    text(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ],
    )
}

/// The bytes of the regular file `path` at the root of commit `sha`, or `None` when the commit
/// has no such entry.
///
/// # Errors
///
/// Refuses an entry that is not a regular file, one larger than `max_bytes`, and a git failure.
pub fn root_file(
    repo: &Path,
    sha: &str,
    path: &str,
    max_bytes: u64,
) -> Result<Option<Vec<u8>>, Refusal> {
    let listed = git(
        repo,
        &["ls-tree", "--full-tree", "-l", "-z", sha, "--", path],
        SMALL,
    )?;
    let listing = String::from_utf8_lossy(&listed.stdout);
    let Some(record) = listing.split('\0').find(|record| !record.is_empty()) else {
        return Ok(None);
    };
    let refuse = |detail: String| Refusal::GitOutput {
        what: "the configuration entry",
        detail,
    };
    let (meta, _) = record
        .split_once('\t')
        .ok_or_else(|| refuse(record.to_owned()))?;
    let fields: Vec<&str> = meta.split_whitespace().collect();
    let [mode, _kind, oid, size] = fields.as_slice() else {
        return Err(refuse(record.to_owned()));
    };
    if !["100644", "100755"].contains(mode) {
        return Err(refuse(format!(
            "{path} at {sha} is not a regular file (mode {mode})"
        )));
    }
    let size: u64 = size.parse().map_err(|_| refuse(record.to_owned()))?;
    if size > max_bytes {
        return Err(refuse(format!(
            "{path} at {sha} holds {size} bytes, above the {max_bytes} byte bound"
        )));
    }
    Ok(Some(
        git(repo, &["cat-file", "blob", oid], max_bytes)?.stdout,
    ))
}
