//! The stored runs a report reads: one directory per run under the runs directory, each holding
//! the `measure.json` that `measure` wrote.
//!
//! Every read is bounded: the directory may hold at most a configured number of runs, and each
//! `measure.json` at most a configured number of bytes, so a report over a directory it was
//! not meant for refuses rather than spends without limit. One file is in memory at a time, and
//! of the runs read so far only the newest keeps its `files` list, the one the page draws.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;

use serde::Deserialize;

use crate::error::Refusal;

/// The `format` values of `measure.json` this build reads.
pub const READABLE_FORMATS: [u32; 1] = [1];

/// The file each run directory holds.
pub const MEASURE_FILE: &str = "measure.json";

/// The bounds on what a report reads.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The most run directories the runs directory may hold.
    pub max_runs: u32,
    /// The largest `measure.json`, in bytes, a report reads.
    pub max_measure_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_runs: 1000,
            max_measure_bytes: 32 * 1024 * 1024,
        }
    }
}

/// One metric's row in a stored run, read by its id whatever metrics this build knows.
#[derive(Clone, Debug, Deserialize)]
pub struct MetricRow {
    pub id: String,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub score: Option<f64>,
    pub green: f64,
    pub red: f64,
    pub weight: u32,
    #[serde(default)]
    pub reason: Option<String>,
}

/// One sized file: its nonblank lines, its commits in the history window and, when the run
/// recorded it, its summed cyclomatic complexity.
#[derive(Clone, Debug, PartialEq)]
pub struct FileRow {
    pub path: String,
    pub lines: u64,
    pub commits: u64,
    pub ccn: Option<f64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredFile {
    Four(String, u64, u64, f64),
    Three(String, u64, u64),
}

/// The one field read before the rest, so a format this build does not know is refused before
/// its other fields are judged. Every other field is skipped unbuilt.
#[derive(Deserialize)]
struct Tagged {
    #[serde(default)]
    format: serde_json::Value,
}

#[derive(Deserialize)]
struct Stored {
    rev: String,
    committed: String,
    history_days: u32,
    #[serde(default)]
    score: Option<f64>,
    #[serde(default)]
    partial_score: Option<f64>,
    #[serde(default)]
    missing: Vec<String>,
    metrics: Vec<MetricRow>,
    #[serde(default)]
    files: Vec<StoredFile>,
    config: String,
}

/// A stored run, placed in its series.
#[derive(Clone, Debug)]
pub struct Run {
    /// The run directory's name.
    pub name: String,
    pub rev: String,
    pub committed: String,
    /// The commit time as Unix seconds, which orders the runs.
    pub when: i64,
    /// The history window, in days before the commit, that the files' commit counts cover.
    pub history_days: u32,
    pub score: Option<f64>,
    pub partial_score: Option<f64>,
    pub missing: Vec<String>,
    pub metrics: Vec<MetricRow>,
    pub files: Vec<FileRow>,
    /// The configuration the run measured under, as recorded.
    pub config_text: String,
    pub config: toml::Table,
    /// The run's series: a stretch of consecutive runs under one configuration, from 0.
    pub series: usize,
    /// Which distinct configuration the run measured under, numbered by first appearance from 0.
    pub configuration: usize,
}

impl Run {
    #[must_use]
    pub fn metric(&self, id: &str) -> Option<&MetricRow> {
        self.metrics.iter().find(|row| row.id == id)
    }

    /// The key runs are ordered by: commit time, then directory name.
    fn order(&self) -> (i64, &str) {
        (self.when, &self.name)
    }

    /// The commit's day, `YYYY-MM-DD`.
    #[must_use]
    pub fn date(&self) -> &str {
        self.committed.get(..10).unwrap_or(&self.committed)
    }

    /// The large-file threshold the run measured under, when its configuration records one.
    #[must_use]
    pub fn large_file_lines(&self) -> Option<i64> {
        self.config
            .get("thresholds")
            .and_then(|t| t.get("large_file_lines"))
            .and_then(toml::Value::as_integer)
    }
}

fn refuse(path: &Path, message: impl Into<String>) -> Refusal {
    Refusal::Runs {
        path: path.display().to_string(),
        message: message.into(),
    }
}

/// Read every run under `dir`, oldest commit first (then by directory name), each placed in its
/// series. A name starting with `.` is skipped; every other entry must be a directory with a
/// UTF-8 name holding a `measure.json`.
///
/// # Errors
///
/// Refuses a directory that cannot be listed, holds no runs or more than `limits.max_runs`, an
/// entry that is not a run directory or whose name is not UTF-8, and any run [`read_run`]
/// refuses.
pub fn load(dir: &Path, limits: Limits) -> Result<Vec<Run>, Refusal> {
    let entries = std::fs::read_dir(dir).map_err(|source| Refusal::Io {
        path: dir.display().to_string(),
        source,
    })?;
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| Refusal::Io {
            path: dir.display().to_string(),
            source,
        })?;
        let raw = entry.file_name();
        if raw.as_encoded_bytes().first() == Some(&b'.') {
            continue;
        }
        // A lossy conversion could give two directories one name, and the name orders runs.
        let Ok(name) = raw.into_string() else {
            return Err(refuse(&entry.path(), "is not a UTF-8 name"));
        };
        if found.len() >= usize::try_from(limits.max_runs).unwrap_or(usize::MAX) {
            return Err(refuse(
                dir,
                format!("holds more than {} runs, the bound", limits.max_runs),
            ));
        }
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_dir {
            return Err(refuse(
                &entry.path(),
                "is not a run directory; the runs directory holds one directory per run",
            ));
        }
        found.push((name, entry.path()));
    }
    if found.is_empty() {
        return Err(refuse(dir, "holds no runs"));
    }
    let mut runs: Vec<Run> = Vec::with_capacity(found.len());
    for (name, path) in found {
        let mut run = read_run(&path, name, limits.max_measure_bytes)?;
        // Only the newest run's files are drawn, so at most one run's list is kept.
        match runs.iter_mut().max_by(|a, b| a.order().cmp(&b.order())) {
            Some(newest) if newest.order() < run.order() => newest.files = Vec::new(),
            Some(_) => run.files = Vec::new(),
            None => {}
        }
        runs.push(run);
    }
    runs.sort_by(|a, b| a.order().cmp(&b.order()));
    place_in_series(&mut runs);
    Ok(runs)
}

/// Read one run directory's `measure.json`.
///
/// # Errors
///
/// Refuses a missing, oversized or non-regular file (a link included), JSON that does not
/// parse, a `format` this build does not read, a malformed field, a duplicated metric id and a
/// band with no width.
pub fn read_run(dir: &Path, name: String, max_bytes: u64) -> Result<Run, Refusal> {
    let path = dir.join(MEASURE_FILE);
    let bytes = read_capped(&path, max_bytes)?;
    let tagged: Tagged =
        serde_json::from_slice(&bytes).map_err(|e| refuse(&path, e.to_string()))?;
    check_format(&path, &tagged.format)?;
    let stored: Stored =
        serde_json::from_slice(&bytes).map_err(|e| refuse(&path, e.to_string()))?;
    let when = unix_seconds(&stored.committed).ok_or_else(|| {
        refuse(
            &path,
            format!(
                "committed {:?} is not an ISO 8601 time with an offset",
                stored.committed
            ),
        )
    })?;
    check_metrics(&path, &stored.metrics)?;
    let config: toml::Table = stored
        .config
        .parse()
        .map_err(|e: toml::de::Error| refuse(&path, format!("config: {e}")))?;
    Ok(Run {
        name,
        rev: stored.rev,
        committed: stored.committed,
        when,
        history_days: stored.history_days,
        score: stored.score,
        partial_score: stored.partial_score,
        missing: stored.missing,
        metrics: stored.metrics,
        files: stored.files.into_iter().map(FileRow::from).collect(),
        config_text: stored.config,
        config,
        series: 0,
        configuration: 0,
    })
}

impl From<StoredFile> for FileRow {
    fn from(file: StoredFile) -> Self {
        match file {
            StoredFile::Three(path, lines, commits) => Self {
                path,
                lines,
                commits,
                ccn: None,
            },
            StoredFile::Four(path, lines, commits, ccn) => Self {
                path,
                lines,
                commits,
                ccn: Some(ccn),
            },
        }
    }
}

fn read_capped(path: &Path, max_bytes: u64) -> Result<Vec<u8>, Refusal> {
    let io = |source| Refusal::Io {
        path: path.display().to_string(),
        source,
    };
    // The check binds to what was opened, not to the name: a name checked and then opened again
    // could be swapped between the two. Opening does not follow a link, and does not wait for a
    // writer, which opening a named pipe would; what was opened is then read only if it is a
    // regular file.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = match rustix::fs::open(path, flags, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(Errno::LOOP) => return Err(refuse(path, "is not a regular file but a link")),
        Err(errno) => return Err(io(std::io::Error::from(errno))),
    };
    if !file.metadata().map_err(io)?.is_file() {
        return Err(refuse(path, "is not a regular file"));
    }
    let mut bytes = Vec::new();
    // One byte past the cap is how an oversized file is seen without reading all of it.
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(refuse(
            path,
            format!("is larger than {max_bytes} bytes, the bound"),
        ));
    }
    Ok(bytes)
}

fn check_format(path: &Path, format: &serde_json::Value) -> Result<(), Refusal> {
    match format.as_u64() {
        Some(n) if READABLE_FORMATS.iter().any(|&f| u64::from(f) == n) => Ok(()),
        _ => Err(refuse(
            path,
            format!("format {format} is not one this build reads ({READABLE_FORMATS:?})"),
        )),
    }
}

fn check_metrics(path: &Path, metrics: &[MetricRow]) -> Result<(), Refusal> {
    for (index, row) in metrics.iter().enumerate() {
        if metrics[..index].iter().any(|other| other.id == row.id) {
            return Err(refuse(path, format!("metric {} appears twice", row.id)));
        }
        if (row.red - row.green).abs() <= 0.0 {
            return Err(refuse(
                path,
                format!("metric {}: green and red are the same", row.id),
            ));
        }
    }
    Ok(())
}

/// Runs that follow one another under one configuration share a series; a run whose recorded
/// configuration differs from the run before starts a new one. Configurations compare as parsed
/// TOML, so the order a file lists its keys in does not split a series.
fn place_in_series(runs: &mut [Run]) {
    let mut seen: Vec<toml::Table> = Vec::new();
    for index in 0..runs.len() {
        let configuration = seen
            .iter()
            .position(|config| *config == runs[index].config)
            .unwrap_or_else(|| {
                seen.push(runs[index].config.clone());
                seen.len() - 1
            });
        let series = match index.checked_sub(1).and_then(|i| runs.get(i)) {
            Some(before) if before.configuration == configuration => before.series,
            Some(before) => before.series + 1,
            None => 0,
        };
        runs[index].configuration = configuration;
        runs[index].series = series;
    }
}

/// `YYYY-MM-DDTHH:MM:SS` followed by `Z` or `±HH:MM`, as git's `%cI` prints, as Unix seconds.
#[must_use]
pub fn unix_seconds(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || bytes.get(10) != Some(&b'T') {
        return None;
    }
    let field = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (year, month, day) = (field(0, 4)?, field(5, 7)?, field(8, 10)?);
    let (hour, minute, second) = (field(11, 13)?, field(14, 16)?, field(17, 19)?);
    let separators = [(4, b'-'), (7, b'-'), (13, b':'), (16, b':')];
    if separators.iter().any(|&(i, c)| bytes.get(i) != Some(&c))
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let offset = match &text[19..] {
        "Z" => 0,
        zone if zone.len() == 6 && zone.as_bytes()[3] == b':' => {
            let sign = match zone.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            sign * (field(20, 22)? * 3600 + field(23, 25)? * 60)
        }
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}
