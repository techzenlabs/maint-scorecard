//! The commits before REV's commit time: which paths each one touched.

use std::collections::BTreeSet;
use std::path::Path;

use crate::error::Refusal;
use crate::git;
use crate::tree::Tree;

const SECONDS_PER_DAY: i64 = 86_400;

/// The paths each commit touched in the `days` up to the tree's commit time, merges excluded,
/// newest first. A commit that touched no path is an empty set, kept so it can be counted.
#[derive(Debug, Default)]
pub struct History {
    pub days: u32,
    pub commits: Vec<BTreeSet<String>>,
}

impl History {
    /// Read the window from `repo`: the commit's ancestors whose committer time lies in the
    /// `days` up to and including the commit's own, so an ancestor dated after the commit is
    /// outside it. A window reaching before 1970 reads the whole history.
    ///
    /// Paths come from `git diff-tree --raw -z`, plumbing whose output no user configuration
    /// changes and which never quotes a name: a root commit lists every file it added.
    ///
    /// # Errors
    ///
    /// Refuses when a shallow clone cuts the history inside the window, because a cut window
    /// would read as a quiet one, and when any git call fails or prints what it should not.
    pub fn read(repo: &Path, tree: &Tree, days: u32) -> Result<Self, Refusal> {
        let since = tree
            .commit_unix
            .saturating_sub(i64::from(days).saturating_mul(SECONDS_PER_DAY));
        let until = format!("--until=@{}", tree.commit_unix);
        let since = format!("--since=@{since}");
        let mut args = vec!["rev-list", "--parents", until.as_str()];
        if tree.commit_unix > i64::from(days).saturating_mul(SECONDS_PER_DAY) {
            args.push(since.as_str());
        }
        args.push(&tree.sha);
        let listed = git::text(repo, &args)?;
        let rows: Vec<Vec<&str>> = listed
            .lines()
            .map(|line| line.split_whitespace().collect())
            .collect();
        refuse_shallow(repo, &rows, days, &tree.sha)?;
        // A row is the commit and its parents; more than one parent is a merge.
        let commits: Vec<&str> = rows
            .iter()
            .filter(|row| row.len() <= 2)
            .filter_map(|row| row.first().copied())
            .collect();
        Ok(Self {
            days,
            commits: touched(repo, &commits)?,
        })
    }

    /// A history built from each commit's paths, for tests of the metrics.
    #[must_use]
    pub fn from_commits(days: u32, commits: &[&[&str]]) -> Self {
        Self {
            days,
            commits: commits
                .iter()
                .map(|paths| paths.iter().map(|p| (*p).to_owned()).collect())
                .collect(),
        }
    }
}

fn refuse_shallow(repo: &Path, rows: &[Vec<&str>], days: u32, sha: &str) -> Result<(), Refusal> {
    let marker = git::text(
        repo,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "shallow",
        ],
    )?;
    let cut = match std::fs::read_to_string(&marker) {
        Ok(text) => text
            .split_whitespace()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(Refusal::Io {
                path: marker,
                source,
            });
        }
    };
    // git lists a cut commit among the shallow ones, so a cut inside the window shows up here.
    if rows
        .iter()
        .filter_map(|row| row.first())
        .any(|commit| cut.contains(*commit))
    {
        return Err(Refusal::ShallowHistory {
            days,
            sha: sha.to_owned(),
        });
    }
    Ok(())
}

/// Each commit's touched paths, in the order given.
fn touched(repo: &Path, commits: &[&str]) -> Result<Vec<BTreeSet<String>>, Refusal> {
    if commits.is_empty() {
        return Ok(Vec::new());
    }
    let request: Vec<u8> = commits
        .iter()
        .flat_map(|sha| [sha.as_bytes(), b"\n"])
        .flatten()
        .copied()
        .collect();
    let done = git::git_with_input(
        repo,
        &[
            "diff-tree",
            "--stdin",
            "--root",
            "--always",
            "-r",
            "--raw",
            "--no-renames",
            "-z",
        ],
        Some(request),
        git::SMALL,
    )?;
    parse_touched(&String::from_utf8_lossy(&done.stdout), commits)
}

/// `diff-tree --stdin --always --raw -z` prints, per commit in the order given, the commit's
/// id and then, for each path, a status record starting with `:` followed by the path. A path
/// is therefore only ever the token after a status record, so no file name, not even one equal
/// to a commit id, can be read as a commit.
fn parse_touched(out: &str, commits: &[&str]) -> Result<Vec<BTreeSet<String>>, Refusal> {
    let mut sets: Vec<BTreeSet<String>> = Vec::with_capacity(commits.len());
    let mut tokens = out.split('\0').filter(|token| !token.is_empty());
    while let Some(token) = tokens.next() {
        if token.starts_with(':') {
            let path = tokens.next().ok_or_else(|| Refusal::GitOutput {
                what: "diff-tree printed a status record with no path",
                detail: token.to_owned(),
            })?;
            let current = sets.last_mut().ok_or_else(|| Refusal::GitOutput {
                what: "diff-tree printed a path before any commit",
                detail: path.to_owned(),
            })?;
            current.insert(path.to_owned());
        } else if commits.get(sets.len()) == Some(&token) {
            sets.push(BTreeSet::new());
        } else {
            return Err(Refusal::GitOutput {
                what: "diff-tree printed a commit out of the order it was given",
                detail: token.to_owned(),
            });
        }
    }
    if sets.len() != commits.len() {
        return Err(Refusal::GitOutput {
            what: "diff-tree printed a different number of commits than it was given",
            detail: format!("{} of {}", sets.len(), commits.len()),
        });
    }
    Ok(sets)
}
