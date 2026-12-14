//! `maint-scorecard report`: renders a directory of stored runs as a single HTML file.
//!
//! Styles and SVG charts are embedded in the file, and it references no external resource of
//! any kind (scripts, fonts, images or stylesheets). All text that comes from a run is escaped
//! before it is written. A change of configuration between runs splits them into separate
//! series, and the charts never draw a connecting line across that split.

/// Append formatted text to a `String`, which cannot fail.
macro_rules! put {
    ($out:expr, $($arg:tt)*) => {
        std::fmt::Write::write_fmt(&mut $out, format_args!($($arg)*)).unwrap_or(())
    };
}

mod charts;
mod files;
mod page;
pub mod palette;
pub mod runs;

use std::path::Path;

use crate::error::Refusal;
pub use runs::{Limits, READABLE_FORMATS, Run};

/// The report over every run under `dir`, as HTML text.
///
/// # Errors
///
/// Refuses what [`runs::load`] refuses.
pub fn report(dir: &Path, limits: Limits) -> Result<String, Refusal> {
    let runs = runs::load(dir, limits)?;
    Ok(page::render(&runs))
}

/// Escapes `&`, `<`, `>`, `"` and `'` as character references, which makes `text` safe both as
/// element content and inside a quoted attribute value.
#[must_use]
pub fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Formats `value` rounded to `digits` decimals, drops trailing zeros, groups the integer part
/// in threes with commas and uses U+2212 for a negative sign.
#[must_use]
pub fn number(value: f64, digits: usize) -> String {
    grouped(&format!("{:.*}", digits, value.abs()), value < 0.0)
}

/// Formats `value` exactly: the shortest decimal that reads back as the same number, grouped and
/// signed as [`number`] does. A magnitude of 10^15 or more, or below 10^-6, is written as a
/// mantissa and a power of ten, `9e306`, since its plain digits would run to hundreds.
#[must_use]
pub fn exact(value: f64) -> String {
    let size = value.abs();
    if size != 0.0 && !(1e-6..1e15).contains(&size) {
        let written = format!("{size:e}");
        let sign = if value < 0.0 { "\u{2212}" } else { "" };
        return format!("{sign}{}", written.replacen("e-", "e\u{2212}", 1));
    }
    grouped(&format!("{size}"), value < 0.0)
}

/// `fixed`, a nonnegative decimal, with its integer part grouped in threes, trailing zeros
/// dropped, and U+2212 in front when `negative` and the result is not zero.
fn grouped(fixed: &str, negative: bool) -> String {
    let (whole, fraction) = fixed.split_once('.').unwrap_or((fixed, ""));
    let mut grouped = String::new();
    for (index, ch) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let fraction = fraction.trim_end_matches('0');
    let sign = if negative && (grouped != "0" || !fraction.is_empty()) {
        "\u{2212}"
    } else {
        ""
    };
    if fraction.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{fraction}")
    }
}

/// A value written exactly, or `no reading` when there is none. Stored values come rounded
/// from `measure`; writing them exactly keeps a band's bounds apart however close they are.
#[must_use]
pub fn shown(value: Option<f64>) -> String {
    value.map_or_else(|| "no reading".to_owned(), exact)
}

/// `now - before` with an explicit sign, or a phrase naming the side that has no reading.
#[must_use]
pub fn change(now: Option<f64>, before: Option<f64>) -> String {
    match (now, before) {
        (None, _) => "no reading in this run".to_owned(),
        (_, None) => "no reading in the previous run".to_owned(),
        (Some(now), Some(before)) => {
            let delta = now - before;
            if delta.abs() < 1e-9 {
                "unchanged".to_owned()
            } else if delta > 0.0 {
                format!("+{}", number(delta, 3))
            } else {
                number(delta, 3)
            }
        }
    }
}

/// A count as a float, for drawing.
#[expect(
    clippy::cast_precision_loss,
    reason = "run, file and line counts stay far below 2^52"
)]
fn as_f64(n: impl Into<u64>) -> f64 {
    n.into() as f64
}

fn count(n: usize) -> f64 {
    as_f64(u64::try_from(n).unwrap_or(u64::MAX))
}

/// Approximate rendered width of `text` at 11px, summed from a per-character estimate that
/// errs on the wide side; callers use it to decide whether a label fits before drawing it.
#[must_use]
pub fn text_width(text: &str) -> f64 {
    11.0 * text
        .chars()
        .map(|ch| match ch {
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.32,
            'f' | 'r' | 't' | '(' | ')' | '[' | ']' | '-' | '/' | ' ' => 0.42,
            'm' | 'w' | 'M' | 'W' | '@' => 0.95,
            c if c.is_ascii_uppercase() => 0.78,
            c if c.is_ascii() => 0.64,
            _ => 1.0,
        })
        .sum::<f64>()
}

/// `text` unchanged if it fits in `room`, else the longest prefix plus an ellipsis that does,
/// else the empty string.
#[must_use]
pub fn fitted(text: &str, room: f64) -> String {
    if text_width(text) <= room {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    (1..chars.len())
        .rev()
        .map(|k| chars[..k].iter().collect::<String>() + "\u{2026}")
        .find(|candidate| text_width(candidate) <= room)
        .unwrap_or_default()
}
