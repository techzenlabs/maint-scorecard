//! The readings that need the outside world. `nix` and `gh` are fakes on the binary's `PATH`, so
//! no test reaches the network or a nix store; cargo-machete, vulture and just are the real tools
//! where a test needs what they find, and fakes where it needs them to misbehave.

mod common;

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use maint_scorecard::outside::{
    flake_count, flake_url, instant, median_minutes, mentions, orphan_recipes, python_json,
    script_referenced,
};
use tempfile::TempDir;

use common::{Repo, json, measure, metric};

/// A directory of programs for the binary's `PATH`: the real git, and fakes written as scripts.
struct Bin {
    dir: TempDir,
}

impl Bin {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
        std::os::unix::fs::symlink(which("git"), dir.path().join("git"))
            .unwrap_or_else(|e| unreachable!("symlink: {e}"));
        Self { dir }
    }

    /// A program that records its arguments in `NAME.args`, one per line, then runs `body`.
    fn fake(&self, name: &str, body: &str) {
        let path = self.dir.path().join(name);
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\n{body}\n");
        std::fs::write(&path, script).unwrap_or_else(|e| unreachable!("write: {e}"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| unreachable!("chmod: {e}"));
    }

    fn args(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(format!("{name}.args"))).unwrap_or_default()
    }

    /// These programs and nothing else.
    fn alone(&self) -> OsString {
        self.dir.path().as_os_str().to_owned()
    }
}

fn which(program: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| unreachable!("{program} is not on PATH"))
}

fn ok_run(repo: &Path, path: &OsString) -> serde_json::Value {
    let (output, file, _keep) = measure(repo, &[], Some(path.as_os_str()));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    json(&file)
}

fn refusal(repo: &Path, path: &OsString) -> String {
    let (output, file, _keep) = measure(repo, &[], Some(path.as_os_str()));
    assert!(!output.status.success() && !file.exists());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn has_row(run: &serde_json::Value, id: &str) -> bool {
    run["metrics"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["id"] == id))
}

#[test]
fn flake_checks_is_read_through_nix_only_when_the_tree_has_a_flake() {
    let bin = Bin::new();
    bin.fake("nix", "echo 7");
    let mut repo = Repo::new();
    repo.commit(&[("README.md", "words\n")]);
    assert!(!has_row(&ok_run(repo.path(), &bin.alone()), "flake_checks"));

    let sha = repo.commit(&[("flake.nix", "{ outputs = _: { }; }\n")]);
    let run = ok_run(repo.path(), &bin.alone());
    let row = metric(&run, "flake_checks");
    assert_eq!(
        (row["value"].clone(), row["numerator"].clone()),
        (7.0.into(), 7.into())
    );
    let root = std::fs::canonicalize(repo.path()).unwrap_or_else(|e| unreachable!("{e}"));
    let reference = format!(
        "git+file://{}?rev={sha}#checks.x86_64-linux",
        root.display()
    );
    let args = bin.args("nix");
    assert!(
        args.starts_with("eval\n--json\n") && args.contains(&reference),
        "{args}"
    );
}

#[test]
fn a_flake_that_does_not_evaluate_and_a_missing_nix_are_no_reading() {
    let mut repo = Repo::new();
    repo.commit(&[("flake.nix", "{ outputs = _: { }; }\n")]);
    let failing = Bin::new();
    failing.fake("nix", "echo 'error: no such attribute' >&2\nexit 1");
    let run = ok_run(repo.path(), &failing.alone());
    let row = metric(&run, "flake_checks");
    assert!(row["value"].is_null() && run["score"].is_null(), "{run}");
    assert!(
        row["reason"]
            .as_str()
            .is_some_and(|r| r.contains("no such attribute")),
        "{row}"
    );

    let run = ok_run(repo.path(), &Bin::new().alone());
    assert_eq!(
        metric(&run, "flake_checks")["reason"],
        "nix is not installed"
    );
}

#[test]
fn a_failed_evaluation_is_no_reading_whatever_it_printed() {
    let mut repo = Repo::new();
    repo.commit(&[("flake.nix", "{ outputs = _: { }; }\n")]);
    let bin = Bin::new();
    bin.fake(
        "nix",
        "echo 7\necho 'error: evaluation aborted' >&2\nexit 1",
    );
    let run = ok_run(repo.path(), &bin.alone());
    let row = metric(&run, "flake_checks");
    assert!(
        row["value"].is_null() && row["numerator"].is_null(),
        "{row}"
    );
    assert!(run["score"].is_null(), "{run}");
    assert!(
        row["reason"]
            .as_str()
            .is_some_and(|r| r.contains("exited 1") && r.contains("evaluation aborted")),
        "{row}"
    );
}

#[test]
fn the_flake_reference_encodes_the_path_and_the_count_is_digits_only() {
    let url = flake_url(Path::new("/tmp/a b#c"), "abc", "aarch64-darwin");
    assert_eq!(
        url.as_deref(),
        Some("git+file:///tmp/a%20b%23c?rev=abc#checks.aarch64-darwin")
    );
    assert_eq!(flake_count("47\n"), Some(47));
    for unread in ["", "null", "-1", "+3", "2.5", "\"3\"", "1 2"] {
        assert_eq!(flake_count(unread), None, "{unread}");
    }
}

const LISTING: &str = r#"[
  {"createdAt": "2025-12-31T10:00:00Z", "updatedAt": "2025-12-31T10:10:00Z"},
  {"createdAt": "2025-12-31T12:00:00Z", "updatedAt": "2025-12-31T12:21:00Z"},
  {"createdAt": "2025-12-31T11:00:00Z", "updatedAt": "2025-12-31T11:25:30Z"},
  {"createdAt": "2025-12-31T09:00:00+01:00", "updatedAt": "2025-12-31T08:30:00Z"},
  {"createdAt": "2025-12-31T23:50:00Z", "updatedAt": "2026-01-01T00:30:00Z"}
]"#;

fn ci_repo() -> Repo {
    let mut repo = Repo::new();
    repo.commit(&[("maint-scorecard.toml", "[ci]\nworkflow = \"checks.yml\"\n")]);
    repo
}

#[test]
fn ci_minutes_is_off_until_a_workflow_is_configured() {
    let bin = Bin::new();
    bin.fake("gh", &format!("printf '%s\\n' '{LISTING}'"));
    let mut repo = Repo::new();
    repo.commit(&[("README.md", "words\n")]);
    assert!(!has_row(&ok_run(repo.path(), &bin.alone()), "ci_minutes"));
    assert_eq!(bin.args("gh"), "", "gh ran for a metric that is off");
}

#[test]
fn ci_minutes_is_the_median_of_the_runs_finished_by_the_commit_time() {
    let bin = Bin::new();
    bin.fake("gh", &format!("printf '%s\\n' '{LISTING}'"));
    let repo = ci_repo();
    let run = ok_run(repo.path(), &bin.alone());
    let row = metric(&run, "ci_minutes");
    // 10, 21, 25.5 and 30 minutes: the run that finished after the commit is not counted, and
    // the median 23.25 rounds half to even.
    assert_eq!(
        (row["value"].clone(), row["numerator"].clone()),
        (23.2.into(), 4.into()),
        "{row}"
    );
    let args = bin.args("gh");
    let committed = run["committed"].as_str().unwrap_or_default();
    assert!(committed.starts_with("2026-01-01T00:00:00"), "{committed}");
    for expected in [
        "run\nlist\n--workflow\nchecks.yml\n".to_owned(),
        "--event\npull_request\n--status\nsuccess\n".to_owned(),
        format!("--created\n<={committed}\n--limit\n300\n"),
        "--json\ncreatedAt,updatedAt\n".to_owned(),
    ] {
        assert!(args.contains(&expected), "{expected} not in {args}");
    }
}

#[test]
fn a_failing_gh_refuses_with_its_error() {
    let bin = Bin::new();
    bin.fake("gh", "echo 'HTTP 404: workflow not found' >&2\nexit 1");
    let stderr = refusal(ci_repo().path(), &bin.alone());
    assert!(stderr.contains("HTTP 404: workflow not found"), "{stderr}");
}

#[test]
fn no_gh_and_no_green_run_are_no_reading() {
    let repo = ci_repo();
    let run = ok_run(repo.path(), &Bin::new().alone());
    assert_eq!(metric(&run, "ci_minutes")["reason"], "gh is not installed");

    let empty = Bin::new();
    empty.fake("gh", "echo '[]'");
    let run = ok_run(repo.path(), &empty.alone());
    let row = metric(&run, "ci_minutes");
    assert!(
        row["value"].is_null()
            && row["reason"]
                .as_str()
                .is_some_and(|r| r.contains("no green")),
        "{row}"
    );
}

#[test]
fn the_median_reads_the_latest_hundred_runs_by_creation() {
    // The earliest-created run lasted 30 minutes and is listed last; the hundred after it are
    // fifty of 10 minutes and fifty of 20.
    let mut runs = Vec::new();
    for n in 0..100 {
        let minutes = if n % 2 == 0 { 10 } else { 20 };
        runs.push(format!(
            r#"{{"createdAt": "2025-12-30T{:02}:{:02}:00Z", "updatedAt": "2025-12-30T{:02}:{:02}:00Z"}}"#,
            1 + n / 60,
            n % 60,
            1 + (n + minutes) / 60,
            (n + minutes) % 60
        ));
    }
    runs.push(
        r#"{"createdAt": "2025-12-29T00:00:00Z", "updatedAt": "2025-12-29T00:30:00Z"}"#.to_owned(),
    );
    let listing = format!("[{}]", runs.join(","));
    let got = median_minutes(&listing, 1_767_225_600).map_err(|e| e.to_string());
    assert_eq!(got, Ok(Some((15.0, 100))));
    assert_eq!(median_minutes("", 0).map_err(|e| e.to_string()), Ok(None));
    let bad = median_minutes(r#"[{"createdAt": "x", "updatedAt": "y"}]"#, 0);
    assert!(bad.is_err_and(|e| e.to_string().contains("gh printed a run time")));
}

#[test]
fn a_timestamp_is_read_with_its_offset_and_fraction() {
    assert_eq!(instant("1970-01-01T00:00:00Z"), Some((0, 0)));
    assert_eq!(instant("2026-01-01T00:00:00Z"), Some((1_767_225_600, 0)));
    assert_eq!(
        instant("2026-01-01T01:30:00+01:30"),
        Some((1_767_225_600, 0))
    );
    assert_eq!(instant("1969-12-31T23:00:00-01:00"), Some((0, 0)));
    assert_eq!(
        instant("2024-02-29T00:00:00.25Z"),
        Some((1_709_164_800, 250_000_000))
    );
    for bad in [
        "2026-01-01",
        "2026-13-01T00:00:00Z",
        "2026-01-01T24:00:00Z",
        "2026-01-01T00:00:00",
        "2026-01-01T00:00:00.Z",
        "99999999999999-01-01T00:00:00Z",
    ] {
        assert_eq!(instant(bad), None, "{bad}");
    }
}

#[test]
fn orphans_sum_unused_crates_dead_python_and_unreferenced_recipes_and_scripts() {
    let mut repo = Repo::new();
    repo.commit(&[
        (
            "Cargo.toml",
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nserde = \"1\"\n",
        ),
        ("src/main.rs", "fn main() {}\n"),
        (
            "justfile",
            "build:\n    python3 scripts/used.py\n\nevery: helper\n    echo done\n\n\
             helper:\n    echo help\n\nlonely:\n    echo alone\n",
        ),
        (
            "README.md",
            "Run `just build`. The lonely-two task is gone.\n",
        ),
        ("scripts/used.py", "import imported\n\nimported.run()\n"),
        ("scripts/imported.py", "def run():\n    return 1\n"),
        ("scripts/self.py", "# self.py names itself\nprint(1)\n"),
        ("scripts/lib/helper.py", "VALUE = 1\n"),
        ("scripts/dead.py", "import os\n"),
        (
            "maint-scorecard.toml",
            "[orphans]\npython = [\"scripts\"]\n",
        ),
    ]);
    let (output, file, _keep) = measure(repo.path(), &[], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = json(&file);
    assert_eq!(metric(&run, "orphans")["value"], 6.0, "{run}");
    assert_eq!(
        run["orphan_parts"],
        serde_json::json!({
            "unused_crates": 1,
            "vulture80": 1,
            "orphans": ["recipe every", "recipe lonely", "scripts/dead.py", "scripts/self.py"],
        })
    );
}

#[test]
fn an_exit_code_that_disagrees_with_the_output_refuses() {
    let mut repo = Repo::new();
    repo.commit(&[
        ("Cargo.toml", "[package]\nname = \"x\"\n"),
        ("scripts/a.py", "import os\n"),
    ]);
    for (body, expected) in [
        (
            "exit 1",
            "cargo-machete exited 1 but its output lists 0 findings",
        ),
        (
            "printf '\\tserde\\n'\nexit 0",
            "cargo-machete exited 0 but its output lists 1 findings",
        ),
        ("exit 2", "cargo-machete . exited 2"),
    ] {
        let bin = Bin::new();
        bin.fake("cargo-machete", body);
        let stderr = refusal(repo.path(), &bin.alone());
        assert!(stderr.contains(expected), "{expected} not in {stderr}");
    }

    repo.commit(&[(
        "maint-scorecard.toml",
        "[orphans]\npython = [\"scripts\"]\n",
    )]);
    let bin = Bin::new();
    bin.fake("cargo-machete", "exit 0");
    bin.fake("vulture", "exit 3");
    let stderr = refusal(repo.path(), &bin.alone());
    assert!(
        stderr.contains("vulture exited 3 but its output lists 0 findings"),
        "{stderr}"
    );
    assert_eq!(bin.args("vulture"), "scripts\n--min-confidence\n80\n");
}

#[test]
fn a_missing_orphan_tool_is_no_reading() {
    let mut repo = Repo::new();
    repo.commit(&[("Cargo.toml", "[package]\nname = \"x\"\n")]);
    let run = ok_run(repo.path(), &Bin::new().alone());
    assert_eq!(
        metric(&run, "orphans")["reason"],
        "cargo-machete is not installed"
    );
    assert!(run.get("orphan_parts").is_none(), "{run}");
}

#[test]
fn vulture_gets_the_configured_excludes_joined() {
    let mut repo = Repo::new();
    repo.commit(&[
        ("tools/a.py", "import os\n"),
        ("bin/b.py", "import os\n"),
        ("one.py", "import os\n"),
        (
            "maint-scorecard.toml",
            "[orphans]\npython = [\"tools\", \"gone\", \"./bin/\", \"one.py\", \"tool\"]\n\
             python_exclude = [\"tools/a.py\", \"*_rest.py\"]\n",
        ),
    ]);
    let bin = Bin::new();
    bin.fake("vulture", "exit 0");
    ok_run(repo.path(), &bin.alone());
    assert_eq!(
        bin.args("vulture"),
        "tools\n./bin/\none.py\n--min-confidence\n80\n--exclude\ntools/a.py,*_rest.py\n"
    );
}

#[test]
fn a_configured_python_path_the_commit_lacks_is_not_read() {
    let mut repo = Repo::new();
    repo.commit(&[
        ("README.md", "nothing here\n"),
        ("maint-scorecard.toml", "[orphans]\npython = [\"tools\"]\n"),
    ]);
    let bin = Bin::new();
    bin.fake("vulture", "echo 'tools could not be found' >&2\nexit 1");
    let run = ok_run(repo.path(), &bin.alone());
    assert_eq!(metric(&run, "orphans")["value"], 0.0, "{run}");
    assert_eq!(run["orphan_parts"]["vulture80"], 0, "{run}");
    assert_eq!(bin.args("vulture"), "");
}

#[test]
fn a_name_is_mentioned_only_with_no_word_or_hyphen_beside_it() {
    assert!(mentions("run `just lint` now", "lint"));
    assert!(mentions("lint", "lint"));
    assert!(mentions("lints lint-all (lint)", "lint"));
    for unmentioned in ["lints", "pre-lint", "lint-all", "lint_x", "élint", "lint2"] {
        assert!(!mentions(unmentioned, "lint"), "{unmentioned}");
    }
}

#[test]
fn a_recipe_is_referenced_by_another_recipe_or_the_references() {
    let recipes = [
        ("a".to_owned(), r#"{"body": [["just b"]]}"#.to_owned()),
        (
            "b".to_owned(),
            r#"{"body": [["a"]], "name": "b"}"#.to_owned(),
        ),
        ("c".to_owned(), r#"{"name": "c"}"#.to_owned()),
        ("d".to_owned(), r#"{"name": "d"}"#.to_owned()),
    ];
    assert_eq!(orphan_recipes(&recipes, "see d-e and `d`"), ["recipe c"]);
}

#[test]
fn a_script_is_referenced_by_its_file_name_or_an_import_of_its_stem() {
    assert!(script_referenced(
        "scripts/gen.py",
        "python3 scripts/gen.py"
    ));
    assert!(script_referenced("scripts/gen.py", "from gen import main"));
    assert!(script_referenced("scripts/gen.py", "import gen\n"));
    assert!(!script_referenced("scripts/gen.py", "import generate"));
    assert!(!script_referenced("scripts/a.b.py", "import aXb"));
}

#[test]
fn an_import_inside_a_longer_word_is_not_a_reference() {
    assert!(!script_referenced("scripts/gen.py", "ximport gen\n"));
    assert!(!script_referenced(
        "scripts/gen.py",
        "_from gen import main\n"
    ));
    assert!(script_referenced("scripts/gen.py", "(import gen)\n"));
}

/// The orphan scripts of a repository holding `files`, measured with the real tools.
fn orphan_scripts_of(files: &[(&str, &str)]) -> serde_json::Value {
    let mut repo = Repo::new();
    repo.commit(files);
    let (output, file, _keep) = measure(repo.path(), &[], None);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    json(&file)["orphan_parts"]["orphans"].clone()
}

#[test]
fn a_script_name_does_not_form_across_the_end_of_one_file_and_the_start_of_the_next() {
    // `zz.md` is the last reference in path order and ends in `a`; the justfile starts with `b`.
    let orphans = orphan_scripts_of(&[
        ("justfile", "b:\n    echo b\n"),
        ("scripts/ab", "echo hi\n"),
        ("zz.md", "the last word is a"),
        (
            "maint-scorecard.toml",
            "[orphans]\nscripts = [\"scripts/*\"]\n",
        ),
    ]);
    assert_eq!(orphans, serde_json::json!(["recipe b", "scripts/ab"]));
}

#[test]
fn a_copy_of_a_scripts_text_in_another_file_still_references_it() {
    let orphans = orphan_scripts_of(&[
        ("scripts/gen.py", "import gen\n"),
        ("docs/a.md", "import gen\n"),
    ]);
    assert_eq!(orphans, serde_json::json!([]));
}

#[test]
fn a_recipe_record_is_written_as_python_writes_json() {
    let value = serde_json::json!({"b": [1, true, null], "a": "é\t\"\\\u{1f600}~\u{7f}"});
    let mut out = String::new();
    python_json(&value, &mut out);
    assert_eq!(
        out,
        r#"{"a": "\u00e9\t\"\\\ud83d\ude00~\u007f", "b": [1, true, null]}"#
    );
}
