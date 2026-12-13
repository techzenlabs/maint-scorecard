//! One commit's measurement: every enabled metric's reading, its score and the weighted score.

use std::collections::BTreeMap;
use std::path::Path;

use serde::ser::SerializeSeq;
use serde::{Serialize, Serializer};

use crate::clones;
use crate::config::{Band, Config, FILE_NAME};
use crate::disk::Disk;
use crate::error::Refusal;
use crate::git;
use crate::history::History;
use crate::lizard::{self, Function, Lizard};
use crate::metric::Metric;
use crate::outside::{self, OrphanParts};
use crate::readings::{self, Facts, Inputs, Reading};
use crate::tree::Tree;

/// The record `measure` writes as `measure.json`. Its `format` changes when a field's meaning
/// does, so a reader of stored runs can tell which it holds.
#[derive(Debug, Serialize)]
pub struct Measurement {
    pub format: u32,
    pub tool: Tool,
    /// Each external program a metric read, by name, with the version it printed.
    pub external_tools: BTreeMap<&'static str, String>,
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
    /// What `orphans` was summed from, when it was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orphan_parts: Option<OrphanParts>,
    /// Numbers published beside the score because a ratio can improve while the pile grows.
    pub absolute: Absolute,
    /// How many exact-token clone groups the `token_clones` reading found; none when that
    /// metric is disabled or has no reading.
    pub token_clone_groups: Option<u64>,
    /// The hotspots' paths, sorted; empty when lizard did not read the tree.
    pub hotspot_files: Vec<String>,
    /// Per sized file, `[path, nonblank lines, commits in the window, summed complexity]`: what a
    /// report draws. The fourth element is there only when lizard read the tree.
    pub files: Vec<FileFacts>,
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

/// One sized file's facts, written as an array of three or four elements.
#[derive(Debug, PartialEq, Eq)]
pub struct FileFacts {
    pub path: String,
    pub lines: u64,
    pub commits: u64,
    /// The cyclomatic complexity of the file's functions summed; none when lizard did not run.
    pub ccn: Option<u64>,
}

impl Serialize for FileFacts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(if self.ccn.is_some() { 4 } else { 3 }))?;
        seq.serialize_element(&self.path)?;
        seq.serialize_element(&self.lines)?;
        seq.serialize_element(&self.commits)?;
        if let Some(ccn) = self.ccn {
            seq.serialize_element(&ccn)?;
        }
        seq.end()
    }
}

#[derive(Debug, Serialize)]
pub struct Absolute {
    pub non_product_code_lines: u64,
    pub product_lines: u64,
    pub markdown_words_all: u64,
}

pub const FORMAT: u32 = 1;

/// The largest configuration file read, in bytes.
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Measure `rev` in `repo`, which may be any directory inside the work tree.
///
/// `config` is a file on disk, if one was named; without one the commit's own
/// `maint-scorecard.toml` is read, and without that every default. The configuration is read
/// before the tree, so its `max_tree_bytes` bounds the tree read.
///
/// # Errors
///
/// Refuses a path outside a repository, a `rev` that names no commit, a configuration that is
/// not UTF-8 or not valid, and what [`Tree::read`] and [`History::read`] refuse.
pub fn measure(repo: &Path, rev: &str, config: Option<&Path>) -> Result<Measurement, Refusal> {
    let root = git::root(repo)?;
    let sha = git::resolve(&root, rev)?;
    let config = match config {
        Some(path) => load(path)?,
        None => committed_config(&root, &sha)?,
    };
    let tree = Tree::read(&root, &sha, config.thresholds().max_tree_bytes)?;
    let history = History::read(&root, &tree, config.thresholds().history_days)?;
    measure_tree(&tree, &history, &config, &Disk::new(&root, &tree))
}

fn load(path: &Path) -> Result<Config, Refusal> {
    let shown = path.display().to_string();
    let bytes = std::fs::read(path).map_err(|source| Refusal::Io {
        path: shown.clone(),
        source,
    })?;
    parse(bytes, &shown)
}

fn committed_config(root: &Path, sha: &str) -> Result<Config, Refusal> {
    match git::root_file(root, sha, FILE_NAME, MAX_CONFIG_BYTES)? {
        Some(bytes) => parse(bytes, &format!("{sha}:{FILE_NAME}")),
        None => Ok(Config::default()),
    }
}

/// A configuration file must be UTF-8 as written: the tree's lossy reading would let an invalid
/// byte in a comment pass.
fn parse(bytes: Vec<u8>, origin: &str) -> Result<Config, Refusal> {
    let text = String::from_utf8(bytes).map_err(|error| Refusal::Config {
        origin: origin.to_owned(),
        message: format!("is not UTF-8: {error}"),
    })?;
    Config::parse(&text, origin)
}

/// Measure an already-read tree and history under `config`; `disk` is where the tree came from,
/// or [`Disk::none`] for a tree built in memory.
///
/// # Errors
///
/// Refuses what a metric's reading refuses, and a configuration that cannot be recorded as TOML.
pub fn measure_tree(
    tree: &Tree,
    history: &History,
    config: &Config,
    disk: &Disk<'_>,
) -> Result<Measurement, Refusal> {
    let facts = Facts::gather(tree, config, history);
    let lizard = Lizard::default();
    let inputs = Inputs {
        tree,
        history,
        config,
        facts: &facts,
        disk,
        lizard: &lizard,
    };
    let Read {
        rows,
        token_clone_groups,
        orphan_parts,
    } = read(&inputs)?;
    let (weight_measured, weight_enabled, partial_score) = weigh(&rows);
    let missing: Vec<&'static str> = rows
        .iter()
        .filter(|row| row.score.is_none())
        .map(|row| row.id)
        .collect();
    let functions = lizard.functions();
    Ok(Measurement {
        format: FORMAT,
        tool: Tool {
            name: env!("CARGO_PKG_NAME"),
            version: env!("CARGO_PKG_VERSION"),
        },
        external_tools: lizard
            .version()
            .map(|version| ("lizard", version.to_owned()))
            .into_iter()
            .collect(),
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
        orphan_parts,
        absolute: absolute(tree, config),
        token_clone_groups,
        hotspot_files: functions
            .map(|f| readings::hotspot_files(tree, config, &facts, f))
            .unwrap_or_default(),
        files: file_facts(&facts, functions),
        config: config.to_toml()?,
    })
}

/// Every enabled metric's row, with what two of the readings found beside their rows.
struct Read {
    /// In report order.
    rows: Vec<Row>,
    /// The token-clone group count, when that metric was read.
    token_clone_groups: Option<u64>,
    /// What `orphans` was summed from, when it was read.
    orphan_parts: Option<OrphanParts>,
}

fn read(inputs: &Inputs<'_>) -> Result<Read, Refusal> {
    let Inputs { tree, config, .. } = *inputs;
    let mut rows = Vec::new();
    let mut groups = None;
    let mut orphan_parts = None;
    for metric in Metric::ALL.into_iter().filter(|m| config.enabled(*m, tree)) {
        let reading = match metric {
            Metric::TokenClones => {
                let (reading, found) = clones::reading(tree, config)?;
                groups = found;
                reading
            }
            Metric::Orphans => {
                let (reading, parts) = outside::orphans(inputs)?;
                orphan_parts = parts;
                reading
            }
            _ => readings::read(metric, inputs)?,
        };
        rows.push(row(metric, config.band(metric), reading));
    }
    Ok(Read {
        rows,
        token_clone_groups: groups,
        orphan_parts,
    })
}

/// The measured weight, the enabled weight, and the weighted mean of the measured scores.
fn weigh(rows: &[Row]) -> (u32, u32, Option<f64>) {
    let measured: Vec<&Row> = rows.iter().filter(|row| row.score.is_some()).collect();
    let weight_measured = measured
        .iter()
        .fold(0_u32, |sum, row| sum.saturating_add(row.weight));
    let weight_enabled = rows
        .iter()
        .fold(0_u32, |sum, row| sum.saturating_add(row.weight));
    let weighted: f64 = measured
        .iter()
        .filter_map(|row| row.score.map(|s| s * f64::from(row.weight)))
        .sum();
    let partial_score =
        (weight_measured > 0).then(|| round(weighted / f64::from(weight_measured), 1));
    (weight_measured, weight_enabled, partial_score)
}

/// Each sized file's facts; its summed complexity only when lizard read the tree.
fn file_facts(facts: &Facts, functions: Option<&[Function]>) -> Vec<FileFacts> {
    let ccn = functions.map(lizard::ccn_by_path);
    facts
        .sizes
        .iter()
        .map(|(path, &lines)| FileFacts {
            path: path.clone(),
            lines,
            commits: facts.touches.get(path).copied().unwrap_or(0),
            ccn: ccn
                .as_ref()
                .map(|sums| sums.get(path.as_str()).copied().unwrap_or(0)),
        })
        .collect()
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
    let paths = config.paths();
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
