//! The report over stored runs written by hand: what it draws, what it escapes, what it loads
//! (nothing) and what it refuses.

use std::path::Path;
use std::process::Command;

use maint_scorecard::measure::FORMAT;
use maint_scorecard::report::palette::{MARK_PAIRS, SCHEMES, TEXT_PAIRS};
use maint_scorecard::report::runs::unix_seconds;
use maint_scorecard::report::{Limits, READABLE_FORMATS, report};
use scraper::{ElementRef, Html, Node, Selector};
use serde_json::{Value, json};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_maint-scorecard");
const CONFIG_A: &str = "[thresholds]\nlarge_file_lines = 1500\nhistory_days = 90\n";
/// The same configuration as A with its keys in another order: the same series.
const CONFIG_A_REORDERED: &str = "[thresholds]\nhistory_days = 90\nlarge_file_lines = 1500\n";
const CONFIG_B: &str = "[thresholds]\nlarge_file_lines = 800\nhistory_days = 90\n";

fn run(day: u32, score: Option<f64>, config: &str) -> Value {
    json!({
        "format": 1,
        "tool": {"name": "maint-scorecard", "version": "0.1.0"},
        "rev": format!("{day:040}"),
        "committed": format!("2026-01-{day:02}T12:00:00+00:00"),
        "history_days": 90,
        "score": score,
        "partial_score": score,
        "weight_measured": 6,
        "weight_enabled": 6,
        "missing": [],
        "metrics": [{
            "id": "large_files", "origin": "D4", "value": 20.0, "numerator": 2,
            "denominator": 10, "score": 90.9, "green": 15.0, "red": 70.0, "weight": 6
        }],
        "absolute": {"non_product_code_lines": 1, "product_lines": 1, "markdown_words_all": 1},
        "files": [["src/a.rs", 120, 3], ["src/b.rs", 40, 0], ["docs/c.py", 10, 1]],
        "config": config,
    })
}

struct Runs {
    dir: TempDir,
}

impl Runs {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
        Self { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn add_text(&self, name: &str, text: &str) {
        let dir = self.path().join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| unreachable!("mkdir: {e}"));
        std::fs::write(dir.join("measure.json"), text).unwrap_or_else(|e| unreachable!("{e}"));
    }

    fn add(&self, name: &str, value: &Value) {
        self.add_text(name, &value.to_string());
    }

    fn render(&self) -> Result<String, String> {
        self.render_with(Limits::default())
    }

    fn render_with(&self, limits: Limits) -> Result<String, String> {
        report(self.path(), limits).map_err(|e| e.to_string())
    }

    fn page(&self) -> String {
        self.render()
            .unwrap_or_else(|e| unreachable!("the report refused: {e}"))
    }
}

fn select<'a>(doc: &'a Html, css: &str) -> Vec<ElementRef<'a>> {
    let selector = Selector::parse(css).unwrap_or_else(|e| unreachable!("selector {css}: {e}"));
    doc.select(&selector).collect()
}

fn within<'a>(element: ElementRef<'a>, css: &str) -> Vec<ElementRef<'a>> {
    let selector = Selector::parse(css).unwrap_or_else(|e| unreachable!("selector {css}: {e}"));
    element.select(&selector).collect()
}

/// The score chart, the page's first picture.
fn score_chart(doc: &Html) -> ElementRef<'_> {
    select(doc, "svg")
        .into_iter()
        .next()
        .unwrap_or_else(|| unreachable!("no svg"))
}

fn polyline_lengths(chart: ElementRef<'_>) -> Vec<usize> {
    within(chart, "polyline")
        .iter()
        .map(|line| {
            line.value()
                .attr("points")
                .map_or(0, |p| p.split_whitespace().count())
        })
        .collect()
}

/// A reference that loads something: not empty, not a fragment of this page, not a `data:` URI.
fn loads(reference: &str) -> bool {
    let reference = reference.trim();
    !reference.is_empty()
        && !reference.starts_with('#')
        && !reference.to_ascii_lowercase().starts_with("data:")
}

fn css_fetches(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    for (marker, ends) in [("url(", &[')'][..]), ("@import", &[';'][..])] {
        for (at, _) in lower.match_indices(marker) {
            let rest = &text[at + marker.len()..];
            let end = rest.find(ends).unwrap_or(rest.len());
            let reference = rest[..end].trim().trim_matches(['"', '\'']);
            let reference = reference.strip_prefix("url(").unwrap_or(reference);
            let reference = reference.trim_matches(['"', '\'', ')', ' ']);
            if loads(reference) {
                found.push(format!("css {reference}"));
            }
        }
    }
    found
}

/// Parses `page` as HTML5 and lists what a browser would request when opening it: any `src`,
/// `data`, `poster` or `background` attribute; every `srcset` candidate; `href` on elements
/// other than the hyperlinks `a` and `area`; CSS `url(...)` and `@import`, whether in `<style>`
/// or a `style` attribute; and a refresh `<meta>`. Fragments and `data:` URIs are not requests.
fn fetches(page: &str) -> Vec<String> {
    let doc = Html::parse_document(page);
    let mut found = Vec::new();
    for node in doc.tree.nodes() {
        let Node::Element(element) = node.value() else {
            continue;
        };
        let tag = element.name().to_ascii_lowercase();
        for (name, value) in element.attrs() {
            let name = name.to_ascii_lowercase();
            let fetched = match name.as_str() {
                "src" | "data" | "poster" | "background" => loads(value),
                "href" => tag != "a" && tag != "area" && loads(value),
                "srcset" => value
                    .split(',')
                    .filter_map(|candidate| candidate.split_whitespace().next())
                    .any(loads),
                "style" => {
                    found.extend(css_fetches(value));
                    false
                }
                _ => false,
            };
            if fetched {
                found.push(format!("<{tag} {name}={value}>"));
            }
        }
        let refresh = element
            .attr("http-equiv")
            .is_some_and(|v| v.eq_ignore_ascii_case("refresh"));
        if tag == "meta" && refresh {
            found.push("<meta http-equiv=refresh>".to_owned());
        }
    }
    for style in select(&doc, "style") {
        found.extend(css_fetches(&style.text().collect::<String>()));
    }
    found
}

/// Script by any route: an element, an event-handler attribute or a `javascript:` URL.
fn scripts(page: &str) -> Vec<String> {
    let doc = Html::parse_document(page);
    let mut found: Vec<String> = select(&doc, "script")
        .iter()
        .map(|_| "<script>".to_owned())
        .collect();
    for element in select(&doc, "*") {
        for (name, value) in element.value().attrs() {
            let on = name.to_ascii_lowercase().starts_with("on");
            if on || value.trim().to_ascii_lowercase().starts_with("javascript:") {
                found.push(format!("{name}={value}"));
            }
        }
    }
    found
}

#[test]
fn the_fetch_finder_finds_every_kind_of_fetch_and_no_link_or_fragment() {
    let fetching = [
        "<img src=\"a.png\">",
        "<script src=\"x.js\"></script>",
        "<link rel=\"stylesheet\" href=\"s.css\">",
        "<iframe src=\"//example.com/\"></iframe>",
        "<object data=\"x.swf\"></object>",
        "<video poster=\"p.png\"></video>",
        "<table background=\"b.png\"></table>",
        "<img srcset=\"data:image/png;base64,AA 1x, b.png 2x\">",
        "<svg><use href=\"sprite.svg#a\"/></svg>",
        "<svg><image xlink:href=\"x.png\"/></svg>",
        "<svg><filter><feImage href=\"x.png\"/></filter></svg>",
        "<style>@import \"theme.css\";</style>",
        "<style>@import url(theme.css);</style>",
        "<style>body{background:url(bg.png)}</style>",
        "<div style=\"background: url('bg.png')\"></div>",
        "<meta http-equiv=\"refresh\" content=\"0;url=x\">",
    ];
    for page in fetching {
        assert_ne!(fetches(page), Vec::<String>::new(), "{page} fetches");
    }
    let quiet = [
        "<a href=\"https://example.com/\">a link</a>",
        "<svg><use href=\"#a\"/></svg>",
        "<img src=\"data:image/png;base64,AA\">",
        "<style>.a{fill:url(#g)}</style>",
        "<p>url(text.png) in prose is not CSS</p>",
    ];
    for page in quiet {
        assert_eq!(
            fetches(page),
            Vec::<String>::new(),
            "{page} fetches nothing"
        );
    }
    assert_eq!(scripts("<p onclick=\"x()\">a</p>").len(), 1);
    assert_eq!(scripts("<a href=\"javascript:x()\">a</a>").len(), 1);
}

#[test]
fn the_page_loads_nothing_and_runs_no_script() {
    let runs = Runs::new();
    runs.add("one", &run(1, Some(80.0), CONFIG_A));
    runs.add("two", &run(2, Some(85.0), CONFIG_A));
    let page = runs.page();
    assert_eq!(fetches(&page), Vec::<String>::new());
    assert_eq!(scripts(&page), Vec::<String>::new());
}

fn hostile(text: &str) -> String {
    format!("{text}<script>alert(1)</script><img src=x onerror=alert(2)>&amp;\"'")
}

#[test]
fn every_string_from_a_run_reaches_the_page_as_text() {
    let runs = Runs::new();
    let config = format!("note = {:?}\n", hostile("</pre>"));
    let mut value = run(1, None, &config);
    value["rev"] = json!(hostile("rev"));
    value["missing"] = json!([hostile("missing")]);
    value["metrics"][0]["id"] = json!(hostile("id"));
    value["metrics"][0]["value"] = Value::Null;
    value["metrics"][0]["reason"] = json!(hostile("reason"));
    value["files"] = json!([[hostile("src/f"), 10, 2]]);
    let name = "<b>&run";
    runs.add(name, &value);
    let page = runs.page();
    let doc = Html::parse_document(&page);
    assert_eq!(scripts(&page), Vec::<String>::new());
    assert_eq!(fetches(&page), Vec::<String>::new());
    // The run name's `<b>` reaches the page as text, not as an element.
    assert!(select(&doc, "img").is_empty() && select(&doc, "b").is_empty());
    let text: String = doc.root_element().text().collect();
    for wanted in ["rev", "missing", "id", "reason", "src/f"] {
        assert!(text.contains(&hostile(wanted)), "{wanted} is shown as text");
    }
    assert!(text.contains(name) && text.contains(&config));
}

#[test]
fn runs_under_different_configurations_are_never_joined_by_one_line() {
    let runs = Runs::new();
    runs.add("1", &run(1, Some(70.0), CONFIG_A));
    runs.add("2", &run(2, Some(72.0), CONFIG_A_REORDERED));
    runs.add("3", &run(3, Some(50.0), CONFIG_B));
    runs.add("4", &run(4, Some(52.0), CONFIG_B));
    runs.add("5", &run(5, Some(74.0), CONFIG_A));
    let page = runs.page();
    let doc = Html::parse_document(&page);
    let chart = score_chart(&doc);
    assert_eq!(polyline_lengths(chart), [2, 2]);
    assert_eq!(within(chart, "line.series-start").len(), 2);
    assert_eq!(within(chart, "circle").len(), 5);
    let band = select(&doc, "figure svg")
        .into_iter()
        .next()
        .unwrap_or_else(|| unreachable!("no band chart"));
    assert_eq!(polyline_lengths(band), [2, 2]);
    assert_eq!(within(band, "line.series-start").len(), 2);
    let text: String = doc.root_element().text().collect();
    assert!(
        text.contains("Series 3: 1 run starting 2026-01-05; configuration identical to series 1"),
        "{text}"
    );
}

#[test]
fn a_withheld_score_breaks_the_line_and_leaves_no_dot() {
    let runs = Runs::new();
    runs.add("1", &run(1, Some(70.0), CONFIG_A));
    runs.add("2", &run(2, None, CONFIG_A));
    runs.add("3", &run(3, Some(60.0), CONFIG_A));
    runs.add("4", &run(4, Some(65.0), CONFIG_A));
    let doc = Html::parse_document(&runs.page());
    let chart = score_chart(&doc);
    assert_eq!(polyline_lengths(chart), [2]);
    assert_eq!(within(chart, "circle").len(), 3);
    assert_eq!(within(chart, "line.series-start").len(), 0);
}

#[test]
fn runs_are_ordered_by_commit_time_across_offsets_then_name() {
    assert_eq!(unix_seconds("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        unix_seconds("2026-01-02T00:30:00+02:00"),
        unix_seconds("2026-01-01T22:30:00Z")
    );
    assert_eq!(unix_seconds("2026-01-01"), None);
    assert_eq!(unix_seconds("2026-13-01T00:00:00Z"), None);
    let runs = Runs::new();
    let mut early = run(1, Some(10.0), CONFIG_A);
    early["committed"] = json!("2026-01-02T00:30:00+02:00");
    let mut late = run(1, Some(20.0), CONFIG_A);
    late["committed"] = json!("2026-01-01T23:00:00Z");
    runs.add("a-late", &late);
    runs.add("b-early", &early);
    let doc = Html::parse_document(&runs.page());
    let first_row = select(&doc, "table")
        .into_iter()
        .next()
        .and_then(|table| within(table, "tbody tr").into_iter().next())
        .map(|row| row.text().collect::<String>())
        .unwrap_or_default();
    assert!(first_row.contains("a-late"), "newest first: {first_row}");
}

#[test]
fn metrics_are_read_by_id_in_their_origin_order_known_or_not() {
    let runs = Runs::new();
    let mut value = run(1, Some(80.0), CONFIG_A);
    value["metrics"] = json!([
        {"id": "self_test_share", "origin": "D12", "value": 3.0, "score": 100.0, "green": 5.0, "red": 25.0, "weight": 6},
        {"id": "large_files", "origin": "D4", "value": 1.0, "score": 100.0, "green": 15.0, "red": 70.0, "weight": 6}
    ]);
    runs.add("1", &value);
    let doc = Html::parse_document(&runs.page());
    let captions: Vec<String> = select(&doc, "figcaption code")
        .iter()
        .map(|c| c.text().collect())
        .collect();
    assert_eq!(captions, ["large_files", "self_test_share"]);
    let text: String = doc.root_element().text().collect();
    assert!(text.contains("not a metric this build knows"));
    assert!(text.contains("% of nonblank sized-file lines"));
}

#[test]
fn the_change_is_against_the_previous_run_of_the_same_series() {
    let runs = Runs::new();
    runs.add("1", &run(1, Some(70.0), CONFIG_A));
    let mut second = run(2, Some(75.5), CONFIG_A);
    second["metrics"][0]["value"] = json!(18.25);
    runs.add("2", &second);
    let text: String = Html::parse_document(&runs.page())
        .root_element()
        .text()
        .collect();
    assert!(text.contains("+5.5 since 2026-01-01"), "{text}");
    assert!(text.contains("\u{2212}1.75"), "{text}");
    runs.add("3", &run(3, Some(60.0), CONFIG_B));
    let text: String = Html::parse_document(&runs.page())
        .root_element()
        .text()
        .collect();
    assert!(text.contains("the first run of its series"), "{text}");
}

#[test]
fn the_file_pictures_are_bounded_however_many_files_a_run_sized() {
    let runs = Runs::new();
    let mut value = run(1, Some(80.0), CONFIG_A);
    let files: Vec<Value> = (0..500_u64)
        .map(|n| json!([format!("g{}/d/f{n}.rs", n % 3), 10 + n, 1 + n % 7, 2 * n]))
        .collect();
    value["files"] = json!(files);
    runs.add("1", &value);
    let doc = Html::parse_document(&runs.page());
    let svgs = select(&doc, "svg");
    let treemap = svgs
        .iter()
        .find(|s| {
            s.value()
                .attr("aria-label")
                .is_some_and(|l| l.contains(": treemap of"))
        })
        .unwrap_or_else(|| unreachable!("no treemap"));
    assert_eq!(within(*treemap, "rect").len(), 60 + 3);
    let scatter = svgs
        .iter()
        .find(|s| {
            s.value()
                .attr("aria-label")
                .is_some_and(|l| l.contains(": scatter plot of"))
        })
        .unwrap_or_else(|| unreachable!("no scatter"));
    assert_eq!(within(*scatter, "circle").len(), 300);
    let text: String = doc.root_element().text().collect();
    assert!(text.contains("998"), "a summed CCN is shown: {text}");
}

#[test]
fn every_text_pair_holds_4_5_to_1_and_every_mark_3_to_1_in_both_schemes() {
    for scheme in &SCHEMES {
        let colour = |key: &str| {
            scheme
                .colour(key)
                .unwrap_or_else(|| unreachable!("{} has no {key}", scheme.name))
        };
        for (ink, ground) in TEXT_PAIRS {
            let ratio = contrast(colour(ink), colour(ground));
            assert!(
                ratio >= 4.5,
                "{} {ink} on {ground}: {ratio:.2}",
                scheme.name
            );
        }
        for (mark, ground) in MARK_PAIRS {
            let ratio = contrast(colour(mark), colour(ground));
            assert!(
                ratio >= 3.0,
                "{} {mark} on {ground}: {ratio:.2}",
                scheme.name
            );
        }
    }
}

fn contrast(first: &str, second: &str) -> f64 {
    let luminance = |hex: &str| {
        let channel = |at: usize| {
            let byte = u8::from_str_radix(&hex[at..at + 2], 16)
                .unwrap_or_else(|e| unreachable!("{hex}: {e}"));
            let c = f64::from(byte) / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    };
    let (a, b) = (luminance(first), luminance(second));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn the_page_switches_scheme_with_the_reader_and_draws_from_the_palette() {
    let runs = Runs::new();
    runs.add("1", &run(1, Some(80.0), CONFIG_A));
    let page = runs.page();
    assert!(page.contains("@media (prefers-color-scheme:dark)"));
    for scheme in &SCHEMES {
        for (name, value) in scheme.colours {
            assert!(page.contains(&format!("--{name}:{value};")), "{name}");
        }
    }
}

#[test]
fn this_build_reads_the_format_it_writes() {
    assert!(READABLE_FORMATS.contains(&FORMAT));
}

#[test]
fn a_format_this_build_does_not_read_is_refused() {
    let runs = Runs::new();
    let mut value = run(1, Some(80.0), CONFIG_A);
    value["format"] = json!(2);
    runs.add("1", &value);
    let got = runs.render().err().unwrap_or_default();
    assert!(
        got.contains("format 2 is not one this build reads"),
        "{got}"
    );
    let mut value = run(1, Some(80.0), CONFIG_A);
    value
        .as_object_mut()
        .map(|o| o.remove("format"))
        .unwrap_or_default();
    runs.add("1", &value);
    let got = runs.render().err().unwrap_or_default();
    assert!(got.contains("format null is not one"), "{got}");
}

#[test]
fn more_runs_than_the_bound_are_refused() {
    let runs = Runs::new();
    for day in 1..=3 {
        runs.add(&day.to_string(), &run(day, Some(80.0), CONFIG_A));
    }
    let limits = |max_runs| Limits {
        max_runs,
        ..Limits::default()
    };
    let got = runs.render_with(limits(2)).err().unwrap_or_default();
    assert!(got.contains("holds more than 2 runs"), "{got}");
    assert!(runs.render_with(limits(3)).is_ok());
}

#[test]
fn a_measure_json_over_the_size_cap_is_refused() {
    let runs = Runs::new();
    let text = run(1, Some(80.0), CONFIG_A).to_string();
    runs.add_text("1", &text);
    let size = u64::try_from(text.len()).unwrap_or(u64::MAX);
    let limits = |max_measure_bytes| Limits {
        max_measure_bytes,
        ..Limits::default()
    };
    let got = runs.render_with(limits(size - 1)).err().unwrap_or_default();
    assert!(
        got.contains(&format!("larger than {} bytes", size - 1)),
        "{got}"
    );
    assert!(runs.render_with(limits(size)).is_ok());
}

#[test]
fn a_runs_directory_holding_anything_but_runs_is_refused() {
    let runs = Runs::new();
    assert!(
        runs.render()
            .err()
            .unwrap_or_default()
            .contains("holds no runs")
    );
    runs.add("1", &run(1, Some(80.0), CONFIG_A));
    std::fs::write(runs.path().join(".hidden"), "x").unwrap_or_else(|e| unreachable!("{e}"));
    assert!(runs.render().is_ok(), "a hidden entry is skipped");
    std::fs::write(runs.path().join("notes.txt"), "x").unwrap_or_else(|e| unreachable!("{e}"));
    assert!(
        runs.render()
            .err()
            .unwrap_or_default()
            .contains("is not a run directory")
    );
    std::fs::remove_file(runs.path().join("notes.txt")).unwrap_or_else(|e| unreachable!("{e}"));
    std::fs::create_dir(runs.path().join("empty")).unwrap_or_else(|e| unreachable!("{e}"));
    let got = runs.render().err().unwrap_or_default();
    assert!(got.contains("empty/measure.json"), "{got}");
}

#[test]
fn a_run_whose_fields_are_malformed_is_refused() {
    let runs = Runs::new();
    let mut value = run(1, Some(80.0), CONFIG_A);
    value["committed"] = json!("yesterday");
    runs.add("1", &value);
    let got = runs.render().err().unwrap_or_default();
    assert!(got.contains("is not an ISO 8601 time"), "{got}");
    let mut value = run(1, Some(80.0), CONFIG_A);
    value["metrics"][0]["red"] = json!(15.0);
    runs.add("1", &value);
    let got = runs.render().err().unwrap_or_default();
    assert!(got.contains("green and red are the same"), "{got}");
    runs.add_text("1", "{");
    assert!(runs.render().is_err());
}

#[test]
fn a_metric_id_recorded_twice_in_one_run_is_refused() {
    let runs = Runs::new();
    let mut value = run(1, Some(80.0), CONFIG_A);
    let row = value["metrics"][0].clone();
    value["metrics"] = json!([row.clone(), row]);
    runs.add("1", &value);
    let got = runs.render().err().unwrap_or_default();
    assert!(got.contains("metric large_files appears twice"), "{got}");
}

#[test]
fn a_measure_json_that_is_not_a_regular_file_is_refused() {
    let runs = Runs::new();
    std::fs::create_dir_all(runs.path().join("1/measure.json"))
        .unwrap_or_else(|e| unreachable!("mkdir: {e}"));
    let got = runs.render().err().unwrap_or_default();
    assert!(got.contains("is not a regular file"), "{got}");
}

/// A named pipe as `measure.json` is refused without opening it: opening one blocks until a
/// writer appears, so the binary runs under a deadline and is killed if it passes.
#[test]
fn a_measure_json_that_is_a_named_pipe_is_refused_without_blocking() {
    let runs = Runs::new();
    let dir = runs.path().join("1");
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| unreachable!("mkdir: {e}"));
    let made = Command::new("mkfifo")
        .arg(dir.join("measure.json"))
        .status()
        .unwrap_or_else(|e| unreachable!("mkfifo: {e}"));
    assert!(made.success(), "mkfifo failed");
    let out = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let mut child = Command::new(BIN)
        .arg("report")
        .arg("--runs")
        .arg(runs.path())
        .arg("--out")
        .arg(out.path().join("report.html"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| unreachable!("spawn: {e}"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .unwrap_or_else(|e| unreachable!("wait: {e}"))
        {
            break Some(status);
        }
        if std::time::Instant::now() > deadline {
            child.kill().unwrap_or_else(|e| unreachable!("kill: {e}"));
            child.wait().unwrap_or_else(|e| unreachable!("wait: {e}"));
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let done = child
        .wait_with_output()
        .unwrap_or_else(|e| unreachable!("output: {e}"));
    let stderr = String::from_utf8_lossy(&done.stderr);
    assert!(
        status.is_some_and(|s| !s.success()) && stderr.contains("is not a regular file"),
        "status {status:?}, stderr {stderr}"
    );
}

#[test]
fn a_series_of_one_run_says_one_run() {
    let runs = Runs::new();
    runs.add("1", &run(1, Some(80.0), CONFIG_A));
    let text: String = Html::parse_document(&runs.page())
        .root_element()
        .text()
        .collect();
    assert!(text.contains("Built from 1 run covering"), "{text}");
    assert!(text.contains("grouped into 1 series"), "{text}");
    assert!(text.contains("Series 1: 1 run starting"), "{text}");
}

#[test]
fn the_binary_writes_the_page_and_refuses_a_zero_bound() {
    let runs = Runs::new();
    runs.add("1", &run(1, Some(80.0), CONFIG_A));
    let out = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let file = out.path().join("report.html");
    let done = Command::new(BIN)
        .arg("report")
        .arg("--runs")
        .arg(runs.path())
        .arg("--out")
        .arg(&file)
        .output()
        .unwrap_or_else(|e| unreachable!("run: {e}"));
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let page = std::fs::read_to_string(&file).unwrap_or_else(|e| unreachable!("{e}"));
    assert!(page.starts_with("<!doctype html>"));
    let refused = Command::new(BIN)
        .args(["report", "--max-runs", "0", "--out"])
        .arg(&file)
        .arg("--runs")
        .arg(runs.path())
        .output()
        .unwrap_or_else(|e| unreachable!("run: {e}"));
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        !refused.status.success() && stderr.contains("invalid value '0' for '--max-runs"),
        "{stderr}"
    );
}

#[test]
fn the_sections_come_in_the_documented_order() {
    let runs = Runs::new();
    runs.add("1", &run(1, Some(80.0), CONFIG_A));
    let doc = Html::parse_document(&runs.page());
    let headings: Vec<String> = select(&doc, "h2")
        .iter()
        .map(|h| h.text().collect())
        .collect();
    assert_eq!(
        headings,
        [
            "Score history",
            "Metric trends against their bounds",
            "Metrics in the newest run",
            "Files by size and churn",
            "Size against churn",
            "Biggest and most-changed files",
            "Series",
        ]
    );
}

/// The cells of every body row of `table`, each cell's text trimmed.
fn rows_of(table: ElementRef<'_>) -> Vec<Vec<String>> {
    within(table, "tbody tr")
        .iter()
        .map(|row| {
            within(*row, "td")
                .iter()
                .map(|cell| cell.text().collect::<String>().trim().to_owned())
                .collect()
        })
        .collect()
}

#[test]
fn every_metric_chart_is_followed_by_a_table_of_its_values_and_bounds() {
    let runs = Runs::new();
    let mut first = run(1, Some(80.0), CONFIG_A);
    first["metrics"][0]["green"] = json!(10.0);
    first["metrics"][0]["red"] = json!(30.0);
    runs.add("one", &first);
    runs.add("two", &run(2, Some(85.0), CONFIG_B));
    let mut without = run(3, Some(85.0), CONFIG_B);
    without["metrics"] = json!([]);
    runs.add("three", &without);
    let doc = Html::parse_document(&runs.page());
    let figures = select(&doc, ".panels figure");
    assert_eq!(figures.len(), 1);
    for figure in figures {
        let svg = within(figure, "svg");
        let tables = within(figure, "table");
        assert_eq!((svg.len(), tables.len()), (1, 1));
        assert_eq!(
            rows_of(tables[0]),
            [
                ["2026-01-03", "three", "absent from this run", "", ""],
                ["2026-01-02", "two", "20", "15", "70"],
                ["2026-01-01", "one", "20", "10", "30"],
            ]
        );
    }
}

/// The vertical positions of a metric panel's points, read from the page.
fn band_points(page: &str) -> Vec<String> {
    let doc = Html::parse_document(page);
    select(&doc, ".panels figure svg circle")
        .iter()
        .filter_map(|c| c.value().attr("cy").map(str::to_owned))
        .collect()
}

#[test]
fn a_reading_midway_between_any_finite_bounds_is_drawn_midway_between_the_rules() {
    for (green, red) in [
        (10.0, 30.0),
        (-9e306, 9e306),
        (-1.7e308, 1.7e308),
        (1.7e308, -1.7e308),
    ] {
        let runs = Runs::new();
        let mut value = run(1, Some(80.0), CONFIG_A);
        value["metrics"][0]["green"] = json!(green);
        value["metrics"][0]["red"] = json!(red);
        value["metrics"][0]["value"] = json!(f64::midpoint(green, red));
        runs.add("1", &value);
        // The red rule is at 26 and the green at 74.
        assert_eq!(
            band_points(&runs.page()),
            ["50.0"],
            "green {green}, red {red}"
        );
    }
}

/// The colour property `declarations` give `property`, when it names one of the palette's.
fn palette_var(declarations: &str, property: &str) -> Option<String> {
    declarations.split(';').find_map(|d| {
        d.trim()
            .strip_prefix(property)?
            .strip_prefix(":var(--")?
            .strip_suffix(')')
            .map(str::to_owned)
    })
}

/// The declarations of the rule in `css` whose selector list holds `selector` exactly.
fn rule<'a>(css: &'a str, selector: &str) -> Option<&'a str> {
    css.split('}').find_map(|chunk| {
        let (selectors, declarations) = chunk.rsplit_once('{')?;
        selectors
            .split(',')
            .any(|s| s.trim() == selector)
            .then_some(declarations)
    })
}

#[test]
fn every_chart_mark_draws_in_a_colour_held_to_3_to_1_on_the_page() {
    let runs = Runs::new();
    runs.add("1", &run(1, Some(70.0), CONFIG_A));
    runs.add("2", &run(2, Some(72.0), CONFIG_A));
    runs.add("3", &run(3, Some(50.0), CONFIG_B));
    let page = runs.page();
    let doc = Html::parse_document(&page);
    let css: String = select(&doc, "style")
        .iter()
        .flat_map(ElementRef::text)
        .collect();
    let mut checked = 0;
    for mark in select(&doc, "svg line, svg polyline, svg circle, svg rect") {
        let element = mark.value();
        let (selector, property) = if element.name() == "rect" {
            (".cell rect".to_owned(), "stroke")
        } else {
            let class = element
                .attr("class")
                .unwrap_or_else(|| unreachable!("a {} with no class", element.name()));
            let property = if element.name() == "circle" {
                "fill"
            } else {
                "stroke"
            };
            (format!(".{class}"), property)
        };
        let colour = rule(&css, &selector)
            .and_then(|declarations| palette_var(declarations, property))
            .unwrap_or_else(|| unreachable!("{selector} sets no palette {property}"));
        assert!(
            MARK_PAIRS.contains(&(colour.as_str(), "surface")),
            "{selector} draws in {colour}, which no mark pair holds to 3:1 on the page"
        );
        checked += 1;
    }
    assert!(checked > 10, "only {checked} marks");
}

#[test]
fn every_chart_description_leads_with_the_dates_it_covers() {
    let runs = Runs::new();
    // Ordered by instant, the run dated 2026-01-02 in its own offset falls between two dated
    // 2026-01-01, so neither the first nor the last run holds the latest date.
    let at = |when: &str, score: f64| {
        let mut value = run(1, Some(score), CONFIG_A);
        value["committed"] = json!(when);
        value
    };
    runs.add("1", &at("2026-01-01T22:00:00Z", 70.0));
    runs.add("2", &at("2026-01-02T00:30:00+02:00", 71.0));
    runs.add("3", &at("2026-01-01T23:00:00Z", 72.0));
    let doc = Html::parse_document(&runs.page());
    let labels: Vec<String> = select(&doc, "svg")
        .iter()
        .filter_map(|s| s.value().attr("aria-label").map(str::to_owned))
        .collect();
    assert_eq!(labels.len(), 4, "{labels:?}");
    let lede: String = select(&doc, "p.lede")
        .iter()
        .flat_map(ElementRef::text)
        .collect();
    assert!(
        lede.contains("covering commits dated 2026-01-01 through 2026-01-02"),
        "{lede}"
    );
    for label in &labels {
        assert!(
            label.starts_with("Commits dated 2026-01-01 to 2026-01-02: ")
                || label.starts_with(
                    "Files at the commit dated 2026-01-01, commits counted over the 90 days \
                     up to and including it: "
                ),
            "{label}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_run_directory_whose_name_is_not_utf8_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let runs = Runs::new();
    runs.add("same", &run(1, Some(80.0), CONFIG_A));
    let dir = runs.path().join(std::ffi::OsStr::from_bytes(b"same-\xff"));
    std::fs::create_dir(&dir).unwrap_or_else(|e| unreachable!("mkdir: {e}"));
    std::fs::write(
        dir.join("measure.json"),
        run(1, Some(80.0), CONFIG_A).to_string(),
    )
    .unwrap_or_else(|e| unreachable!("{e}"));
    let got = runs.render().err().unwrap_or_default();
    assert!(got.contains("is not a UTF-8 name"), "{got}");
}

#[cfg(unix)]
#[test]
fn a_measure_json_that_is_a_link_is_refused() {
    let runs = Runs::new();
    let elsewhere = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let target = elsewhere.path().join("measure.json");
    std::fs::write(&target, run(1, Some(80.0), CONFIG_A).to_string())
        .unwrap_or_else(|e| unreachable!("{e}"));
    let dir = runs.path().join("1");
    std::fs::create_dir(&dir).unwrap_or_else(|e| unreachable!("mkdir: {e}"));
    std::os::unix::fs::symlink(&target, dir.join("measure.json"))
        .unwrap_or_else(|e| unreachable!("symlink: {e}"));
    let got = runs.render().err().unwrap_or_default();
    assert!(got.contains("is not a regular file"), "{got}");
}

#[test]
fn every_bound_is_read_and_shown_exactly_however_small_or_close() {
    let close = f64::from_bits(0.03_f64.to_bits() + 1);
    for (green, red, shown) in [
        (-0.0001, 0.0001, ["\u{2212}0.0001", "0.0001"]),
        (0.03, close, ["0.03", "0.030000000000000002"]),
        (-9e306, 9e306, ["\u{2212}9e306", "9e306"]),
    ] {
        let runs = Runs::new();
        let mut value = run(1, Some(80.0), CONFIG_A);
        value["metrics"][0]["green"] = json!(green);
        value["metrics"][0]["red"] = json!(red);
        value["metrics"][0]["value"] = json!(0.0);
        runs.add("1", &value);
        let page = runs
            .render()
            .unwrap_or_else(|e| unreachable!("green {green}, red {red}: {e}"));
        let doc = Html::parse_document(&page);
        let table = select(&doc, ".panels figure table")
            .into_iter()
            .next()
            .unwrap_or_else(|| unreachable!("no metric table"));
        assert_eq!(
            rows_of(table),
            [["2026-01-01", "1", "0", shown[0], shown[1]]],
            "green {green}, red {red}"
        );
        let tooltip: String = select(&doc, ".panels figure svg circle title")
            .iter()
            .flat_map(ElementRef::text)
            .collect();
        assert!(
            tooltip.ends_with(&format!("(green {}, red {})", shown[0], shown[1])),
            "{tooltip}"
        );
    }
}

/// Each treemap rectangle's nonblank lines, read from its tooltip, and its drawn area.
fn treemap_cells(page: &str) -> Vec<(f64, f64)> {
    let doc = Html::parse_document(page);
    select(&doc, "svg g.cell")
        .iter()
        .map(|cell| {
            let title: String = within(*cell, "title")
                .iter()
                .flat_map(ElementRef::text)
                .collect();
            let lines = title
                .split_once(": ")
                .and_then(|(_, rest)| rest.split_once(" nonblank lines"))
                .map(|(n, _)| n.replace(',', ""))
                .and_then(|n| n.parse::<f64>().ok())
                .unwrap_or_else(|| unreachable!("no lines in {title}"));
            let rect = within(*cell, "rect")
                .into_iter()
                .next()
                .unwrap_or_else(|| unreachable!("no rect in {title}"));
            let size = |name: &str| {
                rect.value()
                    .attr(name)
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or_else(|| unreachable!("{title}: no {name}"))
            };
            (lines, size("width") * size("height"))
        })
        .collect()
}

#[test]
fn a_treemap_rectangle_s_area_follows_its_lines_in_every_box() {
    let runs = Runs::new();
    let mut value = run(1, Some(80.0), CONFIG_A);
    value["files"] = json!([
        ["a/big.rs", 100_000, 3],
        ["a/little.rs", 7, 1],
        ["b/other.rs", 12, 1],
        ["c/big.rs", 1_000, 2],
        ["d/x/one.rs", 400, 1],
        ["d/x/two.rs", 300, 0],
    ]);
    runs.add("1", &value);
    let cells = treemap_cells(&runs.page());
    assert_eq!(cells.len(), 6);
    let per_line: Vec<f64> = cells.iter().map(|(lines, area)| area / lines).collect();
    let (low, high) = per_line
        .iter()
        .fold((f64::INFINITY, 0.0_f64), |(lo, hi), &r| {
            (lo.min(r), hi.max(r))
        });
    // Within the rounding of three decimals on the thinnest rectangle.
    assert!(
        high / low < 1.05,
        "area per line from {low} to {high}: {cells:?}"
    );
}
