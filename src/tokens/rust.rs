//! Rust's tokens as the leaves of a tree-sitter-rust parse.
//!
//! The scorecard this was ported from read Rust through tree-sitter 0.25 and tree-sitter-rust
//! 0.24.0, and its words are tree-sitter's: a leaf's node kind, a NUL and the leaf's text, with
//! every literal taken whole and comments dropped. The same grammar gives the same leaves, so
//! the same words. A file tree-sitter can parse only by guessing, one holding an `ERROR` or
//! `MISSING` node, is refused rather than read around.

use tree_sitter::{Node, Parser};

use super::{Unreadable, Word, generated_header};
use crate::error::Refusal;

const COMMENTS: [&str; 2] = ["line_comment", "block_comment"];

/// A tree-sitter parser set to the Rust grammar.
///
/// # Errors
///
/// Refuses a grammar the tree-sitter library cannot load, which a mismatched build would be:
/// a defect in this tool, not a property of the repository it reads.
pub fn parser() -> Result<Parser, Refusal> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .map_err(|error| Refusal::Grammar {
            language: "Rust",
            detail: error.to_string(),
        })?;
    Ok(parser)
}

/// `text`'s words in source order, each marked as test code when an item around it carries
/// `#[cfg(test)]` or a test attribute.
///
/// # Errors
///
/// Refuses text that does not parse cleanly and a generated-code header in the first ten lines.
pub fn words(parser: &mut Parser, text: &str) -> Result<Vec<Word>, Unreadable> {
    let Some(tree) = parser.parse(text, None) else {
        return Err(Unreadable {
            line: 1,
            what: "tree-sitter returned no tree".to_owned(),
        });
    };
    let root = tree.root_node();
    if root.has_error() {
        return Err(Unreadable {
            line: first_error(root),
            what: "does not parse as Rust".to_owned(),
        });
    }
    let mut out = Vec::new();
    let mut pending = vec![(root, false)];
    while let Some((node, inherited)) = pending.pop() {
        let line = row(node);
        let source = &text[node.byte_range()];
        if COMMENTS.contains(&node.kind()) {
            if generated_header(source, line) {
                return Err(Unreadable {
                    line,
                    what: "has a generated-code header".to_owned(),
                });
            }
            continue;
        }
        // Any item a test attribute marks is test code, whatever its kind: a `#[cfg(test)]`
        // struct as much as a `#[test]` fn. An attribute is not marked by the one before it, so
        // stacked attributes stay as the original read them.
        let fixture = inherited || node.kind() != "attribute_item" && marked_test(node, text);
        if node.child_count() == 0 || node.kind().ends_with("literal") {
            out.push(Word {
                word: format!("{}\0{source}", node.kind()),
                line,
                fixture,
            });
            continue;
        }
        let mut cursor = node.walk();
        let children: Vec<Node<'_>> = node.children(&mut cursor).collect();
        pending.extend(children.into_iter().rev().map(|child| (child, fixture)));
    }
    Ok(out)
}

fn row(node: Node<'_>) -> u32 {
    u32::try_from(node.start_position().row)
        .unwrap_or(u32::MAX - 1)
        .saturating_add(1)
}

/// The line of the first `ERROR` or `MISSING` node, in source order.
fn first_error(root: Node<'_>) -> u32 {
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        if node.is_error() || node.is_missing() {
            return row(node);
        }
        if node.has_error() {
            let mut cursor = node.walk();
            let children: Vec<Node<'_>> = node.children(&mut cursor).collect();
            pending.extend(children.into_iter().rev());
        }
    }
    row(root)
}

/// Whether the attributes just before `item`, comments between them skipped, include
/// `#[cfg(test)]`, `#[test]` or a path ending in `::test`, such as `#[tokio::test]`.
fn marked_test(item: Node<'_>, text: &str) -> bool {
    let mut before = item.prev_named_sibling();
    while let Some(node) = before {
        if node.kind() == "attribute_item" {
            let attribute: String = text[node.byte_range()]
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let path = attribute.split('(').next().unwrap_or_default();
            let last = path.trim_end_matches(']').rsplit("::").next();
            if attribute == "#[cfg(test)]" || matches!(last, Some("#[test" | "test")) {
                return true;
            }
        } else if !COMMENTS.contains(&node.kind()) {
            return false;
        }
        before = node.prev_named_sibling();
    }
    false
}
