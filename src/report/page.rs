//! Assembles the page: a header, the score summary, then one section per chart, each chart
//! followed by a table holding the same numbers.

use crate::metric::Metric;

use super::files::{self, Cell};
use super::runs::{FileRow, MetricRow, Run};
use super::{as_f64, change, charts, esc, exact, number, palette, shown};

/// The page's stylesheet, apart from the colour properties and the shade classes.
const CSS: &str = "\
html{background:var(--surface);color:var(--ink)}\
body{margin:0;font-family:ui-sans-serif,system-ui,sans-serif;font-size:1rem;line-height:1.45}\
.page{max-width:68rem;margin-inline:auto;padding:1.25rem 1rem 3rem}\
h1{font-size:1.6rem;line-height:1.2;margin-block:0 .25rem}\
section{margin-top:2.5rem}\
h2{font-size:1.2rem;margin-block:0 .5rem;padding-bottom:.25rem;border-bottom:2px solid var(--rule)}\
.lede,.explain,caption,figcaption small{color:var(--ink2)}\
.explain{max-width:60rem}\
code,pre{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:.85rem}\
pre{white-space:pre-wrap;overflow-wrap:anywhere;padding:.5rem .75rem;background:var(--raised)}\
.scroll{overflow-x:auto}\
table{border-collapse:collapse;min-width:100%;margin-block:.75rem;font-variant-numeric:tabular-nums}\
caption{caption-side:top;text-align:start;font-weight:600;padding-bottom:.25rem}\
th,td{padding:.2rem .6rem;text-align:start;vertical-align:baseline;border-top:1px solid var(--rule)}\
thead th{border-top:0;border-bottom:2px solid var(--rule)}\
.num{text-align:end}\
.stat{display:inline-block;min-width:16rem;padding:.75rem 1.25rem;border-radius:.5rem;\
background:var(--raised)}\
.stat strong{display:block;font-size:2.25rem;line-height:1.1}\
.key{display:flex;flex-wrap:wrap;column-gap:1.25rem;row-gap:.25rem;color:var(--ink2);\
margin-block:.5rem}\
.chip{display:inline-block;width:.8rem;height:.8rem;margin-inline-end:.35rem;\
vertical-align:middle;border:1px solid var(--ink2)}\
svg{display:block;width:100%;height:auto}\
svg text{fill:var(--ink2);font-size:11px}\
.guide{stroke:var(--grid)}\
.trend{fill:none;stroke:var(--s1);stroke-width:2.25;stroke-linejoin:round}\
.point{fill:var(--s1);stroke:var(--surface);stroke-width:1.5}\
.series-start,.limit{stroke:var(--ink);stroke-dasharray:5 3}\
.cell rect{stroke:var(--ink2);stroke-width:.75}\
.panels{display:grid;gap:1.25rem;grid-template-columns:repeat(auto-fill,minmax(15rem,1fr))}\
.panels figure{margin:0}\
.panels figcaption{font-size:.85rem}\
details{margin-block:.5rem}";

/// The page over `runs`, oldest first; `runs` is never empty.
pub fn render(runs: &[Run]) -> String {
    let Some(latest) = runs.last() else {
        return String::new();
    };
    let ids = metric_ids(runs);
    let mut out = head(runs, latest);
    out.push_str(&summary(runs, latest));
    out.push_str(&score_section(runs));
    out.push_str(&bands_section(runs, &ids));
    out.push_str(&latest_metrics(runs, latest, &ids));
    out.push_str(&files_section(latest));
    out.push_str(&series_section(runs));
    out + "</main></body></html>\n"
}

/// One fill class and one label class per commit shade.
fn shade_css() -> String {
    let mut out = String::new();
    for i in 0..files::SHADE_LABELS.len() {
        put!(
            out,
            ".heat{i}{{fill:var(--heat{i});background:var(--heat{i})}}\
             svg text.on{i}{{fill:var(--on{i})}}"
        );
    }
    out
}

fn head(runs: &[Run], latest: &Run) -> String {
    let first = runs.iter().map(Run::date).min().unwrap_or("");
    let last = runs.iter().map(Run::date).max().unwrap_or("");
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width,initial-scale=1\"><title>Maintainability scorecard \
         ({date})</title><style>{}{CSS}{}</style></head><body><main class=\"page\"><h1>\
         Maintainability scorecard ({date})</h1><p class=\"lede\">Built from {} {} covering \
         commits dated {} through {}, grouped into {} {}. Newest: run <code>{}</code>, \
         commit <code>{}</code>, committed {}. This page is informational only; nothing gates \
         on it, and the direction the score moves says more than its level.</p>",
        palette::css(),
        shade_css(),
        runs.len(),
        plural(runs.len(), "run", "runs"),
        esc(first),
        esc(last),
        latest.series + 1,
        plural(latest.series + 1, "series", "series"),
        esc(&latest.name),
        esc(&latest.rev),
        esc(&latest.committed),
        date = esc(latest.date()),
    )
}

/// `one` when `n` is 1, else `many`.
fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

/// The run before `latest` when it is in the same series.
fn previous(runs: &[Run]) -> Option<&Run> {
    let [.., before, latest] = runs else {
        return None;
    };
    (before.series == latest.series).then_some(before)
}

fn summary(runs: &[Run], latest: &Run) -> String {
    let value = latest
        .score
        .map_or_else(|| "none".to_owned(), |v| number(v, 1));
    let why = if latest.score.is_some() {
        "out of 100".to_owned()
    } else {
        format!(
            "no full score because some enabled metrics have no reading ({}); over the metrics \
             that do, the score is {}",
            esc(&latest.missing.join(", ")),
            shown(latest.partial_score)
        )
    };
    let since = match previous(runs) {
        Some(before) if latest.score.is_some() => format!(
            "; {} since {}",
            change(latest.score, before.score),
            esc(before.date())
        ),
        Some(_) => String::new(),
        None => "; the first run of its series".to_owned(),
    };
    format!("<p class=\"stat\">Score <strong>{value}</strong> <small>{why}{since}</small></p>")
}

fn table(caption: &str, head: &[(&str, bool)], rows: &[Vec<String>]) -> String {
    let mut out = format!("<div class=\"scroll\"><table><caption>{caption}</caption><thead><tr>");
    for (name, numeric) in head {
        let class = if *numeric { " class=\"num\"" } else { "" };
        put!(out, "<th scope=\"col\"{class}>{name}</th>");
    }
    out.push_str("</tr></thead><tbody>");
    for row in rows {
        out.push_str("<tr>");
        for (cell, (_, numeric)) in row.iter().zip(head) {
            let class = if *numeric { " class=\"num\"" } else { "" };
            put!(out, "<td{class}>{cell}</td>");
        }
        out.push_str("</tr>");
    }
    out + "</tbody></table></div>"
}

fn score_section(runs: &[Run]) -> String {
    let rows: Vec<Vec<String>> = runs
        .iter()
        .rev()
        .map(|run| {
            vec![
                esc(run.date()),
                format!("<code>{}</code>", esc(&run.name)),
                format!(
                    "<code>{}</code>",
                    esc(run.rev.get(..10).unwrap_or(&run.rev))
                ),
                (run.series + 1).to_string(),
                run.score
                    .map_or_else(|| "none".to_owned(), |v| number(v, 1)),
                shown(run.partial_score),
                esc(&run.missing.join(", ")),
            ]
        })
        .collect();
    format!(
        "<section><h2>Score history</h2><p class=\"explain\">Runs are placed left to right in \
         commit order at equal spacing, regardless of the dates between them; height is the \
         score on a 0&#8211;100 scale. Points of the same series are connected. The connection \
         stops at any run that has no full score and at every series boundary, which a dashed \
         vertical rule marks: runs measured under different configurations are not comparable. \
         Each point's tooltip gives its score.</p>{}{}</section>",
        charts::score_chart(runs),
        table(
            "Score per run (newest at the top)",
            &[
                ("commit date", false),
                ("run", false),
                ("commit", false),
                ("series", true),
                ("score", true),
                ("partial score", true),
                ("metrics without a reading", false),
            ],
            &rows,
        )
    )
}

/// Every metric id the runs record, ordered by origin (`D` number), unknown origins last.
fn metric_ids(runs: &[Run]) -> Vec<String> {
    let mut ids: Vec<(u32, String)> = Vec::new();
    for run in runs.iter().rev() {
        for row in &run.metrics {
            if ids.iter().any(|(_, id)| *id == row.id) {
                continue;
            }
            let origin = Metric::from_id(&row.id)
                .map(Metric::origin)
                .or(row.origin.as_deref());
            let rank = origin
                .and_then(|o| o.strip_prefix('D'))
                .and_then(|n| n.parse().ok())
                .unwrap_or(u32::MAX);
            ids.push((rank, row.id.clone()));
        }
    }
    ids.sort();
    ids.into_iter().map(|(_, id)| id).collect()
}

fn definition(id: &str) -> String {
    Metric::from_id(id).map_or_else(
        || "not a metric this build knows".to_owned(),
        |m| format!("{}; a rise means {}", esc(m.definition()), esc(m.catches())),
    )
}

/// One metric's row at the latest run, its change against `before`.
fn metric_row(id: &str, latest: &Run, before: Option<&Run>) -> Vec<String> {
    let row = latest.metric(id);
    let moved = match (row, before) {
        (None, _) => "absent from this run".to_owned(),
        (Some(_), None) => "nothing earlier in this series".to_owned(),
        (Some(row), Some(before)) => {
            let was = before.metric(id);
            format!(
                "{} (score {})",
                change(row.value, was.and_then(|r| r.value)),
                change(row.score, was.and_then(|r| r.score))
            )
        }
    };
    let value = row.map_or_else(
        || "absent".to_owned(),
        |r| match (&r.value, &r.reason) {
            (None, Some(reason)) => format!("no reading: {}", esc(reason)),
            _ => shown(r.value),
        },
    );
    let band = |pick: fn(&MetricRow) -> f64| row.map_or_else(String::new, |r| exact(pick(r)));
    vec![
        format!("<code>{}</code>", esc(id)),
        definition(id),
        value,
        band(|r| r.green),
        band(|r| r.red),
        shown(row.and_then(|r| r.score)),
        row.map_or_else(String::new, |r| r.weight.to_string()),
        esc(&moved),
    ]
}

fn latest_metrics(runs: &[Run], latest: &Run, ids: &[String]) -> String {
    let before = previous(runs);
    let rows: Vec<Vec<String>> = ids
        .iter()
        .map(|id| metric_row(id, latest, before))
        .collect();
    let against = before.map_or_else(
        || "No earlier run shares this run's series, so no change column is filled.".to_owned(),
        |b| {
            format!(
                "Changes compare with run <code>{}</code> ({}).",
                esc(&b.name),
                esc(b.date())
            )
        },
    );
    format!(
        "<section><h2>Metrics in the newest run</h2><p class=\"explain\">{against} Each metric \
         earns a score from where its value sits relative to its two bounds: 100 when the value \
         is at the green bound or better, 0 when it is at the red bound or worse, and a \
         proportional amount for anything in between. The overall score averages those, each \
         weighted by its weight.</p>{}</section>",
        table(
            "Metrics in the newest run",
            &[
                ("id", false),
                ("what it counts", false),
                ("value", true),
                ("green", true),
                ("red", true),
                ("score", true),
                ("weight", true),
                ("change", true),
            ],
            &rows,
        )
    )
}

fn band_figure(runs: &[Run], id: &str) -> String {
    let latest = runs.last().and_then(|run| run.metric(id));
    let bounds = latest.map_or_else(String::new, |r| {
        format!(
            "; green {}, red {}, weight {}",
            exact(r.green),
            exact(r.red),
            r.weight
        )
    });
    let rows: Vec<Vec<String>> = runs
        .iter()
        .rev()
        .map(|run| {
            let (value, green, red) = run.metric(id).map_or_else(
                || {
                    (
                        "absent from this run".to_owned(),
                        String::new(),
                        String::new(),
                    )
                },
                |row| (shown(row.value), exact(row.green), exact(row.red)),
            );
            vec![
                esc(run.date()),
                format!("<code>{}</code>", esc(&run.name)),
                value,
                green,
                red,
            ]
        })
        .collect();
    format!(
        "<figure><figcaption><code>{}</code> {}<br><small>newest {}{bounds}</small>\
         </figcaption>{}<details><summary>Values and bounds per run</summary>{}</details>\
         </figure>",
        esc(id),
        definition(id),
        shown(latest.and_then(|r| r.value)),
        charts::band_chart(runs, id),
        table(
            &format!("<code>{}</code> per run (newest at the top)", esc(id)),
            &[
                ("commit date", false),
                ("run", false),
                ("value", true),
                ("green", true),
                ("red", true),
            ],
            &rows,
        )
    )
}

fn bands_section(runs: &[Run], ids: &[String]) -> String {
    let mut out = String::from(
        "<section><h2>Metric trends against their bounds</h2><p class=\"explain\">In every panel \
         the lower rule is the green bound and the upper rule the red bound. Each run's value is \
         plotted relative to the bounds that run used, which gives every panel the same scale \
         whatever the metric's unit. Values outside the bounds are pinned to a margin just past \
         the nearer rule. Lower is better for all metrics, so a falling line is an \
         improvement. The line stops at a series boundary and at any run without a reading for \
         that metric. Under each panel, its values and the bounds each run used.</p>\
         <div class=\"panels\">",
    );
    for id in ids {
        out.push_str(&band_figure(runs, id));
    }
    out + "</div></section>"
}

/// What the file pictures cover, escaped: the run's commit date and its history window.
fn window(latest: &Run) -> String {
    format!(
        "Files at the commit dated {}, commits counted over the {} days up to and including it",
        esc(latest.date()),
        latest.history_days
    )
}

fn files_section(latest: &Run) -> String {
    if latest.files.is_empty() {
        return "<section><h2>Files by size and churn</h2><p class=\"explain\">The newest run \
                recorded no sized files, so this section is empty.</p></section>"
            .to_owned();
    }
    let groups = files::cells(&latest.files);
    let cells: Vec<&Cell> = groups.iter().flat_map(|(_, cells)| cells).collect();
    let rows: Vec<Vec<String>> = cells
        .iter()
        .map(|c| {
            vec![
                esc(&c.group),
                format!("<code>{}</code>", esc(&c.name)),
                number(as_f64(c.lines), 0),
                number(c.commits, 1),
                c.ccn.map_or_else(|| "absent".to_owned(), |v| number(v, 0)),
            ]
        })
        .collect();
    let mut out = format!(
        "<section><h2>Files by size and churn</h2><p class=\"explain\">Every file the newest run \
         sized, boxed by the first two directory levels of its path. A rectangle's size is \
         proportional to the file's nonblank lines, and its colour gives how many commits in \
         the history window touched it. The {} biggest files each get their own rectangle; the \
         remaining files in a box share one rectangle, coloured by their average commit count \
         weighted by line count. Each rectangle's tooltip gives its figures.</p>{}{}{}</section>",
        files::OWN_CELLS,
        files::legend(),
        files::treemap(&groups, &window(latest)),
        table(
            &format!("All {} treemap rectangles, box by box", cells.len()),
            &[
                ("box", false),
                ("rectangle", false),
                ("nonblank lines", true),
                ("commits", true),
                ("summed CCN", true),
            ],
            &rows,
        )
    );
    out.push_str(&scatter_section(latest));
    out.push_str(&largest_section(&latest.files));
    out
}

fn scatter_section(latest: &Run) -> String {
    let points = files::plotted(&latest.files);
    let rows: Vec<Vec<String>> = points
        .iter()
        .map(|f| {
            vec![
                format!("<code>{}</code>", esc(&f.path)),
                f.commits.to_string(),
                number(as_f64(f.lines), 0),
            ]
        })
        .collect();
    format!(
        "<section><h2>Size against churn</h2><p class=\"explain\">Horizontal position is the commit \
         count in the history window; vertical position is nonblank lines. Both axes are \
         logarithmic, so equal distances stand for equal ratios. A file toward the upper right \
         is both big and frequently edited, which makes it the likeliest candidate for \
         splitting. Shown: {} files that changed in the window, capped at {} and chosen by \
         lines times commits. Not shown: {} sized files with zero commits or zero lines.</p>\
         {}{}</section>",
        points.len(),
        files::SCATTER_POINTS,
        files::unplottable(&latest.files),
        files::scatter(&points, latest.large_file_lines(), &window(latest)),
        table(
            "Plotted files, highest lines times commits first",
            &[("file", false), ("commits", true), ("nonblank lines", true)],
            &rows,
        )
    )
}

fn largest_section(all: &[FileRow]) -> String {
    let listed = files::largest_and_busiest(all);
    let rows: Vec<Vec<String>> = listed
        .iter()
        .map(|(f, why)| {
            vec![
                format!("<code>{}</code>", esc(&f.path)),
                (*why).to_owned(),
                number(as_f64(f.lines), 0),
                f.commits.to_string(),
                f.ccn.map_or_else(|| "absent".to_owned(), |v| number(v, 0)),
            ]
        })
        .collect();
    format!(
        "<section><h2>Biggest and most-changed files</h2><p class=\"explain\">The top {n} files by \
         nonblank lines merged with the top {n} by commit count in the history window, then \
         sorted by lines times commits.</p>{}</section>",
        table(
            "Biggest and most-changed files",
            &[
                ("file", false),
                ("in the top by", false),
                ("nonblank lines", true),
                ("commits", true),
                ("summed CCN", true),
            ],
            &rows,
        ),
        n = files::TOP_FILES
    )
}

fn series_section(runs: &[Run]) -> String {
    let mut out = String::from(
        "<section><h2>Series</h2><p class=\"explain\">Consecutive runs recorded with an \
         identical configuration form a series. Any edit to bands, weights, path sets or the \
         enabled metrics begins another one. Open a series to read its configuration.</p>",
    );
    for (index, run) in runs.iter().enumerate() {
        if index > 0 && runs[index - 1].series == run.series {
            continue;
        }
        let members = runs.iter().filter(|r| r.series == run.series).count();
        let same = runs[..index]
            .iter()
            .find(|r| r.configuration == run.configuration)
            .map_or_else(String::new, |r| {
                format!("; configuration identical to series {}", r.series + 1)
            });
        put!(
            out,
            "<details><summary>Series {}: {members} {} starting {}{same}</summary><pre>{}</pre>\
             </details>",
            run.series + 1,
            plural(members, "run", "runs"),
            esc(run.date()),
            esc(&run.config_text)
        );
    }
    out + "</section>"
}
