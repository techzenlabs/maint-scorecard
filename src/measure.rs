//! One commit's measurement: every enabled metric's reading, its score and the weighted score.

use std::path::Path;

use serde::Serialize;

use crate::config::{Band, Config, FILE_NAME};
use crate::error::Refusal;
use crate::history::History;
use crate::metric::Metric;
use crate::readings::{self, Facts, Reading};
use crate::tree::Tree;

/// The record `measure` writes as `measure.json`. Its `format` changes when a field's meaning
/// does, so a reader of stored runs can tell which it holds.
#[derive(Debug, Serialize)]
pub struct Measurement {
    pub format: u32,
    pub tool: Tool,
    pub rev: String,
    pub committed: String,
    pub history_days: u32,
    /// The weighted mean of the metrics' scores, 0 to 100; none when an enabled metric has no
    /// reading, because a missing metric's weight is never spread over the rest.
    pub score: Option<f64>,
    /// The weighted mean over the metrics that were read.
    pub partial_score: Option<f64>,
    pub weight_measured: u32,
    pub weight_enabled: u32,
    pub missing: Vec<&'static str>,
    pub metrics: Vec<Row>,
    /// Numbers published beside the score because a ratio can improve while the pile grows.
    pub absolute: Absolute,
    /// Per sized file, `[nonblank lines, commits in the window]`: what a report draws.
    pub files: Vec<(String, u64, u64)>,
    /// The configuration the run measured under, resolved, as TOML.
    pub config: String,
}

#[derive(Debug, Serialize)]
pub struct Tool {
    pub name: &'static str,
    pub version: &'static str,
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub id: &'static str,
    pub origin: &'static str,
    pub value: Option<f64>,
    pub numerator: Option<u64>,
    pub denominator: Option<u64>,
    pub score: Option<f64>,
    pub green: f64,
    pub red: f64,
    pub weight: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Absolute {
    pub non_product_code_lines: u64,
    pub product_lines: u64,
    pub markdown_words_all: u64,
}

pub const FORMAT: u32 = 1;

/// Measure `rev` in `repo`. `config` is a file on disk, if one was named; without one the
/// commit's own `maint-scorecard.toml` is read, and without that every default. The tree-size
/// bound comes from the file on disk when there is one, and is the default otherwise, since a
/// configuration inside the tree cannot bound the read that finds it.
///
/// # Errors
///
/// Refuses what [`Tree::read`], [`History::read`] and [`Config::parse`] refuse.
pub fn measure(repo: &Path, rev: &str, config: Option<&Path>) -> Result<Measurement, Refusal> {
    let disk = config.map(load).transpose()?;
    let bound = disk
        .as_ref()
        .unwrap_or(&Config::default())
        .thresholds
        .max_tree_bytes;
    let tree = Tree::read(repo, rev, bound)?;
    let config = match disk {
        Some(config) => config,
        None => from_tree(&tree)?,
    };
    let history = History::read(repo, &tree, config.thresholds.history_days)?;
    measure_tree(&tree, &history, &config)
}

fn load(path: &Path) -> Result<Config, Refusal> {
    let shown = path.display().to_string();
    let text = std::fs::read_to_string(path).map_err(|source| Refusal::Io {
        path: shown.clone(),
        source,
    })?;
    Config::parse(&text, &shown)
}

fn from_tree(tree: &Tree) -> Result<Config, Refusal> {
    if !tree.contains(FILE_NAME) {
        return Ok(Config::default());
    }
    Config::parse(tree.text(FILE_NAME), &format!("{}:{FILE_NAME}", tree.sha))
}

/// Measure an already-read tree and history under `config`.
///
/// # Errors
///
/// Refuses only when the resolved configuration cannot be recorded as TOML.
pub fn measure_tree(
    tree: &Tree,
    history: &History,
    config: &Config,
) -> Result<Measurement, Refusal> {
    let facts = Facts::gather(tree, config, history);
    let mut rows = Vec::new();
    for metric in Metric::ALL.into_iter().filter(|m| config.enabled(*m)) {
        rows.push(row(
            metric,
            config.band(metric),
            readings::read(metric, tree, config, history, &facts),
        ));
    }
    let measured: Vec<&Row> = rows.iter().filter(|row| row.score.is_some()).collect();
    let weight_measured = measured.iter().map(|row| row.weight).sum();
    let weight_enabled = rows.iter().map(|row| row.weight).sum();
    let weighted: f64 = measured
        .iter()
        .filter_map(|row| row.score.map(|s| s * f64::from(row.weight)))
        .sum();
    let partial_score =
        (weight_measured > 0).then(|| round(weighted / f64::from(weight_measured), 1));
    let missing: Vec<&'static str> = rows
        .iter()
        .filter(|row| row.score.is_none())
        .map(|row| row.id)
        .collect();
    let files = facts
        .sizes
        .iter()
        .map(|(path, &lines)| {
            (
                path.clone(),
                lines,
                facts.touches.get(path).copied().unwrap_or(0),
            )
        })
        .collect();
    Ok(Measurement {
        format: FORMAT,
        tool: Tool {
            name: env!("CARGO_PKG_NAME"),
            version: env!("CARGO_PKG_VERSION"),
        },
        rev: tree.sha.clone(),
        committed: tree.committed.clone(),
        history_days: history.days,
        score: if missing.is_empty() {
            partial_score
        } else {
            None
        },
        partial_score,
        weight_measured,
        weight_enabled,
        missing,
        metrics: rows,
        absolute: absolute(tree, config),
        files,
        config: config.to_toml()?,
    })
}

fn row(metric: Metric, band: Band, reading: Reading) -> Row {
    let (value, numerator, denominator, reason) = match reading {
        Reading::Value {
            value,
            numerator,
            denominator,
        } => (Some(value), Some(numerator), denominator, None),
        Reading::Missing { reason } => (None, None, None, Some(reason)),
    };
    Row {
        id: metric.id(),
        origin: metric.origin(),
        value: value.map(|v| round(v, 3)),
        numerator,
        denominator,
        score: value.map(|v| band_score(band, v)),
        green: band.green,
        red: band.red,
        weight: band.weight,
        reason,
    }
}

/// `100 × clamp((red − value) / (red − green), 0, 1)`, to one decimal place.
#[must_use]
pub fn band_score(band: Band, value: f64) -> f64 {
    round(
        100.0 * ((band.red - value) / (band.red - band.green)).clamp(0.0, 1.0),
        1,
    )
}

fn round(value: f64, places: i32) -> f64 {
    let scale = 10_f64.powi(places);
    (value * scale).round() / scale
}

fn absolute(tree: &Tree, config: &Config) -> Absolute {
    let paths = &config.paths;
    let non_product_code_lines = tree
        .files()
        .filter(|p| {
            paths.code.is_match(p) && !paths.product.is_match(p) && !paths.exclude.is_match(p)
        })
        .map(|p| tree.nonblank(p))
        .sum();
    Absolute {
        non_product_code_lines,
        product_lines: readings::product_lines(tree, config),
        markdown_words_all: readings::words(
            tree,
            tree.files().filter(|p| readings::has_extension(p, "md")),
        ),
    }
}
