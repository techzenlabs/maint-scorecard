//! Complexity and hotspots through the binary, with the real lizard and with stand-ins for it.

mod common;

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{Repo, json, measure, measure_env, metric};
use tempfile::TempDir;

/// A Rust function whose cyclomatic complexity is `1 + branches`, and 3 lines per branch plus 3
/// of lizard's NLOC.
fn function(name: &str, branches: u32) -> String {
    let branches = (1..=branches)
        .map(|n| format!("    if x == {n} {{\n        return {n};\n    }}\n"))
        .collect::<Vec<_>>()
        .concat();
    format!("fn {name}(x: i32) -> i32 {{\n{branches}    0\n}}\n")
}

/// The directory on `PATH` holding `program`.
fn found(program: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| unreachable!("{program} is not on PATH"))
}

/// A directory holding an executable `lizard` script with `body`, put first on `PATH`.
fn stand_in(body: &str) -> (TempDir, OsString) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let script = dir.path().join("lizard");
    std::fs::write(&script, format!("#!/bin/sh\n{body}\n"))
        .unwrap_or_else(|e| unreachable!("write: {e}"));
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .unwrap_or_else(|e| unreachable!("chmod: {e}"));
    let mut dirs = vec![dir.path().to_path_buf()];
    dirs.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let path = std::env::join_paths(dirs).unwrap_or_else(|e| unreachable!("join: {e}"));
    (dir, path)
}

fn config(repo: &Repo, text: &str) -> String {
    let file = repo.path().join("scorecard.toml");
    std::fs::write(&file, text).unwrap_or_else(|e| unreachable!("write: {e}"));
    file.to_string_lossy().into_owned()
}

fn run(repo: &Repo, config_file: &str, path: Option<&OsStr>) -> serde_json::Value {
    let (output, file, _keep) = measure(repo.path(), &["--config", config_file], path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    json(&file)
}

fn refusal(repo: &Repo, path: &OsStr) -> String {
    let (output, file, _keep) = measure(repo.path(), &[], Some(path));
    assert!(!output.status.success() && !file.exists());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn complex_functions_count_the_lines_of_functions_above_the_threshold() {
    let mut repo = Repo::new();
    let source = format!("{}\n{}", function("complex", 10), function("simple", 9));
    repo.commit(&[("src/a.rs", &source)]);
    let got = run(&repo, &config(&repo, ""), None);
    let row = metric(&got, "complex_functions");
    assert_eq!(
        (&row["numerator"], &row["denominator"]),
        (&33.into(), &63.into()),
        "{row}"
    );
    assert_eq!(got["files"][0], serde_json::json!(["src/a.rs", 63, 1, 21]));
    assert!(got["external_tools"]["lizard"].is_string(), "{got}");
}

#[test]
fn a_hotspot_is_busy_and_complex_at_once() {
    let mut repo = Repo::new();
    for n in 0..3 {
        repo.commit(&[
            ("src/busy.rs", &format!("{}// {n}\n", function("a", 4))),
            ("src/plain.rs", &format!("fn b() {{}}\n// {n}\n")),
        ]);
    }
    repo.commit(&[("src/quiet.rs", &function("c", 9))]);
    let busy = |commits: u64, ccn: u64| {
        let text = format!("[thresholds]\nhotspot_commits = {commits}\nhotspot_ccn = {ccn}\n");
        let got = run(&repo, &config(&repo, &text), None);
        (
            metric(&got, "hotspots")["value"].clone(),
            got["hotspot_files"].clone(),
        )
    };
    assert_eq!(busy(3, 5), (1.0.into(), serde_json::json!(["src/busy.rs"])));
    assert_eq!(busy(3, 6), (0.0.into(), serde_json::json!([])));
    assert_eq!(busy(4, 5), (0.0.into(), serde_json::json!([])));
}

#[test]
fn lizard_runs_once_however_many_metrics_read_it() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", &function("a", 2))]);
    let log = repo.path().join("calls.log");
    let real = found("lizard");
    let (_keep, path) = stand_in(&format!(
        "echo \"$*\" >> '{}'\nexec '{}' \"$@\"",
        log.display(),
        real.display()
    ));
    run(&repo, &config(&repo, ""), Some(&path));
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(
        calls.lines().filter(|call| call.contains("--csv")).count(),
        1,
        "{calls}"
    );

    std::fs::remove_file(&log).unwrap_or_else(|e| unreachable!("rm: {e}"));
    let off = "[metrics.complex_functions]\nenabled = false\n[metrics.hotspots]\nenabled = false\n";
    let got = run(&repo, &config(&repo, off), Some(&path));
    assert!(!log.exists(), "lizard ran with both its metrics disabled");
    assert_eq!(got["files"][0].as_array().map(Vec::len), Some(3));
}

#[test]
fn without_lizard_both_metrics_have_no_reading_and_files_have_three_facts() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", &function("a", 2))]);
    let only_git = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    std::os::unix::fs::symlink(found("git"), only_git.path().join("git"))
        .unwrap_or_else(|e| unreachable!("symlink: {e}"));
    let got = run(&repo, &config(&repo, ""), Some(only_git.path().as_os_str()));
    for id in ["complex_functions", "hotspots"] {
        let reason = metric(&got, id)["reason"].as_str().unwrap_or_default();
        assert!(reason.contains("lizard is not on PATH"), "{id}: {reason}");
    }
    assert_eq!(
        got["missing"],
        serde_json::json!(["complex_functions", "hotspots"])
    );
    assert!(got["score"].is_null() && got["external_tools"] == serde_json::json!({}));
    assert_eq!(got["files"][0], serde_json::json!(["src/a.rs", 9, 1]));
}

#[test]
fn lizard_failing_is_a_refusal_not_a_zero() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    let (_keep, path) =
        stand_in("echo 1.0\n[ \"$1\" = --version ] || { echo broken >&2; exit 1; }");
    let stderr = refusal(&repo, &path);
    assert!(
        stderr.contains("lizard --csv -t 4 exited 1: broken"),
        "{stderr}"
    );
}

#[test]
fn lizard_output_that_is_not_its_csv_is_refused() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    let (_keep, path) = stand_in("echo 'not,csv'");
    let stderr = refusal(&repo, &path);
    assert!(
        stderr.contains("lizard printed a row with 2 fields, not 11: not,csv"),
        "{stderr}"
    );

    let row = "1,1,5,0,1,\"a@1-1@src/a.rs\",\"src/a.rs\",\"a\",\"a\",1,1,EXTRA";
    let (_keep, path) = stand_in(&format!("echo '{row}'"));
    let stderr = refusal(&repo, &path);
    assert!(
        stderr.contains("lizard printed a row with 12 fields, not 11"),
        "{stderr}"
    );
}

#[test]
fn a_code_path_lizard_cannot_be_given_leaves_no_reading() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a\nb.rs", "fn a() {}\n")]);
    let got = run(&repo, &config(&repo, ""), None);
    let reason = metric(&got, "complex_functions")["reason"].clone();
    assert!(
        reason
            .as_str()
            .is_some_and(|r| r.contains("holds a line break")),
        "{reason}"
    );

    let mut repo = Repo::new();
    let name = Path::new(OsStr::from_bytes(b"src/\xff.rs"));
    std::fs::create_dir_all(repo.path().join("src")).unwrap_or_else(|e| unreachable!("{e}"));
    std::fs::write(repo.path().join(name), "fn a() {}\n").unwrap_or_else(|e| unreachable!("{e}"));
    repo.commit(&[]);
    let got = run(&repo, &config(&repo, ""), None);
    let reason = metric(&got, "hotspots")["reason"].clone();
    assert!(
        reason
            .as_str()
            .is_some_and(|r| r.contains("git printed as invalid UTF-8")),
        "{reason}"
    );

    // lizard's CSV prints a path's quote unescaped, so the path would come back as another.
    let mut repo = Repo::new();
    repo.commit(&[("src/say\"hi\".rs", "fn a() {}\n")]);
    let got = run(&repo, &config(&repo, ""), None);
    let reason = metric(&got, "complex_functions")["reason"].clone();
    assert!(
        reason
            .as_str()
            .is_some_and(|r| r.contains("holds a double quote")),
        "{reason}"
    );

    // The repository's own info/attributes still drops a file from the export.
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    std::fs::write(
        repo.path().join(".git/info/attributes"),
        "src/a.rs export-ignore\n",
    )
    .unwrap_or_else(|e| unreachable!("{e}"));
    let got = run(&repo, &config(&repo, ""), None);
    let reason = metric(&got, "complex_functions")["reason"].clone();
    assert!(
        reason
            .as_str()
            .is_some_and(|r| r.contains("is in the tree but not in its export")),
        "{reason}"
    );
}

#[test]
fn a_code_name_that_is_not_utf8_leaves_no_reading_when_it_decodes_to_another_files_name() {
    // `src/\xff.rs` decodes to `src/\u{FFFD}.rs`, the name of a file the export holds, so the
    // export check alone would pass it and lizard would read only the simple file.
    let mut repo = Repo::new();
    let invalid = Path::new(OsStr::from_bytes(b"src/\xff.rs"));
    std::fs::create_dir_all(repo.path().join("src")).unwrap_or_else(|e| unreachable!("{e}"));
    std::fs::write(repo.path().join(invalid), function("complex", 11))
        .unwrap_or_else(|e| unreachable!("{e}"));
    repo.commit(&[("src/\u{FFFD}.rs", &function("simple", 0))]);
    let got = run(&repo, &config(&repo, ""), None);
    for id in ["complex_functions", "hotspots"] {
        let reason = metric(&got, id)["reason"].clone();
        assert!(
            reason
                .as_str()
                .is_some_and(|r| r.contains("git printed as invalid UTF-8")),
            "{id}: {reason}"
        );
    }
}

#[test]
fn a_first_path_that_starts_with_a_byte_order_mark_is_still_read() {
    // lizard reads its file list as UTF-8 with a byte-order mark when it starts with one, so this
    // path, listed first, would lose its first character and the file would read as empty.
    let mut repo = Repo::new();
    repo.commit(&[("\u{FEFF}a.rs", &function("complex", 11))]);
    let got = run(&repo, &config(&repo, ""), None);
    let row = metric(&got, "complex_functions");
    assert_eq!(
        (&row["numerator"], &row["denominator"]),
        (&36.into(), &36.into()),
        "{row}"
    );
    assert_eq!(
        got["files"][0],
        serde_json::json!(["\u{FEFF}a.rs", 36, 1, 12])
    );
}

#[test]
fn a_file_the_trees_attributes_leave_out_of_an_archive_is_still_measured() {
    let mut repo = Repo::new();
    repo.commit(&[
        (".gitattributes", "tests/** export-ignore\n"),
        ("src/a.rs", &function("a", 1)),
        ("tests/t.rs", &function("t", 11)),
    ]);
    let got = run(&repo, &config(&repo, ""), None);
    let row = metric(&got, "complex_functions");
    assert_eq!(
        (&row["numerator"], &row["denominator"]),
        (&36.into(), &42.into()),
        "{row}"
    );
}

#[test]
fn the_users_global_attributes_do_not_change_the_export() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    let home = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let attributes = home.path().join("attributes");
    std::fs::write(&attributes, "*.rs export-ignore\n").unwrap_or_else(|e| unreachable!("{e}"));
    let global = home.path().join("gitconfig");
    let text = format!("[core]\n\tattributesFile = {}\n", attributes.display());
    std::fs::write(&global, text).unwrap_or_else(|e| unreachable!("{e}"));
    let env = [("GIT_CONFIG_GLOBAL", global.as_os_str())];
    let (output, file, _keep) = measure_env(repo.path(), &[], &env);
    assert!(output.status.success(), "{output:?}");
    let got = json(&file);
    assert_eq!(metric(&got, "complex_functions")["denominator"], 1, "{got}");
}

#[test]
fn only_code_files_in_the_tree_can_be_hotspots() {
    let mut repo = Repo::new();
    for n in 0..3 {
        repo.commit(&[
            ("README.md", &format!("{n}\n")),
            ("gone.rs", &format!("fn g() {{}}\n// {n}\n")),
            ("src/b.rs", &format!("{}// {n}\n", function("b", 1))),
        ]);
    }
    repo.git(&["rm", "-q", "gone.rs"]);
    repo.commit(&[]);
    let text = "[thresholds]\nhotspot_commits = 3\nhotspot_ccn = 0\n";
    let got = run(&repo, &config(&repo, text), None);
    assert_eq!(got["hotspot_files"], serde_json::json!(["src/b.rs"]));
    assert_eq!(metric(&got, "hotspots")["value"], 1.0);
}

#[test]
fn function_lines_summing_below_zero_are_refused() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    let row = "-5,1,5,0,1,\"a@1-1@src/a.rs\",\"src/a.rs\",\"a\",\"a\",1,1";
    let (_keep, path) = stand_in(&format!("echo '{row}'"));
    let stderr = refusal(&repo, &path);
    assert!(
        stderr.contains("lizard printed function lines summing to -5"),
        "{stderr}"
    );
}

#[test]
fn lizard_is_stopped_at_its_deadline_and_its_output_cap() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    let text = config(&repo, "[thresholds]\nlizard_timeout_seconds = 1\n");
    let (_keep, path) = stand_in("[ \"$1\" = --version ] && echo 1.0 || exec sleep 30");
    let (output, _, _keep_out) = measure(repo.path(), &["--config", &text], Some(&path));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && stderr.contains("lizard --csv -t 4 ran past 1s"),
        "{stderr}"
    );

    let (_keep, path) =
        stand_in("[ \"$1\" = --version ] && echo 1.0 || exec head -c 40000000 /dev/zero");
    let stderr = refusal(&repo, &path);
    assert!(
        stderr.contains("lizard --csv -t 4 wrote more than"),
        "{stderr}"
    );
}

#[test]
fn a_worker_holding_lizards_output_is_stopped_at_the_deadline() {
    // The stand-in exits at once and leaves a worker holding its stdout. Waiting for the pipe to
    // close would take the worker's ten seconds and then measure; the deadline has to cover the
    // pipe, and the kill has to reach the worker, which is not the program the run started.
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", "fn a() {}\n")]);
    let text = config(&repo, "[thresholds]\nlizard_timeout_seconds = 1\n");
    let scratch = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let pid_file = scratch.path().join("worker.pid");
    let (_keep, path) = stand_in(&format!(
        "[ \"$1\" = --version ] && echo 1.0 && exit 0\nsh -c 'echo $$ > {}; exec sleep 10' &\nexit 0",
        pid_file.display()
    ));
    let started = Instant::now();
    let (output, file, _keep_out) = measure(repo.path(), &["--config", &text], Some(&path));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && !file.exists() && stderr.contains("ran past 1s"),
        "{stderr}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "{:?}",
        started.elapsed()
    );
    let pid = std::fs::read_to_string(&pid_file).unwrap_or_else(|e| unreachable!("pid: {e}"));
    let stat = PathBuf::from(format!("/proc/{}/stat", pid.trim()));
    // A killed worker whose parent is gone may stay a zombie until something reaps it.
    let alive = || {
        std::fs::read_to_string(&stat).is_ok_and(|s| {
            s.rsplit_once(") ")
                .is_some_and(|(_, rest)| !rest.starts_with('Z'))
        })
    };
    let waited = Instant::now();
    while alive() && waited.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(), "the worker {} outlived the deadline", pid.trim());
}

#[test]
fn a_lizard_timeout_too_long_for_a_deadline_still_measures() {
    let mut repo = Repo::new();
    repo.commit(&[("src/a.rs", &function("a", 11))]);
    let text = config(
        &repo,
        "[thresholds]\nlizard_timeout_seconds = 9223372036854775807\n",
    );
    let got = run(&repo, &text, None);
    assert_eq!(metric(&got, "complex_functions")["numerator"], 36);
}
