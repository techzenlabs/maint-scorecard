//! The page: its sections in order, each chart followed by a table of the numbers it draws.

use crate::metric::Metric;

use super::files::{self, Cell};
use super::runs::{FileRow, MetricRow, Run};
use super::{as_f64, change, charts, esc, number, palette, shown};

const CSS: &str = "body{margin:0;background:var(--surface);color:var(--ink);\
font:15px/1.5 system-ui,-apple-system,\"Segoe UI\",sans-serif}\
main{max-width:1080px;margin:0 auto;padding:24px}\
h1{font-size:24px;margin:0 0 4px}\
h2{font-size:18px;margin:32px 0 8px;border-top:1px solid var(--rule);padding-top:16px}\
.meta,.note,caption,summary{color:var(--ink2)}code,pre{font:13px ui-monospace,monospace}\
pre{white-space:pre-wrap;background:var(--raised);color:var(--ink);padding:8px}\
caption{text-align:left;padding:4px 0}\
table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums;margin:8px 0}\
th,td{text-align:left;padding:4px 8px;border-bottom:1px solid var(--rule);vertical-align:top}\
td.n,th.n{text-align:right}.wide{overflow-x:auto}\
.tiles{display:flex;gap:16px;flex-wrap:wrap}\
.tile{background:var(--raised);border-radius:8px;padding:12px 16px;flex:1 1 220px}\
.tile b{display:block;font-size:32px}\
.legend{display:flex;gap:16px;flex-wrap:wrap;margin:4px 0;color:var(--ink2)}\
.sw{display:inline-block;width:12px;height:12px;border-radius:3px;margin-right:6px;\
vertical-align:-1px;border:1px solid var(--rule)}\
svg{width:100%;height:auto;display:block}svg text{fill:var(--ink2);font-size:11px}\
.grid{stroke:var(--rule);stroke-width:1}\
.line{fill:none;stroke:var(--s1);stroke-width:2;stroke-linejoin:round;stroke-linecap:round}\
.dot{fill:var(--s1);stroke:var(--surface);stroke-width:2}\
.series-start,.threshold{stroke:var(--ink);stroke-width:1;stroke-dasharray:4 3}\
.multiples{display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));gap:16px}\
.multiples figure{margin:0}.multiples figcaption{font-size:13px}\
details{margin:8px 0}";

/// The page over `runs`, oldest first; `runs` is never empty.
pub fn render(runs: &[Run]) -> String {
    let Some(latest) = runs.last() else {
        return String::new();
    };
    let ids = metric_ids(runs);
    let mut out = head(runs, latest);
    out.push_str(&tiles(runs, latest));
    out.push_str(&score_section(runs));
    out.push_str(&latest_metrics(runs, latest, &ids));
    out.push_str(&bands_section(runs, &ids));
    out.push_str(&files_section(latest));
    out.push_str(&series_section(runs));
    out + "</main></body></html>\n"
}

fn shade_css() -> String {
    let mut out = String::new();
    for i in 0..files::CHURN_LABELS.len() {
        put!(
            out,
            ".q{i}{{fill:var(--q{i});background:var(--q{i})}}svg text.t{i}{{fill:var(--t{i})}}"
        );
    }
    out
}

fn head(runs: &[Run], latest: &Run) -> String {
    let first = runs.first().map_or("", Run::date);
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width,initial-scale=1\"><title>Maintainability scorecard, {date}\
         </title><style>{}{CSS}{}</style></head><body><main><h1>Maintainability scorecard, \
         {date}</h1><p class=\"meta\">{} runs, of commits from {} to {date}, in {} series. The \
         latest is run <code>{}</code> of <code>{}</code>, committed {}. Advisory: no gate reads \
         this page. Read the trend, not the absolute score.</p>",
        palette::css(),
        shade_css(),
        runs.len(),
        esc(first),
        latest.series + 1,
        esc(&latest.name),
        esc(&latest.rev),
        esc(&latest.committed),
        date = esc(latest.date()),
    )
}

/// The run before `latest` when it is in the same series.
fn previous(runs: &[Run]) -> Option<&Run> {
    let [.., before, latest] = runs else {
        return None;
    };
    (before.series == latest.series).then_some(before)
}

fn tiles(runs: &[Run], latest: &Run) -> String {
    let value = latest
        .score
        .map_or_else(|| "withheld".to_owned(), |v| number(v, 1));
    let why = if latest.score.is_some() {
        "of 100".to_owned()
    } else {
        format!(
            "partial score {} over the metrics read; not measured: {}",
            shown(latest.partial_score),
            esc(&latest.missing.join(", "))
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
    format!(
        "<div class=\"tiles\"><div class=\"tile\"><span>Score</span><b>{value}</b>\
         <span>{why}{since}</span></div></div>"
    )
}

fn table(caption: &str, head: &[(&str, bool)], rows: &[Vec<String>]) -> String {
    let mut out = format!("<div class=\"wide\"><table><caption>{caption}</caption><thead><tr>");
    for (name, numeric) in head {
        let class = if *numeric { " class=\"n\"" } else { "" };
        put!(out, "<th scope=\"col\"{class}>{name}</th>");
    }
    out.push_str("</tr></thead><tbody>");
    for row in rows {
        out.push_str("<tr>");
        for (cell, (_, numeric)) in row.iter().zip(head) {
            let class = if *numeric { " class=\"n\"" } else { "" };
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
                    .map_or_else(|| "withheld".to_owned(), |v| number(v, 1)),
                shown(run.partial_score),
                esc(&run.missing.join(", ")),
            ]
        })
        .collect();
    format!(
        "<h2>Score by run</h2><p class=\"note\">Across is the runs in commit order, oldest on the \
         left, one even step apart however much time lies between them. Up is the score, 0 to \
         100. A line joins consecutive runs of one series; it breaks where a run withheld its \
         score, and a dashed rule marks where a new series starts, because a run measured under \
         a different configuration is not comparable with the one before. Hover over a dot for \
         its value.</p>{}{}",
        charts::score_chart(runs),
        table(
            "The score by run, newest first",
            &[
                ("commit date", false),
                ("run", false),
                ("commit", false),
                ("series", true),
                ("score", true),
                ("partial score", true),
                ("not measured", false),
            ],
            &rows,
        )
    )
}

/// Every metric id the runs record, in the order of the scorecard the tool was ported from.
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
        (None, _) => "not measured this run".to_owned(),
        (Some(_), None) => "first run of its series".to_owned(),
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
        || "not recorded".to_owned(),
        |r| match (&r.value, &r.reason) {
            (None, Some(reason)) => format!("not measured: {}", esc(reason)),
            _ => shown(r.value),
        },
    );
    let band = |pick: fn(&MetricRow) -> f64| row.map_or_else(String::new, |r| number(pick(r), 3));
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
        || "The latest run is the first of its series, so there is no change to show.".to_owned(),
        |b| {
            format!(
                "Change is against run <code>{}</code> of {}.",
                esc(&b.name),
                esc(b.date())
            )
        },
    );
    format!(
        "<h2>The metrics at the latest run</h2><p class=\"note\">{against} A metric scores 100 at \
         green or better and 0 at red or worse, linear between; the score is the weighted \
         mean.</p>{}",
        table(
            "Each metric at the latest run",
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

fn bands_section(runs: &[Run], ids: &[String]) -> String {
    let mut out = String::from(
        "<h2>Each metric by run, on its band</h2><p class=\"note\">Each panel runs from the \
         metric's green bound, the lower line, to its red bound, the upper line, each run placed \
         between its own bounds, so every panel has the same shape whatever its unit. A value past \
         a bound is drawn just beyond its line. Every metric is lower-is-better: a line moving down \
         is improving. Lines break where a series starts or a run did not measure the \
         metric.</p><div class=\"multiples\">",
    );
    for id in ids {
        let latest = runs.last().and_then(|run| run.metric(id));
        let bounds = latest.map_or_else(String::new, |r| {
            format!(
                "green {}, red {}, weight {}",
                number(r.green, 3),
                number(r.red, 3),
                r.weight
            )
        });
        put!(
            out,
            "<figure><figcaption><code>{}</code> {}<br><span class=\"note\">latest {}; {bounds}\
             </span></figcaption>{}</figure>",
            esc(id),
            definition(id),
            shown(latest.and_then(|r| r.value)),
            charts::band_chart(runs, id)
        );
    }
    out.push_str("</div>");
    let mut head: Vec<(&str, bool)> = vec![("commit date", false), ("run", false)];
    let escaped: Vec<String> = ids
        .iter()
        .map(|id| format!("<code>{}</code>", esc(id)))
        .collect();
    head.extend(escaped.iter().map(|id| (id.as_str(), true)));
    let rows: Vec<Vec<String>> = runs
        .iter()
        .rev()
        .map(|run| {
            let mut row = vec![esc(run.date()), format!("<code>{}</code>", esc(&run.name))];
            row.extend(
                ids.iter()
                    .map(|id| shown(run.metric(id).and_then(|r| r.value))),
            );
            row
        })
        .collect();
    out + &table("Each metric by run, newest first", &head, &rows)
}

fn files_section(latest: &Run) -> String {
    if latest.files.is_empty() {
        return "<h2>Where the code is</h2><p class=\"note\">The latest run sized no files, so \
                there is nothing to draw.</p>"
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
                c.ccn
                    .map_or_else(|| "not recorded".to_owned(), |v| number(v, 0)),
            ]
        })
        .collect();
    let mut out = format!(
        "<h2>Where the code is, and where the changes land</h2><p class=\"note\">The latest run's \
         sized files, grouped by their first two directories. A cell's area is its nonblank lines \
         and its shade its commits in the history window. The {} largest files are cells of their \
         own; a group's other files are one cell, shaded by their mean commits weighted by lines. \
         Hover over a cell for its numbers.</p>{}{}{}",
        files::OWN_CELLS,
        files::legend(),
        files::treemap(&groups),
        table(
            &format!("The treemap's {} cells, by group", cells.len()),
            &[
                ("group", false),
                ("cell", false),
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
        "<h2>Size against churn</h2><p class=\"note\">Right is more commits in the history window \
         and up is more nonblank lines, both on log scales, so each step along an axis \
         multiplies. A file far to the top right is large and changes often: where a split pays \
         most. {} files with a commit in the window are plotted, at most {}, the largest lines \
         times commits first; {} sized files had no commit in the window or no line.</p>{}{}",
        points.len(),
        files::SCATTER_POINTS,
        files::unplottable(&latest.files),
        files::scatter(&points, latest.large_file_lines()),
        table(
            "The plotted files, largest lines times commits first",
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
                f.ccn
                    .map_or_else(|| "not recorded".to_owned(), |v| number(v, 0)),
            ]
        })
        .collect();
    format!(
        "<h2>The largest and busiest files</h2><p class=\"note\">The {n} files with the most \
         nonblank lines and the {n} with the most commits in the history window, ranked by lines \
         times commits.</p>{}",
        table(
            "The largest and busiest files",
            &[
                ("file", false),
                ("listed as", false),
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
        "<h2>Series</h2><p class=\"note\">A series is a stretch of consecutive runs measured under \
         one configuration. Changing a band, a weight, a path set or the metrics measured starts \
         a new one.</p>",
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
                format!(", the same configuration as series {}", r.series + 1)
            });
        put!(
            out,
            "<details><summary>Series {}: {members} runs from {}{same}</summary><pre>{}</pre>\
             </details>",
            run.series + 1,
            esc(run.date()),
            esc(&run.config_text)
        );
    }
    out
}
