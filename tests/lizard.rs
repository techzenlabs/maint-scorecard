//! Reading lizard's CSV: what it prints for real, and what is refused rather than misread.

use std::collections::BTreeSet;

use maint_scorecard::lizard::{Function, parse};

fn listed<'a>(paths: &[&'a str]) -> BTreeSet<&'a str> {
    paths.iter().copied().collect()
}

fn read(out: &str, paths: &[&str]) -> Result<Vec<Function>, String> {
    parse(out, &listed(paths)).map_err(|e| e.to_string())
}

#[test]
fn quoted_fields_hold_commas_line_breaks_and_quotes() {
    let out = concat!(
        "3,3,30,1,3,\"a@1-3@src/a b/c,d.rs\",\"src/a b/c,d.rs\",\"a\",\"a x : i32\",1,3\n",
        "3,1,9,0,3,\"f@1-3@./t.py\",\"./t.py\",\"f\",\"f( x = '''a\n",
        "b''' )\",1,3\n",
        "-1,2,9,0,3,\"g@4-6@t.py\",\"t.py\",\"say \"\"hi\"\"\",\"g\",4,6\r\n",
    );
    let got = read(out, &["src/a b/c,d.rs", "t.py"]);
    let fields = got.map(|functions| {
        functions
            .into_iter()
            .map(|f| (f.nloc, f.ccn, f.path, f.name, f.start))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        fields,
        Ok(vec![
            (3, 3, "src/a b/c,d.rs".to_owned(), "a".to_owned(), 1),
            (3, 1, "t.py".to_owned(), "f".to_owned(), 1),
            (-1, 2, "t.py".to_owned(), "say \"hi\"".to_owned(), 4),
        ])
    );
}

#[test]
fn no_output_is_no_functions() {
    assert_eq!(read("", &["a.rs"]), Ok(Vec::new()));
}

#[test]
fn a_short_row_is_refused() {
    let got = read("1,1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\"\n", &["a.rs"]);
    assert!(
        got.as_ref()
            .is_err_and(|e| e.contains("a row with 9 fields, not 11")),
        "{got:?}"
    );
    let ten = read(
        "1,1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1\n",
        &["a.rs"],
    );
    assert!(
        ten.as_ref()
            .is_err_and(|e| e.contains("a row with 10 fields, not 11")),
        "{ten:?}"
    );
    let blank = read(
        "1,1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,1\n\n",
        &["a.rs"],
    );
    assert!(blank.is_err(), "{blank:?}");
}

#[test]
fn a_row_with_fields_after_the_end_line_is_refused() {
    let got = read(
        "1,1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,1,EXTRA\n",
        &["a.rs"],
    );
    assert!(
        got.as_ref()
            .is_err_and(|e| e.contains("a row with 12 fields, not 11")),
        "{got:?}"
    );
}

#[test]
fn output_that_ends_inside_a_quoted_field_is_refused() {
    let got = read(
        "1,1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,\"1",
        &["a.rs"],
    );
    assert!(
        got.as_ref()
            .is_err_and(|e| e.contains("output that ends inside a quoted field")),
        "{got:?}"
    );
}

#[test]
fn a_count_that_is_not_a_number_is_refused() {
    for row in [
        "x,1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,1\n",
        "1,-1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,1\n",
        "1,1,x,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,1\n",
        "1,1,5,x,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,1\n",
        "1,1,5,0,x,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,1\n",
        "1,1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",one,1\n",
        "1,1,5,0,1,\"a@1-1@a.rs\",\"a.rs\",\"a\",\"a\",1,x\n",
    ] {
        let got = read(row, &["a.rs"]);
        assert!(
            got.as_ref()
                .is_err_and(|e| e.contains("a count that is not a number")),
            "{row}: {got:?}"
        );
    }
}

#[test]
fn a_path_lizard_was_not_given_is_refused() {
    let got = read(
        "1,1,5,0,1,\"a@1-1@b.rs\",\"b.rs\",\"a\",\"a\",1,1\n",
        &["a.rs"],
    );
    assert_eq!(
        got,
        Err("lizard printed a path it was not given: b.rs".to_owned())
    );
}
