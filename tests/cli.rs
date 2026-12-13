//! The binary against throwaway git repositories: what it reads, what it writes, what it refuses.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_maint-scorecard");
/// 2026-01-01T00:00:00Z; each commit is a day after the one before.
const START: i64 = 1_767_225_600;

struct Repo {
    dir: TempDir,
    commits: i64,
}

impl Repo {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
        let repo = Self { dir, commits: 0 };
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn git(&self, args: &[&str]) -> String {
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

    fn commit(&mut self, files: &[(&str, &str)]) -> String {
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

fn measure(repo: &Path, extra: &[&str]) -> (Output, PathBuf, TempDir) {
    measure_env(repo, extra, &[])
}

/// [`measure`] with extra environment variables, such as git configuration through
/// `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_n` and `GIT_CONFIG_VALUE_n`.
fn measure_env(repo: &Path, extra: &[&str], env: &[(&str, &str)]) -> (Output, PathBuf, TempDir) {
    let out = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let dir = out.path().join("run");
    let output = Command::new(BIN)
        .envs(env.iter().copied())
        .arg("measure")
        .arg("--repo")
        .arg(repo)
        .arg("--out")
        .arg(&dir)
        .args(extra)
        .output()
        .unwrap_or_else(|e| unreachable!("run: {e}"));
    (output, dir.join("measure.json"), out)
}

fn json(path: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| unreachable!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| unreachable!("parse: {e}"))
}

fn metric<'a>(run: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    run["metrics"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == id))
        .unwrap_or_else(|| unreachable!("no {id} in {run}"))
}

#[test]
fn measures_the_named_commit_not_the_working_tree() {
    let mut repo = Repo::new();
    let first = repo.commit(&[("src/lib.rs", "fn a() {}\n"), ("scripts/x.py", "a = 1\n")]);
    repo.commit(&[("scripts/x.py", "a = 1\nb = 2\nc = 3\n")]);
    std::fs::write(repo.path().join("scripts/x.py"), "uncommitted\n".repeat(50))
        .unwrap_or_else(|e| unreachable!("write: {e}"));

    let (output, file, _keep) = measure(repo.path(), &["--rev", &first]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = json(&file);
    assert_eq!(run["rev"], first.as_str());
    assert_eq!(metric(&run, "tooling_ratio")["value"], 1.0);
    let (_, head_file, _keep_head) = measure(repo.path(), &[]);
    assert_eq!(metric(&json(&head_file), "tooling_ratio")["value"], 3.0);
}

#[test]
fn the_history_window_counts_back_from_the_commit_time() {
    let mut repo = Repo::new();
    repo.commit(&[("README.md", "old\n")]);
    repo.commits += 200; // the next commit lands 200 days later
    repo.commit(&[("src/lib.rs", "fn a() {}\n")]);
    repo.commit(&[("docs/x.md", "words\n")]);

    let (output, file, _keep) = measure(repo.path(), &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let process = metric(&json(&file), "process_commits").clone();
    assert_eq!(
        (process["numerator"].clone(), process["denominator"].clone()),
        (1.into(), 2.into())
    );
}

#[test]
fn the_commits_own_configuration_is_read_and_a_file_on_disk_overrides_it() {
    let mut repo = Repo::new();
    repo.commit(&[
        ("src/lib.rs", "fn a() {}\n"),
        (
            "maint-scorecard.toml",
            "[metrics.doc_words]\nenabled = false\n",
        ),
    ]);
    let (_, file, _keep) = measure(repo.path(), &[]);
    let ids = |run: &serde_json::Value| {
        run["metrics"]
            .as_array()
            .map(|rows| rows.iter().any(|r| r["id"] == "doc_words"))
    };
    assert_eq!(ids(&json(&file)), Some(false));

    let disk = repo.path().join("other.toml");
    std::fs::write(&disk, "").unwrap_or_else(|e| unreachable!("write: {e}"));
    let (_, file, _keep) = measure(repo.path(), &["--config", &disk.to_string_lossy()]);
    assert_eq!(ids(&json(&file)), Some(true));
}

#[test]
fn a_malformed_configuration_in_the_commit_is_refused_with_its_origin() {
    let mut repo = Repo::new();
    let sha = repo.commit(&[("maint-scorecard.toml", "[paths]\nprodcut = []\n")]);
    let (output, file, _keep) = measure(repo.path(), &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && !file.exists());
    assert!(
        stderr.contains(&format!("{sha}:maint-scorecard.toml")) && stderr.contains("prodcut"),
        "{stderr}"
    );
}

#[test]
fn a_shallow_cut_inside_the_window_is_refused_not_read_as_quiet() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    repo.commit(&[("src/b.rs", "fn b() {}\n")]);
    let clone = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let url = format!("file://{}", repo.path().display());
    let target = clone.path().join("shallow");
    let cloned = Command::new("git")
        .args(["clone", "-q", "--depth", "1", &url])
        .arg(&target)
        .output()
        .unwrap_or_else(|e| unreachable!("clone: {e}"));
    assert!(
        cloned.status.success(),
        "{}",
        String::from_utf8_lossy(&cloned.stderr)
    );

    let (output, file, _keep) = measure(&target, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && !file.exists());
    assert!(
        stderr.contains("the history is shallow inside the 90 days"),
        "{stderr}"
    );
}

#[test]
fn a_revision_that_names_no_commit_is_refused() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    let (output, file, _keep) = measure(repo.path(), &["--rev", "no-such-branch"]);
    assert!(!output.status.success() && !file.exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("rev-parse"));
}

#[test]
fn a_tree_over_the_size_bound_is_refused_before_it_is_read() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", &"x".repeat(4096))]);
    let disk = repo.path().join("small.toml");
    std::fs::write(&disk, "[thresholds]\nmax_tree_bytes = 1024\n")
        .unwrap_or_else(|e| unreachable!("write: {e}"));
    let (output, _, _keep) = measure(repo.path(), &["--config", &disk.to_string_lossy()]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("above the 1024 byte bound"),
        "{stderr}"
    );
}

#[test]
fn a_repeated_flag_is_refused() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    let (output, _, _keep) = measure(repo.path(), &["--rev", "HEAD", "--rev", "HEAD"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("cannot be used multiple times"),
        "{stderr}"
    );
}

fn counts(run: &serde_json::Value, id: &str) -> (serde_json::Value, serde_json::Value) {
    let row = metric(run, id);
    (row["numerator"].clone(), row["denominator"].clone())
}

fn ok_run(output: &Output, file: &Path) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    json(file)
}

#[test]
fn a_subdirectory_measures_the_whole_commit() {
    let mut repo = Repo::new();
    repo.commit(&[
        ("src/lib.rs", "fn a() {}\n"),
        ("README.md", "four words of prose\n"),
        (
            "maint-scorecard.toml",
            "[metrics.suppressions]\nenabled = false\n",
        ),
    ]);
    let (output, file, _keep) = measure(&repo.path().join("src"), &[]);
    let run = ok_run(&output, &file);
    assert_eq!(metric(&run, "doc_words")["value"], 4.0);
    assert_eq!(run["absolute"]["product_lines"], 1);
    let ids = run["metrics"]
        .as_array()
        .map(|rows| rows.iter().any(|r| r["id"] == "suppressions"));
    assert_eq!(ids, Some(false), "the root configuration was read");
}

#[test]
fn the_callers_git_configuration_does_not_move_the_history() {
    let mut repo = Repo::new();
    repo.commit(&[("src/lib.rs", "fn a() {}\n")]);
    repo.commit(&[("README.md", "x\n")]);
    let showroot = [
        ("GIT_CONFIG_COUNT", "2"),
        ("GIT_CONFIG_KEY_0", "log.showRoot"),
        ("GIT_CONFIG_VALUE_0", "false"),
        ("GIT_CONFIG_KEY_1", "diff.relative"),
        ("GIT_CONFIG_VALUE_1", "true"),
    ];
    let (output, file, _keep) = measure_env(repo.path(), &[], &showroot);
    let run = ok_run(&output, &file);
    assert_eq!(counts(&run, "process_commits"), (1.into(), 2.into()));
}

#[test]
fn an_ancestor_dated_after_the_commit_is_outside_its_window() {
    let mut repo = Repo::new();
    repo.commits = 10; // the parent is dated ten days after its child
    repo.commit(&[("README.md", "x\n")]);
    repo.commits = 0;
    repo.commit(&[("src/lib.rs", "fn a() {}\n")]);
    let (output, file, _keep) = measure(repo.path(), &[]);
    let run = ok_run(&output, &file);
    assert_eq!(counts(&run, "process_commits"), (0.into(), 1.into()));
}

#[test]
fn a_name_git_would_quote_is_read_as_written() {
    let mut repo = Repo::new();
    repo.commit(&[("README.md", "x\n")]);
    repo.commit(&[("src/a\"b\tc.rs", "fn a() {}\n")]);
    let (output, file, _keep) = measure(repo.path(), &[]);
    let run = ok_run(&output, &file);
    assert_eq!(counts(&run, "process_commits"), (1.into(), 2.into()));
}

#[test]
fn the_commits_own_size_bound_is_enforced() {
    let mut repo = Repo::new();
    repo.commit(&[
        (
            "maint-scorecard.toml",
            "[thresholds]\nmax_tree_bytes = 1024\n",
        ),
        ("src/a.rs", &"x".repeat(4096)),
    ]);
    let (output, _, _keep) = measure(repo.path(), &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("above the 1024 byte bound"),
        "{stderr}"
    );
}

#[test]
fn a_configuration_that_is_not_utf8_is_refused() {
    let mut repo = Repo::new();
    std::fs::write(
        repo.path().join("maint-scorecard.toml"),
        b"# a comment \xff\n[thresholds]\n",
    )
    .unwrap_or_else(|e| unreachable!("write: {e}"));
    let sha = repo.commit(&[]);
    let (output, file, _keep) = measure(repo.path(), &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success() && !file.exists());
    assert!(
        stderr.contains(&format!("{sha}:maint-scorecard.toml")) && stderr.contains("not UTF-8"),
        "{stderr}"
    );
}

#[test]
fn a_file_named_like_a_commit_is_a_path_not_a_commit() {
    // The parent is product work; the child only adds a file named after the parent's sha. A
    // reader that took that name for the parent's header would give the child no paths and the
    // parent an extra one, reading 0 of 1 instead of 1 of 2.
    let mut repo = Repo::new();
    let parent = repo.commit(&[("src/lib.rs", "fn a() {}\n")]);
    repo.commit(&[(parent.as_str(), "named after its parent commit\n")]);
    let (output, file, _keep) = measure(repo.path(), &[]);
    let run = ok_run(&output, &file);
    assert_eq!(counts(&run, "process_commits"), (1.into(), 2.into()));
}

#[test]
fn the_measurement_records_how_many_token_clone_groups_it_found() {
    let line = |n: usize| format!("    let a{n} = {n};\n");
    let body = (0..22).fold(String::new(), |body, n| body + &line(n));
    let copy = format!("fn f() {{\n{body}    a();\n}}\n");
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", &copy), ("src/b.rs", &copy)]);
    let (output, file, _keep) = measure(repo.path(), &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = json(&file);
    assert_eq!(run["token_clone_groups"], 1);
    let clones = metric(&run, "token_clones");
    assert_eq!(
        (clones["origin"].clone(), clones["numerator"].clone()),
        ("D1".into(), 50.into())
    );

    let disk = repo.path().join("off.toml");
    std::fs::write(&disk, "[metrics.token_clones]\nenabled = false\n")
        .unwrap_or_else(|e| unreachable!("write: {e}"));
    let (_, file, _keep) = measure(repo.path(), &["--config", &disk.to_string_lossy()]);
    assert!(json(&file)["token_clone_groups"].is_null());
}
