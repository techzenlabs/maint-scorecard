//! Time charts: the overall score per run, and one small panel per metric scaled to its bounds.
//!
//! The horizontal axis is run order with equal spacing. A polyline only connects neighbouring
//! runs that belong to the same series and both have a value; each series boundary gets a
//! dashed vertical rule.

use super::runs::Run;
use super::{count, esc, exact, number, shown, text_width};

/// Horizontal positions for `n` runs spread over `width` starting at `left`; a lone run is centred.
fn x_positions(n: usize, left: f64, width: f64) -> Vec<f64> {
    if n <= 1 {
        return vec![left + width / 2.0];
    }
    (0..n)
        .map(|i| left + count(i) * width / count(n - 1))
        .collect()
}

/// Splits the runs into maximal unbroken pieces (same series, every value present), each one
/// polyline.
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
        out.push_str("<polyline class=\"trend\" points=\"");
        for (n, &(i, v)) in stretch.iter().enumerate() {
            let gap = if n == 0 { "" } else { " " };
            put!(out, "{gap}{:.1},{:.1}", x[i], y(v));
        }
        out.push_str("\"/>");
    }
    out
}

/// A dashed vertical rule midway between each pair of neighbouring runs that differ in series,
/// optionally labelled with the number of the series that begins there.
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

/// Date labels along the bottom. The newest run is always labelled; going back from it, every
/// `step`th run is labelled, with `step` the smallest stride that keeps labels from overlapping.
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

/// The commit dates the runs cover, earliest to latest, or the one date they share. Runs are
/// ordered by instant and each date is the commit's own local date, so the first and last runs
/// need not hold the earliest and latest dates.
fn span(runs: &[Run]) -> String {
    let first = runs.iter().map(Run::date).min().unwrap_or("");
    let last = runs.iter().map(Run::date).max().unwrap_or("");
    if first == last {
        format!("Commits dated {first}")
    } else {
        format!("Commits dated {first} to {last}")
    }
}

/// Where `v` falls between `green` (0) and `red` (1). Both differences are taken on halves when
/// either overflows, which keeps the fraction exact enough for any finite bounds; `red` never
/// equals `green`, which the reader refuses.
fn fraction(v: f64, green: f64, red: f64) -> f64 {
    let (above, width) = (v - green, red - green);
    if above.is_finite() && width.is_finite() {
        above / width
    } else {
        (v / 2.0 - green / 2.0) / (red / 2.0 - green / 2.0)
    }
}

/// Overall score per run on a fixed 0 to 100 scale; runs without a full score get no point.
pub fn score_chart(runs: &[Run]) -> String {
    let Frame {
        width,
        height,
        margin,
        pad,
    } = SCORE_FRAME;
    let x = x_positions(runs.len(), margin, width - 2.0 * margin);
    let y = |v: f64| pad + (100.0 - v.clamp(0.0, 100.0)) * (height - 2.0 * pad) / 100.0;
    let scored = runs.iter().filter(|run| run.score.is_some()).count();
    let latest = runs.last().and_then(|run| run.score);
    let label = format!(
        "{}: line chart of the overall score, 0 to 100, over {} runs in {} series; {scored} \
         runs have a score and the newest is {}. Every run is listed in the table below.",
        span(runs),
        runs.len(),
        runs.last().map_or(0, |run| run.series + 1),
        latest.map_or_else(|| "none".to_owned(), |v| number(v, 1)),
    );
    let mut out = format!(
        "<svg role=\"img\" aria-label=\"{}\" viewBox=\"0 0 {width} {height}\">",
        esc(&label)
    );
    for tick in [0.0, 25.0, 50.0, 75.0, 100.0] {
        put!(
            out,
            "<line class=\"guide\" x1=\"{margin}\" x2=\"{}\" y1=\"{at:.1}\" y2=\"{at:.1}\"/>\
             <text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{tick}</text>",
            width - margin,
            margin - 6.0,
            y(tick) + 4.0,
            at = y(tick),
        );
    }
    out.push_str(&date_ticks(runs, &x, width - 2.0 * margin, height - 8.0));
    out.push_str(&series_starts(runs, &x, pad, height - pad, true));
    out.push_str(&polylines(&stretches(runs, |run| run.score), &x, y));
    for (i, run) in runs.iter().enumerate() {
        if let Some(score) = run.score {
            put!(
                out,
                "<circle class=\"point\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\"><title>run {}, {}: \
                 score {}</title></circle>",
                x[i],
                y(score),
                esc(&run.name),
                esc(run.date()),
                number(score, 1)
            );
        }
    }
    out + "</svg>"
}

/// A chart's size in user units, its side margin and its vertical padding.
struct Frame {
    width: f64,
    height: f64,
    margin: f64,
    pad: f64,
}

const SCORE_FRAME: Frame = Frame {
    width: 720.0,
    height: 250.0,
    margin: 48.0,
    pad: 28.0,
};

const PANEL_W: f64 = 240.0;
const PANEL_H: f64 = 100.0;
/// Heights of the red (upper) and green (lower) rules in a metric panel.
const RED_Y: f64 = 26.0;
const GREEN_Y: f64 = 74.0;
const PANEL_PAD: f64 = 8.0;
/// Room on the left of a panel for the rule names.
const PANEL_LABELS: f64 = 46.0;

/// One metric's panel. Each value is mapped linearly so that the run's own green bound lands on
/// the lower rule and its red bound on the upper one; when configuration moves a band, the
/// panel's reading stays consistent. Out-of-band values are clamped into the padding so they
/// remain on screen.
pub fn band_chart(runs: &[Run], id: &str) -> String {
    let x = x_positions(
        runs.len(),
        PANEL_LABELS + PANEL_PAD,
        PANEL_W - PANEL_LABELS - 2.0 * PANEL_PAD,
    );
    let place = |run: &Run| {
        let row = run.metric(id)?;
        let v = row.value?;
        let at = GREEN_Y - fraction(v, row.green, row.red) * (GREEN_Y - RED_Y);
        Some(at.clamp(PANEL_PAD, PANEL_H - PANEL_PAD))
    };
    let measured = runs.iter().filter(|run| place(run).is_some()).count();
    let latest = runs
        .last()
        .and_then(|run| run.metric(id))
        .and_then(|r| r.value);
    let label = format!(
        "{}: line chart of {id} per run, scaled so the lower rule is its green bound and the \
         upper rule its red bound; {measured} of {} runs have a reading and the newest is {}. \
         Every value and its bounds are in the table after the chart.",
        span(runs),
        runs.len(),
        shown(latest)
    );
    let mut out = format!(
        "<svg role=\"img\" aria-label=\"{}\" viewBox=\"0 0 {PANEL_W} {PANEL_H}\">",
        esc(&label)
    );
    for (name, at) in [("red", RED_Y), ("green", GREEN_Y)] {
        put!(
            out,
            "<line class=\"guide\" x1=\"{PANEL_LABELS}\" x2=\"{}\" y1=\"{at}\" y2=\"{at}\"/>\
             <text x=\"{PANEL_PAD}\" y=\"{}\">{name}</text>",
            PANEL_W - PANEL_PAD,
            at + 4.0
        );
    }
    out.push_str(&series_starts(
        runs,
        &x,
        PANEL_PAD,
        PANEL_H - PANEL_PAD,
        false,
    ));
    out.push_str(&polylines(&stretches(runs, place), &x, |v| v));
    for (i, run) in runs.iter().enumerate() {
        if let (Some(at), Some(row)) = (place(run), run.metric(id)) {
            put!(
                out,
                "<circle class=\"point\" cx=\"{:.1}\" cy=\"{at:.1}\" r=\"4\"><title>{}, {}: {} \
                 (green {}, red {})</title></circle>",
                x[i],
                esc(id),
                esc(run.date()),
                shown(row.value),
                exact(row.green),
                exact(row.red)
            );
        }
    }
    out + "</svg>"
}
