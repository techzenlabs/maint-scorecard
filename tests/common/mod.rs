//! Throwaway git repositories and a run of the binary over one, shared by the binary's tests.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_maint-scorecard");
/// 2026-01-01T00:00:00Z; each commit is a day after the one before.
const START: i64 = 1_767_225_600;

pub struct Repo {
    dir: TempDir,
    pub commits: i64,
}

impl Repo {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
        let repo = Self { dir, commits: 0 };
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn git(&self, args: &[&str]) -> String {
        let at = format!("@{} +0000", START + self.commits * 86_400);
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(self.path())
            .env("GIT_AUTHOR_DATE", &at)
            .env("GIT_COMMITTER_DATE", &at)
            .output()
            .unwrap_or_else(|e| unreachable!("git: {e}"));
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    pub fn commit(&mut self, files: &[(&str, &str)]) -> String {
        for (path, text) in files {
            let full = self.path().join(path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).unwrap_or_else(|e| unreachable!("mkdir: {e}"));
            }
            std::fs::write(full, text).unwrap_or_else(|e| unreachable!("write: {e}"));
        }
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "change"]);
        self.commits += 1;
        self.git(&["rev-parse", "HEAD"])
    }
}

/// Run `measure` over `repo` with `extra` arguments, and with `path` as the binary's `PATH` when
/// one is given. Returns the run, where its `measure.json` goes, and the directory holding it.
pub fn measure(repo: &Path, extra: &[&str], path: Option<&OsStr>) -> (Output, PathBuf, TempDir) {
    let env: Vec<(&OsStr, &OsStr)> = path.map(|p| (OsStr::new("PATH"), p)).into_iter().collect();
    measure_env(repo, extra, &env)
}

/// [`measure`] with extra environment variables, such as git configuration through
/// `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_n` and `GIT_CONFIG_VALUE_n`.
pub fn measure_env<K: AsRef<OsStr>, V: AsRef<OsStr>>(
    repo: &Path,
    extra: &[&str],
    env: &[(K, V)],
) -> (Output, PathBuf, TempDir) {
    let out = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let dir = out.path().join("run");
    let mut command = Command::new(BIN);
    command
        .envs(env.iter().map(|(k, v)| (k, v)))
        .arg("measure")
        .arg("--repo")
        .arg(repo)
        .arg("--out")
        .arg(&dir)
        .args(extra);
    let output = command
        .output()
        .unwrap_or_else(|e| unreachable!("run: {e}"));
    (output, dir.join("measure.json"), out)
}

pub fn json(path: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| unreachable!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| unreachable!("parse: {e}"))
}

pub fn metric<'a>(run: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    run["metrics"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .unwrap_or_else(|| unreachable!("no {id} in {run}"))
}
