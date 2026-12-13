//! The token-clone inventory and its reading, over trees built in memory.

use maint_scorecard::clones::{self, Bounds, Source, inventory};
use maint_scorecard::config::{Config, TokenClones};
use maint_scorecard::readings::Reading;
use maint_scorecard::tokens::rust;
use maint_scorecard::tree::Tree;

/// `count` lines, the `n`th as `line(n)` gives it.
fn repeat(count: usize, line: impl Fn(usize) -> String) -> String {
    (0..count).fold(String::new(), |mut text, n| {
        text.push_str(&line(n));
        text
    })
}

/// A Rust function of `lets` statements, one per line: `5 * lets + 6` tokens.
fn rust_fn(name: &str, lets: usize) -> String {
    let body = repeat(lets, |n| {
        format!(
            "    let a{n} = {n};
"
        )
    });
    format!("fn {name}() {{\n{body}}}\n")
}

/// A Python function of `lines` assignments, one per line.
fn python_fn(name: &str, lines: usize) -> String {
    let body = repeat(lines, |n| format!("    a{n} = {n}\n"));
    format!("def {name}():\n{body}")
}

/// Exactly 120 Rust tokens over 25 lines: one window, so one anchor.
fn exact_window() -> String {
    let body = repeat(22, |n| format!("    let a{n} = {n};\n"));
    format!("fn f() {{\n{body}    a();\n}}\n")
}

fn read(files: &[(&str, &str)], config: &Config) -> (Reading, Option<u64>) {
    clones::reading(&Tree::from_texts("0", 0, files), config)
        .unwrap_or_else(|e| unreachable!("{e}"))
}

fn value(part: u32, whole: u32) -> Reading {
    Reading::Value {
        value: if whole == 0 {
            0.0
        } else {
            100.0 * f64::from(part) / f64::from(whole)
        },
        numerator: u64::from(part),
        denominator: Some(u64::from(whole)),
    }
}

fn missing(got: &(Reading, Option<u64>)) -> String {
    match got {
        (Reading::Missing { reason }, None) => reason.clone(),
        other => format!("not missing: {other:?}"),
    }
}

#[test]
fn a_copy_counts_every_line_of_every_member() {
    let copy = exact_window();
    let files = [
        ("src/a.rs", copy.as_str()),
        ("src/b.rs", copy.as_str()),
        ("src/c.rs", "fn other() {}\n"),
        ("notes.txt", "not code\n"),
    ];
    let got = read(&files, &Config::default());
    assert_eq!(got, (value(50, 51), Some(1)));
}

#[test]
fn one_token_changed_is_no_copy() {
    let copy = exact_window();
    let changed = copy.replace("let a7 = 7;", "let a7 = 8;");
    let files = [("src/a.rs", copy.as_str()), ("src/b.rs", changed.as_str())];
    assert_eq!(read(&files, &Config::default()), (value(0, 50), Some(0)));
}

#[test]
fn a_python_copy_counts_its_lines_too() {
    // Thirty top-level statements of four tokens each: exactly one window.
    let python = repeat(30, |n| format!("a{n} = {n}\n"));
    let files = [
        ("src/a.py", python.as_str()),
        ("src/b.py", python.as_str()),
        ("src/c.rs", "fn f() {}\n"),
    ];
    assert_eq!(read(&files, &Config::default()), (value(60, 61), Some(1)));
}

#[test]
fn a_window_never_spans_production_and_rust_test_code() {
    // 70 production tokens, then 66 under #[test]: 136 in a row, but no run of 120 on one side.
    let text = format!("{}#[test]\n{}", rust_fn("f", 12), rust_fn("g", 12));
    let files = [("src/a.rs", text.as_str()), ("src/b.rs", text.as_str())];
    let (reading, groups) = read(&files, &Config::default());
    assert_eq!(groups, Some(0), "{reading:?}");
}

#[test]
fn a_window_never_spans_production_and_python_test_code() {
    let text = format!("{}{}", python_fn("f", 15), python_fn("test_g", 15));
    let files = [("src/a.py", text.as_str()), ("src/b.py", text.as_str())];
    let (reading, groups) = read(&files, &Config::default());
    assert_eq!(groups, Some(0), "{reading:?}");
}

#[test]
fn a_fixture_path_is_test_code_throughout() {
    // The same text in two test files is one stream each, so it is a copy there.
    let text = format!("{}{}", python_fn("f", 15), python_fn("test_g", 15));
    let files = [
        ("tests/test_a.py", text.as_str()),
        ("tests/test_b.py", text.as_str()),
    ];
    let (_, groups) = read(&files, &Config::default());
    assert!(groups.is_some_and(|g| g > 0), "{groups:?}");
}

#[test]
fn an_excluded_file_the_tree_holds_counts_as_copied() {
    let config = Config::parse(
        "[token_clones.exclusions]\n\"src/gen.rs\" = \"generated\"\n\
         \"src/gone.rs\" = \"generated\"\n\"vendor/v.py\" = \"generated\"\n",
        "test",
    )
    .unwrap_or_else(|e| unreachable!("{e}"));
    let files = [
        ("src/a.rs", "fn a() {}\n"),
        ("src/gen.rs", "not rust at all {{{\n\n\n"),
        ("vendor/v.py", "x = 1\ny = 2\n"),
    ];
    // gen.rs is read for its lines, never parsed; the absent exclusion adds nothing; and the
    // vendored one counts its lines as copied though paths.exclude keeps them out of the whole,
    // as the scorecard this was ported from did.
    assert_eq!(read(&files, &config), (value(5, 4), Some(0)));
}

#[test]
fn a_vendored_or_generated_directory_needs_an_exclusion() {
    let config =
        Config::parse("[paths]\nexclude = []\n", "test").unwrap_or_else(|e| unreachable!("{e}"));
    for path in ["src/generated/x.rs", "vendored/y.py", "vendor/z.rs"] {
        let got = read(&[(path, "fn a() {}\n")], &config);
        assert!(
            missing(&got).contains(&format!("{path} looks vendored or generated")),
            "{got:?}"
        );
    }
}

#[test]
fn a_generated_header_needs_an_exclusion() {
    for (path, text, line) in [
        ("src/a.rs", "// @generated\nfn a() {}\n", 1),
        ("src/a.rs", "//! Generated by a tool.\nfn a() {}\n", 1),
        ("src/a.rs", "/* This file: Do Not Edit. */\nfn a() {}\n", 1),
        (
            "src/a.py",
            "#!/usr/bin/env python3\n# Code generated by x.\nx = 1\n",
            2,
        ),
    ] {
        let got = read(&[(path, text)], &Config::default());
        assert!(
            missing(&got).contains(&format!("{path}:{line} has a generated-code header")),
            "{text:?}: {got:?}"
        );
    }
    let late = format!("{}// generated by hand\n", "\n".repeat(10));
    let got = read(&[("src/a.rs", late.as_str())], &Config::default());
    assert_eq!(got.1, Some(0), "a header after line ten is a comment");
}

#[test]
fn rust_that_does_not_parse_leaves_no_reading() {
    let got = read(&[("src/a.rs", "fn a() {}\nfn b( {\n")], &Config::default());
    assert!(
        missing(&got).contains("src/a.rs:2 does not parse as Rust"),
        "{got:?}"
    );
}

#[test]
fn python_that_does_not_tokenize_leaves_no_reading() {
    for (text, line) in [
        ("x = 1\ns = 'open\n", 2),
        ("if x:\n        a\n    b\n", 3),
        ("x = (1,\n", 2),
        ("x = f'{y'\n", 1),
        ("x = f'abc\ny = 1\n", 1),
        ("x = f\"{a}}\"\n", 1),
        ("x = f\"{a", 1),
        ("x = 1)\n", 1),
        ("x = f\"{a)}\"\n", 1),
        ("x = 1 \\ 2\n", 1),
        ("x = 1 $ 2\n", 1),
    ] {
        let got = read(&[("src/a.py", text)], &Config::default());
        assert!(
            missing(&got).starts_with(&format!("src/a.py:{line} ")),
            "{text:?}: {got:?}"
        );
    }
}

fn bounded(bounds: Bounds) -> Result<u64, String> {
    let copy = exact_window();
    let sources = [
        Source {
            path: "src/a.rs",
            text: &copy,
        },
        Source {
            path: "src/b.rs",
            text: &copy,
        },
    ];
    let mut parser = rust::parser().unwrap_or_else(|e| unreachable!("{e}"));
    inventory(&mut parser, &sources, &TokenClones::default(), bounds).map(|found| found.groups)
}

#[test]
fn the_inventory_reads_within_its_bounds() {
    let at = Bounds {
        files: 2,
        bytes: 2 * exact_window().len() as u64,
        file_bytes: exact_window().len() as u64,
        tokens: 240,
        groups: 1,
        members: 2,
    };
    assert_eq!(bounded(at), Ok(1));
}

#[test]
fn past_any_bound_the_inventory_is_incomplete() {
    let at = Bounds {
        files: 2,
        bytes: 2 * exact_window().len() as u64,
        file_bytes: exact_window().len() as u64,
        tokens: 240,
        groups: 1,
        members: 2,
    };
    let cases = [
        ("files", Bounds { files: 1, ..at }),
        (
            "bytes",
            Bounds {
                bytes: at.bytes - 1,
                ..at
            },
        ),
        (
            "file bytes",
            Bounds {
                file_bytes: at.file_bytes - 1,
                ..at
            },
        ),
        ("tokens", Bounds { tokens: 239, ..at }),
        ("groups", Bounds { groups: 0, ..at }),
        ("members", Bounds { members: 1, ..at }),
    ];
    for (name, bounds) in cases {
        let got = bounded(bounds);
        assert!(
            got.as_ref()
                .is_err_and(|e| e.contains("the inventory is incomplete")),
            "{name}: {got:?}"
        );
    }
}

#[test]
fn a_word_code_is_blake2b_at_eight_bytes_big_endian() {
    // From Python: int.from_bytes(hashlib.blake2b(w.encode(), digest_size=8).digest(), "big").
    assert_eq!(clones::code("NAME\0x"), 5_105_294_944_394_043_881);
    assert_eq!(clones::code("identifier\0main"), 3_421_361_096_646_872_795);
    assert_eq!(clones::code(""), 16_476_032_584_258_269_876);
}

#[test]
fn files_outside_the_scope_are_neither_read_nor_counted() {
    let copy = exact_window();
    let config = Config::parse("[token_clones]\nscope = [\"src/**\"]\n", "t")
        .unwrap_or_else(|e| unreachable!("{e}"));
    let files = [
        ("src/a.rs", copy.as_str()),
        ("tools/b.rs", copy.as_str()),
        ("src/c.rs", "fn c() {}\n"),
    ];
    assert_eq!(read(&files, &config), (value(0, 26), Some(0)));
}
