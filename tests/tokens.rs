//! The token words, against what `CPython` 3.14's `tokenize` and tree-sitter-rust give.

use maint_scorecard::config::PathSet;
use maint_scorecard::tokens::{python, python_words, rust};

/// Each token as `TYPE text line`, comments included, as `tokenize` printed it, but for the
/// whitespace of `NEWLINE`, `INDENT` and `DEDENT`, which no word carries.
fn python(text: &str) -> Vec<String> {
    python::tokens(text)
        .unwrap_or_else(|e| unreachable!("{e:?}"))
        .iter()
        .map(|t| {
            let shown = match t.kind {
                python::Kind::Newline | python::Kind::Indent | python::Kind::Dedent => "",
                _ => t.text,
            };
            format!("{} {shown:?} {}", t.kind.name(), t.line)
        })
        .collect()
}

#[test]
fn f_string_pieces_split_where_tokenize_splits_them() {
    // Recorded from Python 3.14.10's tokenize.generate_tokens over the same text.
    let got = python("x = f\"a{{b}}c{y!r:>{w}} \\N{DASH}d{z=}\"\n");
    let want = [
        "NAME \"x\" 1",
        "OP \"=\" 1",
        "FSTRING_START \"f\\\"\" 1",
        "FSTRING_MIDDLE \"a{\" 1",
        "FSTRING_MIDDLE \"b}\" 1",
        "FSTRING_MIDDLE \"c\" 1",
        "OP \"{\" 1",
        "NAME \"y\" 1",
        "OP \"!\" 1",
        "NAME \"r\" 1",
        "OP \":\" 1",
        "FSTRING_MIDDLE \">\" 1",
        "OP \"{\" 1",
        "NAME \"w\" 1",
        "OP \"}\" 1",
        "FSTRING_MIDDLE \"\" 1",
        "OP \"}\" 1",
        "FSTRING_MIDDLE \" \\\\N{DASH}\" 1",
        "FSTRING_MIDDLE \"d\" 1",
        "OP \"{\" 1",
        "NAME \"z\" 1",
        "OP \"=\" 1",
        "OP \"}\" 1",
        "FSTRING_END \"\\\"\" 1",
        "NEWLINE \"\" 1",
    ];
    assert_eq!(got, want);
}

#[test]
fn template_strings_raw_strings_and_continuations() {
    let got = python("if a:\n    b = rf\"\\{x}\" \\\n  + t\"q{1}\"\n");
    let want = [
        "NAME \"if\" 1",
        "NAME \"a\" 1",
        "OP \":\" 1",
        "NEWLINE \"\" 1",
        "INDENT \"\" 2",
        "NAME \"b\" 2",
        "OP \"=\" 2",
        "FSTRING_START \"rf\\\"\" 2",
        "FSTRING_MIDDLE \"\\\\\" 2",
        "OP \"{\" 2",
        "NAME \"x\" 2",
        "OP \"}\" 2",
        "FSTRING_END \"\\\"\" 2",
        "OP \"+\" 3",
        "TSTRING_START \"t\\\"\" 3",
        "TSTRING_MIDDLE \"q\" 3",
        "OP \"{\" 3",
        "NUMBER \"1\" 3",
        "OP \"}\" 3",
        "TSTRING_END \"\\\"\" 3",
        "NEWLINE \"\" 3",
        "DEDENT \"\" 4",
    ];
    assert_eq!(got, want);
}

#[test]
fn the_closing_dedents_land_on_the_line_after_the_last() {
    // tokenize reads a last line with no line break as if it had one, so either way the
    // DEDENTs at the end of the text are on the line after the last.
    for text in [
        "def f():\n    return 1",
        "def f():\n    return 1\n",
        "def f():\n    return 1\n# c",
    ] {
        let lines: Vec<String> = python(text)
            .into_iter()
            .filter(|t| t.starts_with("DEDENT") || t.starts_with("NEWLINE"))
            .collect();
        let after = if text.ends_with('c') { 4 } else { 3 };
        assert_eq!(
            lines,
            [
                "NEWLINE \"\" 1".to_owned(),
                "NEWLINE \"\" 2".to_owned(),
                format!("DEDENT \"\" {after}")
            ],
            "{text:?}"
        );
    }
}

#[test]
fn newline_indent_and_dedent_carry_no_text_in_a_word() {
    let words: Vec<String> = python::tokens("if a:\n    b\n")
        .unwrap_or_else(|e| unreachable!("{e:?}"))
        .iter()
        .map(python::Token::word)
        .collect();
    assert_eq!(
        words,
        [
            "NAME\0if",
            "NAME\0a",
            "OP\0:",
            "NEWLINE\0",
            "INDENT\0",
            "NAME\0b",
            "NEWLINE\0",
            "DEDENT\0"
        ]
    );
}

#[test]
fn python_test_code_is_a_definition_whose_name_marks_it() {
    let names = PathSet::try_from(vec!["test_*".to_owned(), "Test*".to_owned()])
        .unwrap_or_else(|e| unreachable!("{e}"));
    let text = "\
def helper():
    return 1
class TestThing:
    def check(self):
        return (1,
                2)
async def test_async(): pass
x = 1
async \\
def test_split():
    pass
def test_typed(x: dict[str, int] = {}) -> None:
    return
y = 2
";
    let marked: Vec<(u32, bool)> = python_words(text, &names)
        .unwrap_or_else(|e| unreachable!("{e:?}"))
        .iter()
        .map(|w| (w.line, w.fixture))
        .collect();
    for (line, fixture) in marked {
        assert_eq!(fixture, matches!(line, 3..=7 | 9..=13), "line {line}");
    }
}

#[test]
fn rust_test_code_is_what_a_test_attribute_marks() {
    let text = "\
fn product() {}
#[cfg(test)]
mod tests {
    fn inside() {}
}
// a comment between
#[tokio::test(flavor = \"current_thread\")]
async fn spawned() {}
#[test]
/// documented
fn plain() {}
#[derive(Debug)]
struct NotATest;
#[cfg(test)]
struct Fixture { a: u64, b: u64 }
#[cfg(test)]
const LIMIT: u8 = 1;
";
    let mut parser = rust::parser().unwrap_or_else(|e| unreachable!("{e}"));
    let words = rust::words(&mut parser, text).unwrap_or_else(|e| unreachable!("{e:?}"));
    for word in &words {
        let in_test = matches!(word.line, 3..=5 | 8 | 11 | 15 | 17);
        assert_eq!(
            word.fixture, in_test,
            "{:?} on line {}",
            word.word, word.line
        );
    }
    let literal = words.iter().find(|w| w.word.starts_with("string_literal"));
    assert_eq!(
        literal.map(|w| w.word.as_str()),
        Some("string_literal\0\"current_thread\"")
    );
}

/// The `NUMBER`, `NAME` and `OP` tokens of `x=<case>`, as `tokenize` gave them.
fn after_assignment(case: &str) -> Vec<String> {
    let text = format!("x={case}\n");
    let mut shown = python(&text);
    shown.drain(..2);
    shown.retain(|t| !t.starts_with("NEWLINE") && !t.starts_with("ENDMARKER"));
    shown
}

#[test]
fn a_number_ends_where_cpython_ends_it() {
    // Each expectation is what CPython 3.14.10's tokenize printed for `x=<case>\n`.
    for (case, expected) in [
        ("1abc", vec!["NUMBER \"1\" 1", "NAME \"abc\" 1"]),
        ("1_0", vec!["NUMBER \"1_0\" 1"]),
        ("0x_1f", vec!["NUMBER \"0x_1f\" 1"]),
        ("1e", vec!["NUMBER \"1\" 1", "NAME \"e\" 1"]),
        ("1e+5x", vec!["NUMBER \"1e+5\" 1", "NAME \"x\" 1"]),
        ("1.e5", vec!["NUMBER \"1.e5\" 1"]),
        ("1.2.3", vec!["NUMBER \"1.2\" 1", "NUMBER \".3\" 1"]),
        ("1._5", vec!["NUMBER \"1.\" 1", "NAME \"_5\" 1"]),
        ("1jx", vec!["NUMBER \"1j\" 1", "NAME \"x\" 1"]),
        (
            "1.__class__",
            vec!["NUMBER \"1.\" 1", "NAME \"__class__\" 1"],
        ),
        ("1_000.5_5e1_0j", vec!["NUMBER \"1_000.5_5e1_0j\" 1"]),
        ("0b_1", vec!["NUMBER \"0b_1\" 1"]),
        ("0xfor", vec!["NUMBER \"0xf\" 1", "NAME \"or\" 1"]),
        ("1else", vec!["NUMBER \"1\" 1", "NAME \"else\" 1"]),
        ("1.5abc", vec!["NUMBER \"1.5\" 1", "NAME \"abc\" 1"]),
        ("0x1g", vec!["NUMBER \"0x1\" 1", "NAME \"g\" 1"]),
        ("1e5e", vec!["NUMBER \"1e5\" 1", "NAME \"e\" 1"]),
        ("1.j", vec!["NUMBER \"1.j\" 1"]),
        ("0b1z", vec!["NUMBER \"0b1\" 1", "NAME \"z\" 1"]),
        ("1é", vec!["NUMBER \"1\" 1", "NAME \"é\" 1"]),
        ("00", vec!["NUMBER \"00\" 1"]),
    ] {
        assert_eq!(after_assignment(case), expected, "x={case}");
    }
}

#[test]
fn a_number_cpython_refuses_is_refused() {
    // Each of these made CPython 3.14.10's tokenize raise TokenError.
    for case in [
        "1_", "1__0", "0xg", "0x", "1e+", "0b102", "0o78", "1.5_", "1e5_", "1_a", "1_é",
    ] {
        let text = format!("x={case}\n");
        assert!(
            python::tokens(&text).is_err(),
            "x={case} tokenized as {:?}",
            python::tokens(&text).map(|t| t.len())
        );
    }
}

#[test]
fn a_carriage_return_that_ends_the_file_ends_its_line() {
    // CPython 3.14.10 read `x=1\r` as NAME, OP, NUMBER and NEWLINE on line 1, as it reads `x=1\n`.
    let ending_in_return = python("x=1\r");
    assert_eq!(ending_in_return, python("x=1\n"));
    assert_eq!(
        ending_in_return.last().map(String::as_str),
        Some("NEWLINE \"\" 1")
    );
}

#[test]
fn a_final_carriage_return_puts_the_closing_dedent_where_cpython_does() {
    // CPython 3.14.10 gave `if x:\n    y=1\r` its NEWLINE on line 2 and its DEDENT on line 3,
    // as for `if x:\n    y=1\n`.
    let tokens = python("if x:\n    y=1\r");
    assert_eq!(tokens, python("if x:\n    y=1\n"));
    assert!(tokens.contains(&"DEDENT \"\" 3".to_owned()), "{tokens:?}");
}
