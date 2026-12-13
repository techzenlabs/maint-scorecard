//! The commits before REV's commit time: which paths each one touched.

use std::collections::BTreeSet;
use std::path::Path;

use crate::error::Refusal;
use crate::git;
use crate::tree::Tree;

const SECONDS_PER_DAY: i64 = 86_400;

/// The paths each commit touched in the `days` before the tree's commit time, merges excluded,
/// newest first. A commit that touched no path is an empty set, kept so it can be counted.
#[derive(Debug, Default)]
pub struct History {
    pub days: u32,
    pub commits: Vec<BTreeSet<String>>,
}

impl History {
    /// Read the window from `repo`. Refuses when a shallow clone cuts the history inside it,
    /// because a cut window would read as a quiet one.
    ///
    /// # Errors
    ///
    /// Refuses a shallow cut inside the window and any git call that fails.
    pub fn read(repo: &Path, tree: &Tree, days: u32) -> Result<Self, Refusal> {
        let since = tree
            .commit_unix
            .saturating_sub(i64::from(days).saturating_mul(SECONDS_PER_DAY));
        let since = format!("--since=@{since}");
        refuse_shallow(repo, tree, days, &since)?;
        let done = git::git(
            repo,
            &[
                "log",
                &tree.sha,
                "--no-merges",
                "--no-renames",
                &since,
                "--format=%x00",
                "--name-only",
                "--",
            ],
            git::SMALL,
        )?;
        let out = String::from_utf8_lossy(&done.stdout);
        let commits = out
            .split('\0')
            .skip(1)
            .map(|chunk| {
                chunk
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .collect();
        Ok(Self { days, commits })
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

fn refuse_shallow(repo: &Path, tree: &Tree, days: u32, since: &str) -> Result<(), Refusal> {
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
    // git lists a cut root among the shallow commits, so a cut inside the window shows up here.
    let inside = git::text(repo, &["rev-list", since, &tree.sha])?;
    if inside.split_whitespace().any(|sha| cut.contains(sha)) {
        return Err(Refusal::ShallowHistory {
            days,
            sha: tree.sha.clone(),
        });
    }
    Ok(())
}
