//! Each reading against a tree built in memory, so every count is one the test can state.

use maint_scorecard::config::{Band, Config};
use maint_scorecard::disk::Disk;
use maint_scorecard::history::History;
use maint_scorecard::lizard::Lizard;
use maint_scorecard::measure::{band_score, measure_tree};
use maint_scorecard::metric::Metric;
use maint_scorecard::readings::{Facts, Inputs, Reading, cites_issue, hotspot_files, read};
use maint_scorecard::tree::{Tree, lines};

fn reading(metric: Metric, files: &[(&str, &str)], history: &History, config: &Config) -> Reading {
    let tree = Tree::from_texts("0", 0, files);
    let facts = Facts::gather(&tree, config, history);
    let disk = Disk::none();
    let lizard = Lizard::default();
    let inputs = Inputs {
        tree: &tree,
        history,
        config,
        facts: &facts,
        disk: &disk,
        lizard: &lizard,
    };
    read(metric, &inputs).unwrap_or_else(|e| unreachable!("a tool-free reading refused: {e}"))
}

fn parsed(text: &str) -> Config {
    Config::parse(text, "test").unwrap_or_else(|e| unreachable!("{e}"))
}

fn value(part: u64, whole: Option<u64>, value: f64) -> Reading {
    Reading::Value {
        value,
        numerator: part,
        denominator: whole,
    }
}

#[test]
fn lines_split_where_python_splitlines_does() {
    let text = "a\nb\r\nc\rd\u{0c}e\u{2028}f\u{85}g\n";
    assert_eq!(
        lines(text).collect::<Vec<_>>(),
        ["a", "b", "c", "d", "e", "f", "g"]
    );
    assert_eq!(lines("a\n\n").collect::<Vec<_>>(), ["a", ""]);
    assert_eq!(lines("").count(), 0);
    assert_eq!(lines("no break").collect::<Vec<_>>(), ["no break"]);
}

#[test]
fn an_issue_citation_stands_alone() {
    for cited in ["// see #12", "# fixed in #99999.", "// (#7)", "#3"] {
        assert!(cites_issue(cited), "{cited} cites an issue");
    }
    for plain in [
        "// x#12",
        "// ##12",
        "// #123456",
        "// #12a",
        "// #",
        "// color #fff",
    ] {
        assert!(!cites_issue(plain), "{plain} cites no issue");
    }
}

#[test]
fn issue_citations_count_comment_lines_by_language() {
    let files = [
        (
            "src/a.rs",
            "// see #4\n// plain\nlet x = 1; // #5 is code, not a comment line\n",
        ),
        ("tool.py", "# from #6\nx = 1\n"),
    ];
    let got = reading(
        Metric::IssueCitations,
        &files,
        &History::default(),
        &Config::default(),
    );
    assert_eq!(got, value(2, Some(3), 100.0 * 2.0 / 3.0));
}

#[test]
fn a_repeated_window_counts_every_line_it_covers_once() {
    let block = (0..10)
        .map(|n| format!("select {n};\n"))
        .collect::<Vec<_>>()
        .concat();
    let config = parsed("[thresholds]\nwindow_lines = 10\n");
    let other = format!("{block}select   42;\n-- a comment line is skipped\n");
    let files = [("sql/a.sql", block.as_str()), ("sql/b.sql", other.as_str())];
    let got = reading(Metric::WindowClones, &files, &History::default(), &config);
    assert_eq!(got, value(20, Some(21), 100.0 * 20.0 / 21.0));
}

#[test]
fn large_files_share_counts_only_files_over_the_threshold() {
    let config = parsed("[thresholds]\nlarge_file_lines = 2\n");
    let files = [
        ("src/big.rs", "a\nb\n\nc\n"),
        ("src/small.rs", "a\n"),
        ("notes.txt", "a\nb\nc\nd\n"),
    ];
    let got = reading(Metric::LargeFiles, &files, &History::default(), &config);
    assert_eq!(got, value(3, Some(4), 75.0));
}

#[test]
fn tooling_ratio_stops_rust_product_lines_at_the_test_module() {
    let files = [
        ("src/lib.rs", "fn a() {}\n\n#[cfg(test)]\nmod tests {}\n"),
        ("src/page.html", "<p>\n</p>\n"),
        ("scripts/x.py", "a = 1\nb = 2\nc = 3\n"),
    ];
    let got = reading(
        Metric::ToolingRatio,
        &files,
        &History::default(),
        &Config::default(),
    );
    assert_eq!(got, value(3, Some(3), 1.0));
}

#[test]
fn a_ratio_over_an_empty_product_has_no_reading() {
    let files = [("scripts/x.py", "a = 1\n")];
    let got = reading(
        Metric::ToolingRatio,
        &files,
        &History::default(),
        &Config::default(),
    );
    assert!(matches!(got, Reading::Missing { .. }), "{got:?}");
}

#[test]
fn stale_doc_paths_check_backticked_paths_under_the_top_level_directories() {
    let files = [
        (
            "README.md",
            "See `src/lib.rs`, `src/gone.rs`, `docs/guide.md`, `docs/` and `target/x` and `cfg.toml`.\n",
        ),
        ("src/lib.rs", ""),
        ("docs/guide.md", ""),
    ];
    let got = reading(
        Metric::StaleDocPaths,
        &files,
        &History::default(),
        &Config::default(),
    );
    assert_eq!(got, value(1, Some(3), 100.0 / 3.0));
}

#[test]
fn process_commits_touch_no_product_path_and_empty_commits_are_not_counted() {
    let history = History::from_commits(
        90,
        &[
            &["src/a.rs"],
            &["README.md"],
            &[],
            &["docs/x.md", "src/b.rs"],
        ],
    );
    let got = reading(Metric::ProcessCommits, &[], &history, &Config::default());
    assert_eq!(got, value(1, Some(3), 100.0 / 3.0));
}

#[test]
fn suppressions_count_per_ten_thousand_code_lines() {
    let files = [(
        "src/a.rs",
        "#[allow(dead_code)]\nfn a() {}\n#![allow(x)]\nfn b() {}\n",
    )];
    let got = reading(
        Metric::Suppressions,
        &files,
        &History::default(),
        &Config::default(),
    );
    assert_eq!(got, value(2, Some(4), 5_000.0));
}

#[test]
fn excluded_paths_are_never_measured() {
    let files = [("vendor/x/big.rs", "a\nb\nc\n"), ("src/a.rs", "a\n")];
    let config = parsed("[thresholds]\nlarge_file_lines = 2\n");
    let got = reading(Metric::LargeFiles, &files, &History::default(), &config);
    assert_eq!(got, value(0, Some(1), 0.0));
}

#[test]
fn the_band_is_linear_between_green_and_red_and_clamped() {
    let band = Band {
        green: 10.0,
        red: 50.0,
        weight: 1,
    };
    assert!((band_score(band, 30.0) - 50.0).abs() < 1e-9);
    assert!((band_score(band, 5.0) - 100.0).abs() < 1e-9);
    assert!(band_score(band, 90.0).abs() < 1e-9);
    let inverted = Band {
        green: 100.0,
        red: 0.0,
        weight: 1,
    };
    assert!((band_score(inverted, 25.0) - 25.0).abs() < 1e-9);
}

#[test]
fn a_missing_reading_leaves_no_score_but_a_partial_one() {
    let tree = Tree::from_texts("0", 0, &[("scripts/x.py", "a = 1\n")]);
    let got = measure_tree(
        &tree,
        &History::default(),
        &Config::default(),
        &Disk::none(),
    )
    .map_err(|e| e.to_string());
    let got = got
        .as_ref()
        .map(|m| (m.score, m.partial_score.is_some(), m.missing.clone()));
    // An in-memory tree is not on disk for lizard to read either.
    assert_eq!(
        got,
        Ok((
            None,
            true,
            vec!["complex_functions", "hotspots", "tooling_ratio"]
        ))
    );
}

#[test]
fn a_disabled_metric_is_neither_read_nor_weighed() {
    let off = "[metrics.tooling_ratio]\nenabled = false\n[metrics.complex_functions]\nenabled = false\n\
               [metrics.hotspots]\nenabled = false\n";
    let config = Config::parse(off, "test");
    let tree = Tree::from_texts("0", 0, &[("scripts/x.py", "a = 1\n")]);
    let got =
        config.and_then(|config| measure_tree(&tree, &History::default(), &config, &Disk::none()));
    let got = got.map(|m| {
        (
            m.score.is_some(),
            m.metrics.iter().any(|r| r.id == "tooling_ratio"),
        )
    });
    assert_eq!(got.map_err(|e| e.to_string()), Ok((true, false)));
}

#[test]
fn a_ratio_with_nothing_on_either_side_reads_zero() {
    let files = [("src/lib.rs", "fn a() {}\n")];
    let got = reading(
        Metric::ConfigComments,
        &files,
        &History::default(),
        &Config::default(),
    );
    assert_eq!(got, value(0, Some(0), 0.0));
}

#[test]
fn a_window_repeated_inside_one_file_counts_and_a_unique_one_does_not() {
    let block = (0..3)
        .map(|n| format!("line {n}\n"))
        .collect::<Vec<_>>()
        .concat();
    let text = format!("{block}unique\n{block}");
    let files = [
        ("sql/a.sql", text.as_str()),
        ("sql/b.sql", "other\nlines\nhere\n"),
    ];
    let config = parsed("[thresholds]\nwindow_lines = 3\n");
    let got = reading(Metric::WindowClones, &files, &History::default(), &config);
    assert_eq!(got, value(6, Some(10), 60.0));
}

#[test]
fn the_configured_rust_product_paths_count_up_to_the_test_module() {
    let files = [(
        "engine/lib.rs",
        "fn a() {}\nfn b() {}\n#[cfg(test)]\nmod t {}\n",
    )];
    let config = parsed(
        "[paths]\nproduct = [\"engine/**\"]\nproduct_rust = [\"engine/**/*.rs\"]\n\
         tooling = [\"engine/lib.rs\"]\n",
    );
    let got = reading(Metric::ToolingRatio, &files, &History::default(), &config);
    assert_eq!(got, value(4, Some(2), 2.0));
}

#[test]
fn an_excluded_product_path_does_not_make_a_commit_product_work() {
    let history = History::from_commits(90, &[&["src/gen/x.rs"], &["src/a.rs"]]);
    let config = parsed("[paths]\nexclude = [\"src/gen/**\"]\n");
    let got = reading(Metric::ProcessCommits, &[], &history, &config);
    assert_eq!(got, value(1, Some(2), 50.0));
}

#[test]
fn a_hotspot_meets_both_thresholds_and_files_not_in_the_window_are_not_one() {
    use maint_scorecard::lizard::Function;
    let function = |path: &str, ccn: u64| Function {
        nloc: 1,
        ccn,
        path: path.to_owned(),
        name: "f".to_owned(),
        start: 1,
    };
    let functions = [
        function("src/a.rs", 3),
        function("src/a.rs", 2),
        function("src/b.rs", 4),
        function("src/quiet.rs", 9),
    ];
    let history =
        History::from_commits(90, &[&["src/a.rs", "src/b.rs"], &["src/a.rs", "src/b.rs"]]);
    let code = "fn f() {}\n";
    let tree = Tree::from_texts(
        "0",
        0,
        &[
            ("src/a.rs", code),
            ("src/b.rs", code),
            ("src/quiet.rs", code),
        ],
    );
    let config = parsed("[thresholds]\nhotspot_commits = 2\nhotspot_ccn = 5\n");
    let facts = Facts::gather(&tree, &config, &history);
    assert_eq!(
        hotspot_files(&tree, &config, &facts, &functions),
        ["src/a.rs"]
    );
    let config = parsed("[thresholds]\nhotspot_commits = 3\nhotspot_ccn = 5\n");
    assert_eq!(
        hotspot_files(&tree, &config, &facts, &functions),
        Vec::<String>::new()
    );
}

#[test]
fn orphans_over_a_tree_with_no_disk_behind_it_has_no_reading_when_a_tool_must_read_it() {
    let got = reading(
        Metric::Orphans,
        &[("justfile", "build:\n    true\n")],
        &History::default(),
        &Config::default(),
    );
    assert_eq!(
        got,
        Reading::Missing {
            reason: "no tree on disk for the tools to read".to_owned()
        }
    );
    let scripts = [
        ("scripts/a.py", "x = 1\n"),
        ("scripts/b.py", "import a\n"),
        ("docs/x.md", "run scripts/b.py\n"),
    ];
    let got = reading(
        Metric::Orphans,
        &scripts,
        &History::default(),
        &Config::default(),
    );
    assert_eq!(got, value(0, None, 0.0));
}
