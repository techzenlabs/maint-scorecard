//! The git calls the tool makes, each with the same deadline and an output cap of its own.

use std::path::Path;
use std::time::Duration;

use crate::error::Refusal;
use crate::process::{self, Done, Limits};

const TIMEOUT: Duration = Duration::from_secs(300);
/// Enough for a `git log --name-only` over a busy repository's 90 days, many times over.
pub const SMALL: u64 = 256 * 1024 * 1024;

/// `git -C repo -c core.quotePath=false ARGS`, refusing a non-zero exit.
pub fn git(repo: &Path, args: &[&str], max_stdout: u64) -> Result<Done, Refusal> {
    git_with_input(repo, args, None, max_stdout)
}

/// [`git`] with bytes fed to its standard input.
pub fn git_with_input(
    repo: &Path,
    args: &[&str],
    stdin: Option<Vec<u8>>,
    max_stdout: u64,
) -> Result<Done, Refusal> {
    let mut command_line: Vec<&str> = vec!["-c", "core.quotePath=false"];
    command_line.extend_from_slice(args);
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
