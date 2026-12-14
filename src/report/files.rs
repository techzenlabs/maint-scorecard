//! File-level views of the newest run: a treemap (area from nonblank lines, colour from commit
//! count), a log-log scatter of lines against commits, and a top-files list.
//!
//! Drawing cost does not grow with the number of files. Only the [`OWN_CELLS`] biggest files
//! get individual treemap rectangles, with the rest merged per directory box, and the scatter
//! keeps the [`SCATTER_POINTS`] files with the highest lines times commits.

use std::collections::BTreeMap;

use super::runs::FileRow;
use super::{as_f64, esc, fitted, number, text_width};

/// Files that get an individual treemap rectangle, biggest first.
pub const OWN_CELLS: usize = 60;
/// Cap on scatter points.
pub const SCATTER_POINTS: usize = 300;
/// Length of each of the two top lists (by lines, by commits) that are merged.
pub const TOP_FILES: usize = 10;
/// Lower edges of the colour steps above the first. A merged rectangle's commit figure is an
/// average and may be fractional, so a step includes its lower edge and excludes its upper.
const SHADE_EDGES: [f64; 4] = [1.0, 10.0, 50.0, 150.0];
/// Legend text for each colour step, palest first.
pub const SHADE_LABELS: [&str; 5] = [
    "below 1",
    "at least 1, below 10",
    "at least 10, below 50",
    "at least 50, below 150",
    "150 and above",
];

/// One treemap rectangle: either a single file or the merged remainder of a directory box.
#[derive(Debug)]
pub struct Cell {
    pub group: String,
    pub name: String,
    pub lines: u64,
    /// Commit count in the window; for a merged rectangle, the line-weighted average.
    pub commits: f64,
    pub ccn: Option<f64>,
}

/// The box a file belongs to: up to two leading directories of its path, or `top level`.
fn group(path: &str) -> String {
    let dirs: Vec<&str> = path.split('/').collect();
    let dirs = &dirs[..dirs.len().saturating_sub(1)];
    if dirs.is_empty() {
        return "top level".to_owned();
    }
    dirs[..dirs.len().min(2)].join("/") + "/"
}

fn shade(commits: f64) -> usize {
    SHADE_EDGES.iter().filter(|&&edge| commits >= edge).count()
}

/// Rectangles grouped into boxes, boxes ordered by total lines descending, rectangles likewise.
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

/// Squarified layout (Bruls, Huizing and van Wijk): `areas` sorted descending are packed into
/// `bounds` in strips, a strip growing while that does not worsen its most elongated member.
/// Returns each input index with its rectangle.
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

/// Tooltip text for a rectangle.
pub fn describe(cell: &Cell) -> String {
    let ccn = cell
        .ccn
        .map_or_else(String::new, |c| format!(", summed CCN {}", number(c, 0)));
    format!(
        "{}: {} nonblank lines; {} commits in the window{ccn}",
        esc(&cell.name),
        number(as_f64(cell.lines), 0),
        number(cell.commits, 1)
    )
}

/// The treemap as one SVG: boxes laid out first, then the rectangles inside each box. `window`
/// leads the description: the commit and the days its commit counts cover, already escaped.
pub fn treemap(groups: &[(String, Vec<Cell>)], window: &str) -> String {
    let (w, h) = (1032.0, 520.0);
    let mut out = format!(
        "<svg role=\"img\" aria-label=\"{window}: treemap of sized files grouped by directory, \
         rectangle size from nonblank lines and colour from commits in that window. Every \
         rectangle is listed in the table below.\" viewBox=\"0 0 {w} {h}\">"
    );
    let areas: Vec<f64> = groups.iter().map(|(_, c)| as_f64(total(c))).collect();
    let boxes: Vec<(usize, Rect, f64, Rect)> = squarify(&areas, (0.0, 0.0, w, h))
        .into_iter()
        .map(|(index, (gx, gy, gw, gh))| {
            let head = if gw > 60.0 && gh > 40.0 { 16.0 } else { 0.0 };
            let inset = (gw / 4.0).min(1.0).min((gh - head) / 4.0).max(0.0);
            let inner = (
                gx + inset,
                gy + head + inset,
                gw - 2.0 * inset,
                gh - head - 2.0 * inset,
            );
            (index, (gx, gy, gw, gh), head, inner)
        })
        .collect();
    // A box's title and inset take a share of its area that differs from box to box, so every
    // box's cells are drawn at the scale of the most crowded one: one area per line everywhere,
    // and a smaller file never draws larger than a bigger one.
    let scale = boxes
        .iter()
        .filter(|(index, ..)| areas[*index] > 0.0)
        .map(|(index, _, _, (_, _, iw, ih))| iw * ih / areas[*index])
        .fold(f64::INFINITY, f64::min);
    for (index, (gx, gy, gw, _), head, (ix, iy, iw, ih)) in boxes {
        let (name, cells) = &groups[index];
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
        if !scale.is_finite() || iw <= 0.0 || ih <= 0.0 {
            continue;
        }
        let needed = areas[index] * scale;
        let used = if iw >= ih {
            (ix, iy, needed / ih, ih)
        } else {
            (ix, iy, iw, needed / iw)
        };
        let sizes: Vec<f64> = cells.iter().map(|c| as_f64(c.lines)).collect();
        for (at, rect) in squarify(&sizes, used) {
            out.push_str(&cell_svg(&cells[at], rect));
        }
    }
    out + "</svg>"
}

/// One rectangle, drawn at exactly the size the layout gave it so that its area stays in
/// proportion to its lines; the outline every rectangle carries is what separates neighbours.
fn cell_svg(cell: &Cell, (x, y, w, h): Rect) -> String {
    let tone = shade(cell.commits);
    let base = cell.name.rsplit('/').next().unwrap_or(&cell.name);
    let label = if h >= 16.0 && text_width(base) + 8.0 < w {
        format!(
            "<text class=\"on{tone}\" x=\"{:.1}\" y=\"{:.1}\">{}</text>",
            x + 4.0,
            y + 13.0,
            esc(base)
        )
    } else {
        String::new()
    };
    format!(
        "<g class=\"cell\"><title>{}</title><rect class=\"heat{tone}\" x=\"{x:.3}\" y=\"{y:.3}\" \
         width=\"{w:.3}\" height=\"{h:.3}\"/>{label}</g>",
        describe(cell),
    )
}

/// Scatter candidates: files with at least one line and one commit, ordered by lines times
/// commits descending and cut to [`SCATTER_POINTS`].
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

/// Log-log scatter, commits on x and nonblank lines on y. When the run's configuration sets a
/// large-file threshold, a dashed horizontal rule is drawn at it. `window` leads the
/// description, as for [`treemap`].
pub fn scatter(points: &[&FileRow], large: Option<i64>, window: &str) -> String {
    let plane = Plane {
        xmax: points
            .iter()
            .map(|f| as_f64(f.commits))
            .fold(10.0, f64::max),
        ymax: points.iter().map(|f| as_f64(f.lines)).fold(100.0, f64::max),
    };
    let mut out = format!(
        "<svg role=\"img\" aria-label=\"{window}: scatter plot of {} files, commits in that \
         window across and nonblank lines up, both axes logarithmic. Every plotted file is listed \
         in the table below.\" viewBox=\"0 0 {W} {H}\">",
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
                "<line class=\"limit\" x1=\"{LEFT}\" x2=\"{}\" y1=\"{at:.1}\" y2=\"{at:.1}\"/>\
                 <text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">large file: {} nonblank \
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
            "<circle class=\"point\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\"><title>{}: {} commits; {} \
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

/// Two logarithmic scales, each starting at 1 and ending at the largest value plotted.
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

    /// Guides and tick labels at 1, 2 and 5 of each decade, plus the axis titles.
    fn axes(&self) -> String {
        let mut out = String::new();
        for t in ticks(self.xmax) {
            put!(
                out,
                "<line class=\"guide\" x1=\"{x:.1}\" x2=\"{x:.1}\" y1=\"{TOP}\" y2=\"{}\"/><text \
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
                "<line class=\"guide\" x1=\"{LEFT}\" x2=\"{}\" y1=\"{y:.1}\" y2=\"{y:.1}\"/><text \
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
            "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"middle\">commits in window, log \
             axis</text><text transform=\"translate(14,{:.1}) rotate(-90)\" \
             text-anchor=\"middle\">nonblank lines, log axis</text>",
            f64::midpoint(LEFT, W - RIGHT),
            H - 6.0,
            f64::midpoint(TOP, H - BOTTOM)
        );
        out
    }
}

/// The union of the top [`TOP_FILES`] by lines and the top [`TOP_FILES`] by commits, each file
/// once and tagged with the list or lists it came from, sorted by lines times commits and then
/// by lines.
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
            (true, true) => "lines and commits",
            (true, false) => "lines",
            _ => "commits",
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

/// Count of files the scatter omits because they have zero commits or zero lines.
pub fn unplottable(files: &[FileRow]) -> usize {
    files
        .iter()
        .filter(|f| f.commits == 0 || f.lines == 0)
        .count()
}

/// The colour key: one chip and its text per step.
pub fn legend() -> String {
    let mut out = String::from("<p class=\"key\"><span>Commits in the window:</span>");
    for (index, label) in SHADE_LABELS.iter().enumerate() {
        put!(
            out,
            "<span><span class=\"chip heat{index}\" aria-hidden=\"true\"></span>{label}</span>"
        );
    }
    out + "</p>"
}
