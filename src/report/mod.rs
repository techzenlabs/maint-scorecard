//! `maint-scorecard report`: one self-contained HTML page over the stored runs.
//!
//! The page carries its CSS and its SVG charts inline and loads nothing: no script, no font, no
//! image, no stylesheet. Every string taken from a run is escaped. Runs that measured under
//! different configurations are separate series, and no chart joins two series with one line.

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

/// `text` with every character HTML gives a meaning to replaced by its reference, so it reads
/// as text in an element and in a quoted attribute.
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

/// `value` with thousands separators and at most `digits` decimal places, trailing zeros cut.
#[must_use]
pub fn number(value: f64, digits: usize) -> String {
    let fixed = format!("{:.*}", digits, value.abs());
    let (whole, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let mut grouped = String::new();
    for (index, ch) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let fraction = fraction.trim_end_matches('0');
    let sign = if value < 0.0 && (grouped != "0" || !fraction.is_empty()) {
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

/// A value, or the words for its absence.
#[must_use]
pub fn shown(value: Option<f64>) -> String {
    value.map_or_else(|| "not measured".to_owned(), |v| number(v, 3))
}

/// The change from `before` to `now`, signed, or why there is none to show.
#[must_use]
pub fn change(now: Option<f64>, before: Option<f64>) -> String {
    match (now, before) {
        (None, _) => "not measured now".to_owned(),
        (_, None) => "not measured last run".to_owned(),
        (Some(now), Some(before)) => {
            let delta = now - before;
            if delta.abs() < 1e-9 {
                "no change".to_owned()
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

/// An 11px label's width, estimated a little wide from each character's class, so a label
/// chosen to fit its room does not run past it in the common sans-serif fonts.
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

/// `text`, or its longest start that fits `room` with an ellipsis, or nothing.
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
