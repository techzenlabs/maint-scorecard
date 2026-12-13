//! The charts over time: the score by run, and each metric by run between its green and red.
//!
//! Across is the runs in order, one even step apart. A line joins consecutive runs of one series
//! only, so it breaks where a value is missing and where a new series starts, and a dashed rule
//! marks each series' start after the first.

use super::runs::Run;
use super::{count, esc, number, shown, text_width};

/// The x of each of `n` runs across `width` from `left`; one run sits in the middle.
fn x_positions(n: usize, left: f64, width: f64) -> Vec<f64> {
    if n <= 1 {
        return vec![left + width / 2.0];
    }
    (0..n)
        .map(|i| left + count(i) * width / count(n - 1))
        .collect()
}

/// Runs of consecutive points of one series that each have a value: the stretches a line joins.
fn stretches(runs: &[Run], value: impl Fn(&Run) -> Option<f64>) -> Vec<Vec<(usize, f64)>> {
    let mut out: Vec<Vec<(usize, f64)>> = Vec::new();
    let mut current: Vec<(usize, f64)> = Vec::new();
    for (index, run) in runs.iter().enumerate() {
        let new_series = index > 0 && runs[index - 1].series != run.series;
        if new_series || value(run).is_none() {
            out.push(std::mem::take(&mut current));
        }
        if let Some(v) = value(run) {
            current.push((index, v));
        }
    }
    out.push(current);
    out.retain(|stretch| !stretch.is_empty());
    out
}

fn polylines(stretches: &[Vec<(usize, f64)>], x: &[f64], y: impl Fn(f64) -> f64) -> String {
    let mut out = String::new();
    for stretch in stretches.iter().filter(|stretch| stretch.len() > 1) {
        out.push_str("<polyline class=\"line\" points=\"");
        for (n, &(i, v)) in stretch.iter().enumerate() {
            let gap = if n == 0 { "" } else { " " };
            put!(out, "{gap}{:.1},{:.1}", x[i], y(v));
        }
        out.push_str("\"/>");
    }
    out
}

/// A dashed rule halfway between the last run of one series and the first of the next, and,
/// when `labelled`, the new series' number beside it.
fn series_starts(runs: &[Run], x: &[f64], top: f64, bottom: f64, labelled: bool) -> String {
    let mut out = String::new();
    for index in 1..runs.len() {
        if runs[index].series == runs[index - 1].series {
            continue;
        }
        let at = f64::midpoint(x[index - 1], x[index]);
        put!(
            out,
            "<line class=\"series-start\" x1=\"{at:.1}\" x2=\"{at:.1}\" y1=\"{top:.1}\" \
             y2=\"{bottom:.1}\"/>"
        );
        if labelled {
            put!(
                out,
                "<text x=\"{:.1}\" y=\"{:.1}\">series {}</text>",
                at + 3.0,
                top - 4.0,
                runs[index].series + 1
            );
        }
    }
    out
}

/// The date under every `step`th run counted back from the last, `step` the fewest runs apart
/// that keep the widest date clear of the next.
fn date_ticks(runs: &[Run], x: &[f64], width: f64, baseline: f64) -> String {
    let room = runs
        .iter()
        .map(|run| text_width(run.date()))
        .fold(0.0, f64::max)
        + 8.0;
    let mut step = 1;
    while runs.len() > 1 && count(step) * width / count(runs.len() - 1) < room {
        step += 1;
    }
    let last = runs.len().saturating_sub(1);
    let mut out = String::new();
    for (i, run) in runs.iter().enumerate() {
        if (last - i).is_multiple_of(step) {
            put!(
                out,
                "<text x=\"{:.1}\" y=\"{baseline:.1}\" text-anchor=\"middle\">{}</text>",
                x[i],
                esc(run.date())
            );
        }
    }
    out
}

/// The score at each run, 0 to 100, a run that withheld its score left out.
pub fn score_chart(runs: &[Run]) -> String {
    let (w, h, left, right, top, bottom) = (720.0, 250.0, 48.0, 48.0, 28.0, 28.0);
    let x = x_positions(runs.len(), left, w - left - right);
    let y = |v: f64| top + (100.0 - v.clamp(0.0, 100.0)) * (h - top - bottom) / 100.0;
    let scored = runs.iter().filter(|run| run.score.is_some()).count();
    let latest = runs.last().and_then(|run| run.score);
    let label = format!(
        "Score by run, 0 to 100: {} runs in {} series, {scored} with a score; the latest {}. \
         The table after the chart lists every run.",
        runs.len(),
        runs.last().map_or(0, |run| run.series + 1),
        latest.map_or_else(|| "withheld".to_owned(), |v| number(v, 1)),
    );
    let mut out = format!(
        "<svg viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"{}\">",
        esc(&label)
    );
    for tick in [0.0, 25.0, 50.0, 75.0, 100.0] {
        put!(
            out,
            "<line class=\"grid\" x1=\"{left}\" x2=\"{}\" y1=\"{yt:.1}\" y2=\"{yt:.1}\"/>\
             <text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{tick}</text>",
            w - right,
            left - 6.0,
            y(tick) + 4.0,
            yt = y(tick),
        );
    }
    out.push_str(&date_ticks(runs, &x, w - left - right, h - 8.0));
    out.push_str(&series_starts(runs, &x, top, h - bottom, true));
    out.push_str(&polylines(&stretches(runs, |run| run.score), &x, y));
    for (i, run) in runs.iter().enumerate() {
        if let Some(score) = run.score {
            put!(
                out,
                "<circle class=\"dot\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\"><title>score {} on {}, \
                 run {}</title></circle>",
                x[i],
                y(score),
                number(score, 1),
                esc(run.date()),
                esc(&run.name)
            );
        }
    }
    out + "</svg>"
}

const BAND_W: f64 = 240.0;
const BAND_H: f64 = 100.0;
const BAND_RED: f64 = 26.0;
const BAND_GREEN: f64 = 74.0;
const BAND_PAD: f64 = 8.0;
const BAND_GUTTER: f64 = 46.0;

/// One metric by run, each value placed between its own run's green bound (the lower line) and
/// red bound (the upper line), so a band moved by configuration still reads the same way. A
/// value past a bound is drawn just beyond its line, inside the picture.
pub fn band_chart(runs: &[Run], id: &str) -> String {
    let x = x_positions(
        runs.len(),
        BAND_GUTTER + BAND_PAD,
        BAND_W - BAND_GUTTER - 2.0 * BAND_PAD,
    );
    let place = |run: &Run| {
        let row = run.metric(id)?;
        let v = row.value?;
        let at = BAND_GREEN - (v - row.green) * (BAND_GREEN - BAND_RED) / (row.red - row.green);
        Some(at.clamp(BAND_PAD, BAND_H - BAND_PAD))
    };
    let measured = runs.iter().filter(|run| place(run).is_some()).count();
    let latest = runs
        .last()
        .and_then(|run| run.metric(id))
        .and_then(|r| r.value);
    let label = format!(
        "{id} by run, between its green bound (lower line) and red bound (upper line): measured \
         in {measured} of {} runs, the latest {}. The table of each metric by run lists every \
         value.",
        runs.len(),
        shown(latest)
    );
    let mut out = format!(
        "<svg viewBox=\"0 0 {BAND_W} {BAND_H}\" role=\"img\" aria-label=\"{}\">",
        esc(&label)
    );
    for (name, at) in [("red", BAND_RED), ("green", BAND_GREEN)] {
        put!(
            out,
            "<line class=\"grid\" x1=\"{BAND_GUTTER}\" x2=\"{}\" y1=\"{at}\" y2=\"{at}\"/>\
             <text x=\"{BAND_PAD}\" y=\"{}\">{name}</text>",
            BAND_W - BAND_PAD,
            at + 4.0
        );
    }
    out.push_str(&series_starts(runs, &x, BAND_PAD, BAND_H - BAND_PAD, false));
    out.push_str(&polylines(&stretches(runs, place), &x, |v| v));
    for (i, run) in runs.iter().enumerate() {
        if let (Some(at), Some(row)) = (place(run), run.metric(id)) {
            put!(
                out,
                "<circle class=\"dot\" cx=\"{:.1}\" cy=\"{at:.1}\" r=\"4\"><title>{} {} on {} \
                 (green {}, red {})</title></circle>",
                x[i],
                esc(id),
                shown(row.value),
                esc(run.date()),
                number(row.green, 3),
                number(row.red, 3)
            );
        }
    }
    out + "</svg>"
}
