//! The latest run's files: a treemap of where the lines are, shaded by how often they change, a
//! scatter of size against churn, and the largest and busiest files.
//!
//! Both pictures are bounded however many files a run sized: the treemap draws the largest
//! files as their own cells and folds the rest of each directory into one, and the scatter
//! plots the busiest files by lines times commits.

use std::collections::BTreeMap;

use super::runs::FileRow;
use super::{as_f64, esc, fitted, number, text_width};

/// The most files the treemap draws as cells of their own.
pub const OWN_CELLS: usize = 60;
/// The most files the scatter plots.
pub const SCATTER_POINTS: usize = 300;
/// How many files each of the largest and the busiest lists names.
pub const TOP_FILES: usize = 10;
/// The commit counts at which a cell's shade steps up; a folded cell's mean can fall between
/// whole numbers, so each bin is half-open.
const CHURN_EDGES: [f64; 4] = [1.0, 10.0, 50.0, 150.0];
pub const CHURN_LABELS: [&str; 5] = [
    "under 1",
    "1 to under 10",
    "10 to under 50",
    "50 to under 150",
    "150 or more",
];

/// A treemap cell: one file, or a directory's other files folded into one.
#[derive(Debug)]
pub struct Cell {
    pub group: String,
    pub name: String,
    pub lines: u64,
    /// Commits in the window; for a folded cell, its files' mean weighted by lines.
    pub commits: f64,
    pub ccn: Option<f64>,
}

/// A file's treemap group: its first two directories, or the top level.
fn group(path: &str) -> String {
    let dirs: Vec<&str> = path.split('/').collect();
    let dirs = &dirs[..dirs.len().saturating_sub(1)];
    if dirs.is_empty() {
        return "top level".to_owned();
    }
    dirs[..dirs.len().min(2)].join("/") + "/"
}

fn shade(commits: f64) -> usize {
    CHURN_EDGES.iter().filter(|&&edge| commits >= edge).count()
}

/// The cells by group, groups largest first, each group's cells largest first.
pub fn cells(files: &[FileRow]) -> Vec<(String, Vec<Cell>)> {
    let mut ranked: Vec<&FileRow> = files.iter().filter(|f| f.lines > 0).collect();
    ranked.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| a.path.cmp(&b.path)));
    let mut groups: BTreeMap<String, Vec<Cell>> = BTreeMap::new();
    let mut rest: BTreeMap<String, Vec<&FileRow>> = BTreeMap::new();
    for (rank, file) in ranked.into_iter().enumerate() {
        let name = group(&file.path);
        if rank < OWN_CELLS {
            groups.entry(name.clone()).or_default().push(Cell {
                group: name,
                name: file.path.clone(),
                lines: file.lines,
                commits: as_f64(file.commits),
                ccn: file.ccn,
            });
        } else {
            rest.entry(name).or_default().push(file);
        }
    }
    for (name, folded) in rest {
        let lines: u64 = folded.iter().map(|f| f.lines).sum();
        let weighted: f64 = folded
            .iter()
            .map(|f| as_f64(f.lines) * as_f64(f.commits))
            .sum();
        let ccn = folded.iter().map(|f| f.ccn).sum::<Option<f64>>();
        groups.entry(name.clone()).or_default().push(Cell {
            group: name,
            name: format!("{} other files", folded.len()),
            lines,
            commits: weighted / as_f64(lines),
            ccn,
        });
    }
    let mut out: Vec<(String, Vec<Cell>)> = groups.into_iter().collect();
    out.sort_by_key(|(name, cells)| (std::cmp::Reverse(total(cells)), name.clone()));
    out
}

fn total(cells: &[Cell]) -> u64 {
    cells.iter().map(|c| c.lines).sum()
}

type Rect = (f64, f64, f64, f64);

/// Areas, largest first, laid out as a squarified treemap in the box: each index's rectangle.
fn squarify(areas: &[f64], bounds: Rect) -> Vec<(usize, Rect)> {
    let (mut x, mut y, mut w, mut h) = bounds;
    let whole: f64 = areas.iter().sum();
    if whole <= 0.0 {
        return Vec::new();
    }
    let scale = w * h / whole;
    let mut left: Vec<(usize, f64)> = areas.iter().map(|a| a * scale).enumerate().collect();
    let worst = |row: &[(usize, f64)], side: f64| {
        let sum: f64 = row.iter().map(|r| r.1).sum();
        row.iter()
            .map(|&(_, a)| (side * side * a / (sum * sum)).max(sum * sum / (side * side * a)))
            .fold(0.0, f64::max)
    };
    let mut out = Vec::new();
    while !left.is_empty() {
        let side = w.min(h);
        let mut taken = 1;
        while taken < left.len() && worst(&left[..=taken], side) <= worst(&left[..taken], side) {
            taken += 1;
        }
        let row: Vec<(usize, f64)> = left.drain(..taken).collect();
        let depth = row.iter().map(|r| r.1).sum::<f64>() / side;
        let mut offset = 0.0;
        for (index, a) in row {
            let along = a / depth;
            out.push(if w >= h {
                (index, (x, y + offset, depth, along))
            } else {
                (index, (x + offset, y, along, depth))
            });
            offset += along;
        }
        if w >= h {
            x += depth;
            w -= depth;
        } else {
            y += depth;
            h -= depth;
        }
    }
    out
}

/// A cell's description, for its title and the table.
pub fn describe(cell: &Cell) -> String {
    let ccn = cell
        .ccn
        .map_or_else(String::new, |c| format!(", summed CCN {}", number(c, 0)));
    format!(
        "{}: {} nonblank lines, {} commits in the window{ccn}",
        esc(&cell.name),
        number(as_f64(cell.lines), 0),
        number(cell.commits, 1)
    )
}

/// Area is nonblank lines and shade is commits in the window.
pub fn treemap(groups: &[(String, Vec<Cell>)]) -> String {
    let (w, h) = (1032.0, 520.0);
    let mut out = format!(
        "<svg viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"Treemap of the sized files: area \
         is nonblank lines, shade is commits in the history window. The table after it lists \
         every cell.\">"
    );
    let areas: Vec<f64> = groups.iter().map(|(_, c)| as_f64(total(c))).collect();
    for (index, (gx, gy, gw, gh)) in squarify(&areas, (0.0, 0.0, w, h)) {
        let (name, cells) = &groups[index];
        let head = if gw > 60.0 && gh > 40.0 { 16.0 } else { 0.0 };
        let title = fitted(name, gw - 8.0);
        if head > 0.0 && !title.is_empty() {
            put!(
                out,
                "<text x=\"{:.1}\" y=\"{:.1}\">{}</text>",
                gx + 4.0,
                gy + 12.0,
                esc(&title)
            );
        }
        let inset = (gw / 4.0).min(1.0).min((gh - head) / 4.0).max(0.0);
        let inner = (
            gx + inset,
            gy + head + inset,
            gw - 2.0 * inset,
            gh - head - 2.0 * inset,
        );
        let sizes: Vec<f64> = cells.iter().map(|c| as_f64(c.lines)).collect();
        for (at, rect) in squarify(&sizes, inner) {
            out.push_str(&cell_svg(&cells[at], rect));
        }
    }
    out + "</svg>"
}

fn cell_svg(cell: &Cell, (x, y, w, h): Rect) -> String {
    let tone = shade(cell.commits);
    let gap = (w / 4.0).min(0.5);
    let gap_y = (h / 4.0).min(0.5);
    let base = cell.name.rsplit('/').next().unwrap_or(&cell.name);
    let label = if h >= 16.0 && text_width(base) + 8.0 < w {
        format!(
            "<text class=\"t{tone}\" x=\"{:.1}\" y=\"{:.1}\">{}</text>",
            x + 4.0,
            y + 13.0,
            esc(base)
        )
    } else {
        String::new()
    };
    format!(
        "<g><title>{}</title><rect class=\"q{tone}\" x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" \
         height=\"{:.1}\"/>{label}</g>",
        describe(cell),
        x + gap,
        y + gap_y,
        (w - 2.0 * gap).max(0.5),
        (h - 2.0 * gap_y).max(0.5)
    )
}

/// The files the scatter plots: each with a commit and a line, the busiest by lines times
/// commits first, at most [`SCATTER_POINTS`] of them.
pub fn plotted(files: &[FileRow]) -> Vec<&FileRow> {
    let mut points: Vec<&FileRow> = files
        .iter()
        .filter(|f| f.commits >= 1 && f.lines >= 1)
        .collect();
    points.sort_by(|a, b| {
        let weight = |f: &FileRow| u128::from(f.lines) * u128::from(f.commits);
        weight(b).cmp(&weight(a)).then_with(|| a.path.cmp(&b.path))
    });
    points.truncate(SCATTER_POINTS);
    points
}

fn ticks(max: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut decade = 1.0;
    while decade <= max {
        for step in [1.0, 2.0, 5.0] {
            if decade * step <= max {
                out.push(decade * step);
            }
        }
        decade *= 10.0;
    }
    out
}

/// Right is more commits in the window and up is more nonblank lines, both on log scales; a
/// dashed line marks the run's large-file threshold when its configuration records one.
pub fn scatter(points: &[&FileRow], large: Option<i64>) -> String {
    let plane = Plane {
        xmax: points
            .iter()
            .map(|f| as_f64(f.commits))
            .fold(10.0, f64::max),
        ymax: points.iter().map(|f| as_f64(f.lines)).fold(100.0, f64::max),
    };
    let mut out = format!(
        "<svg viewBox=\"0 0 {W} {H}\" role=\"img\" aria-label=\"Scatter of {} files: commits in \
         the history window against nonblank lines, both on log scales. The table after it \
         lists every plotted file.\">",
        points.len()
    );
    out.push_str(&plane.axes());
    if let Some(lines) = large
        .and_then(|n| u64::try_from(n).ok())
        .filter(|&n| n >= 1)
    {
        let at = plane.y(as_f64(lines));
        if at >= TOP {
            put!(
                out,
                "<line class=\"threshold\" x1=\"{LEFT}\" x2=\"{}\" y1=\"{at:.1}\" y2=\"{at:.1}\"/>\
                 <text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">large-file threshold, {} \
                 lines</text>",
                W - RIGHT,
                W - RIGHT - 4.0,
                at - 4.0,
                number(as_f64(lines), 0)
            );
        }
    }
    for file in points {
        put!(
            out,
            "<circle class=\"dot\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\"><title>{}: {} commits, {} \
             nonblank lines</title></circle>",
            plane.x(as_f64(file.commits)),
            plane.y(as_f64(file.lines)),
            esc(&file.path),
            file.commits,
            number(as_f64(file.lines), 0)
        );
    }
    out + "</svg>"
}

const W: f64 = 1032.0;
const H: f64 = 440.0;
const LEFT: f64 = 64.0;
const RIGHT: f64 = 16.0;
const TOP: f64 = 12.0;
const BOTTOM: f64 = 40.0;

/// The scatter's two log scales, each from 1 to its largest value.
struct Plane {
    xmax: f64,
    ymax: f64,
}

impl Plane {
    fn x(&self, v: f64) -> f64 {
        LEFT + (W - LEFT - RIGHT) * v.ln() / self.xmax.ln()
    }

    fn y(&self, v: f64) -> f64 {
        TOP + (H - TOP - BOTTOM) * (1.0 - v.ln() / self.ymax.ln())
    }

    /// The grid, the tick values and the two axis titles.
    fn axes(&self) -> String {
        let mut out = String::new();
        for t in ticks(self.xmax) {
            put!(
                out,
                "<line class=\"grid\" x1=\"{x:.1}\" x2=\"{x:.1}\" y1=\"{TOP}\" y2=\"{}\"/><text \
                 x=\"{x:.1}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
                H - BOTTOM,
                H - BOTTOM + 14.0,
                number(t, 0),
                x = self.x(t)
            );
        }
        for t in ticks(self.ymax) {
            put!(
                out,
                "<line class=\"grid\" x1=\"{LEFT}\" x2=\"{}\" y1=\"{y:.1}\" y2=\"{y:.1}\"/><text \
                 x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
                W - RIGHT,
                LEFT - 6.0,
                self.y(t) + 4.0,
                number(t, 0),
                y = self.y(t)
            );
        }
        put!(
            out,
            "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\">commits in the history window (log \
             scale)</text><text transform=\"translate(14,{:.1}) rotate(-90)\" \
             text-anchor=\"middle\">nonblank lines (log scale)</text>",
            f64::midpoint(LEFT, W - RIGHT),
            H - 6.0,
            f64::midpoint(TOP, H - BOTTOM)
        );
        out
    }
}

/// The [`TOP_FILES`] largest and the [`TOP_FILES`] busiest files, each once, with why it is
/// listed; ranked by lines times commits, then by lines.
pub fn largest_and_busiest(files: &[FileRow]) -> Vec<(&FileRow, &'static str)> {
    let top = |key: &dyn Fn(&FileRow) -> u64| {
        let mut ranked: Vec<&FileRow> = files.iter().filter(|f| key(f) > 0).collect();
        ranked.sort_by(|a, b| key(b).cmp(&key(a)).then_with(|| a.path.cmp(&b.path)));
        ranked.truncate(TOP_FILES);
        ranked
    };
    let largest = top(&|f| f.lines);
    let busiest = top(&|f| f.commits);
    let mut out: Vec<(&FileRow, &'static str)> = Vec::new();
    for file in largest.iter().chain(&busiest) {
        if out.iter().any(|(seen, _)| seen.path == file.path) {
            continue;
        }
        let why = match (
            largest.iter().any(|f| f.path == file.path),
            busiest.iter().any(|f| f.path == file.path),
        ) {
            (true, true) => "largest and busiest",
            (true, false) => "largest",
            _ => "busiest",
        };
        out.push((file, why));
    }
    out.sort_by(|(a, _), (b, _)| {
        let weight = |f: &FileRow| u128::from(f.lines) * u128::from(f.commits);
        weight(b)
            .cmp(&weight(a))
            .then_with(|| b.lines.cmp(&a.lines))
            .then_with(|| a.path.cmp(&b.path))
    });
    out
}

/// How many of `files` the scatter leaves out for having no commit or no line.
pub fn unplottable(files: &[FileRow]) -> usize {
    files
        .iter()
        .filter(|f| f.commits == 0 || f.lines == 0)
        .count()
}

/// The legend's swatches, one per shade.
pub fn legend() -> String {
    let mut out = String::from("<div class=\"legend\"><span>commits in the window:</span>");
    for (index, label) in CHURN_LABELS.iter().enumerate() {
        put!(out, "<span><i class=\"sw q{index}\"></i>{label}</span>");
    }
    out + "</div>"
}
