//! The measured commit's tree on disk, for the external tools that read files rather than text.
//!
//! Exported once, on first use, with `git archive` into a temporary directory that is removed
//! when the measurement ends. A metric that needs no external tool never causes an export.

use std::cell::OnceCell;
use std::io::Cursor;
use std::path::Path;

use tempfile::TempDir;

use crate::error::Refusal;
use crate::git;
use crate::tree::Tree;

/// A tar archive spends 512 bytes on each file's header and up to 511 padding its body.
const TAR_BYTES_PER_FILE: u64 = 1024;
/// The archive's end-of-archive blocks and the directory entries, generously.
const TAR_SLACK: u64 = 16 * 1024 * 1024;

/// Where the measured commit came from, and its tree on disk once something has asked for it.
#[derive(Debug)]
pub struct Disk<'a> {
    repo: Option<&'a Path>,
    sha: String,
    bound: u64,
    exported: OnceCell<TempDir>,
}

impl<'a> Disk<'a> {
    /// The commit `tree` was read from, in `repo`.
    #[must_use]
    pub fn new(repo: &'a Path, tree: &Tree) -> Self {
        let bound = tree
            .bytes()
            .saturating_add(tree.file_count().saturating_mul(TAR_BYTES_PER_FILE))
            .saturating_add(TAR_SLACK);
        Self {
            repo: Some(repo),
            sha: tree.sha.clone(),
            bound,
            exported: OnceCell::new(),
        }
    }

    /// A tree with no repository behind it, as the in-memory tests build. A metric that needs the
    /// repository or the tree on disk has no reading over it.
    #[must_use]
    pub fn none() -> Self {
        Self {
            repo: None,
            sha: String::new(),
            bound: 0,
            exported: OnceCell::new(),
        }
    }

    /// The repository the commit was read from, if there is one.
    #[must_use]
    pub fn repo(&self) -> Option<&Path> {
        self.repo
    }

    /// The commit's tree written to a temporary directory: exported on the first call, the same
    /// directory after it. `None` when there is no repository behind the tree.
    ///
    /// # Errors
    ///
    /// Refuses when `git archive` fails or writes more than the tree's size allows, and when the
    /// archive cannot be unpacked.
    pub fn tree_dir(&self) -> Result<Option<&Path>, Refusal> {
        let Some(repo) = self.repo else {
            return Ok(None);
        };
        if let Some(dir) = self.exported.get() {
            return Ok(Some(dir.path()));
        }
        let dir = export(repo, &self.sha, self.bound)?;
        Ok(Some(self.exported.get_or_init(|| dir).path()))
    }
}

fn export(repo: &Path, sha: &str, bound: u64) -> Result<TempDir, Refusal> {
    let io = |path: &str, source| Refusal::Io {
        path: path.to_owned(),
        source,
    };
    let dir = tempfile::Builder::new()
        .prefix("maint-scorecard-")
        .tempdir()
        .map_err(|source| io("a temporary directory", source))?;
    let archive = git::git(repo, &["archive", "--format=tar", sha], bound)?;
    // `unpack` refuses an entry whose path would leave the directory.
    tar::Archive::new(Cursor::new(archive.stdout))
        .unpack(dir.path())
        .map_err(|source| io(&dir.path().display().to_string(), source))?;
    Ok(dir)
}
