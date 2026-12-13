//! Each function's length and cyclomatic complexity, as `lizard` counts them.
//!
//! lizard runs once per measurement, over the code files of the commit's tree on disk, however
//! many metrics read it. It is optional: when it is not installed the metrics that read it have no
//! reading. When it runs and fails, or prints what cannot be read, the measurement refuses.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::time::Duration;

use crate::disk::Disk;
use crate::error::Refusal;
use crate::process::{self, Limits};
use crate::tree::has_line_break;

const PROGRAM: &str = "lizard";
/// The worker threads lizard analyses with.
const THREADS: &str = "4";
/// What `lizard --version` may take and print.
const VERSION_LIMITS: Limits = Limits {
    timeout: Duration::from_secs(60),
    max_stdout: 64 * 1024,
};
/// The bound on lizard's output, which stops a runaway rather than fitting tightly. A function's
/// CSV row repeats its path twice and its name up to three times, so small functions under
/// ordinary paths print tens of bytes per byte of source; the floor covers a small tree.
const OUTPUT_PER_SOURCE_BYTE: u64 = 64;
const OUTPUT_FLOOR: u64 = 16 * 1024 * 1024;
/// The fields lizard 1.24.1 prints per function: NLOC, CCN, tokens, parameters, length,
/// location, path, name, long name, start line and end line.
const FIELDS: usize = 11;

/// One function as lizard reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// Lines of code, blank and comment lines not counted. lizard can print a negative count for
    /// a function it misreads; it is kept as printed, as the original scorecard kept it.
    pub nloc: i64,
    /// Cyclomatic complexity.
    pub ccn: u64,
    pub path: String,
    pub name: String,
    pub start: u64,
}

/// What lizard gave a measurement: its functions, or why it was not run.
#[derive(Debug)]
pub enum Outcome {
    Read {
        version: String,
        functions: Vec<Function>,
    },
    Unread {
        reason: String,
    },
}

/// lizard's outcome for one measurement: run on the first call to [`Lizard::read`], kept after.
#[derive(Debug, Default)]
pub struct Lizard {
    outcome: OnceCell<Outcome>,
}

impl Lizard {
    /// lizard's functions over `files`, paths in the tree `disk` exports, run on the first call
    /// and the same outcome after it.
    ///
    /// # Errors
    ///
    /// Refuses when the tree cannot be exported, when lizard runs past `timeout`, exits non-zero
    /// or prints too much, and when its output is not the CSV it should be.
    pub fn read(
        &self,
        disk: &Disk<'_>,
        files: &[&str],
        timeout: Duration,
    ) -> Result<&Outcome, Refusal> {
        if let Some(outcome) = self.outcome.get() {
            return Ok(outcome);
        }
        let outcome = run(disk, files, timeout)?;
        Ok(self.outcome.get_or_init(|| outcome))
    }

    /// The functions, when lizard has already been run and read the tree; it is never run here.
    #[must_use]
    pub fn functions(&self) -> Option<&[Function]> {
        match self.outcome.get() {
            Some(Outcome::Read { functions, .. }) => Some(functions),
            _ => None,
        }
    }

    /// The version lizard printed, when it has already been run and read the tree.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        match self.outcome.get() {
            Some(Outcome::Read { version, .. }) => Some(version),
            _ => None,
        }
    }
}

/// Each path's summed cyclomatic complexity over its functions.
#[must_use]
pub fn ccn_by_path(functions: &[Function]) -> HashMap<&str, u64> {
    let mut sums: HashMap<&str, u64> = HashMap::new();
    for function in functions {
        let sum = sums.entry(function.path.as_str()).or_default();
        *sum = sum.saturating_add(function.ccn);
    }
    sums
}

fn unread(reason: String) -> Outcome {
    Outcome::Unread { reason }
}

fn run(disk: &Disk<'_>, files: &[&str], timeout: Duration) -> Result<Outcome, Refusal> {
    let version = match process::run_ok(PROGRAM, &["--version"], None, None, VERSION_LIMITS, &[0]) {
        Ok(done) => String::from_utf8_lossy(&done.stdout).trim().to_owned(),
        Err(Refusal::Spawn { source, .. }) if source.kind() == ErrorKind::NotFound => {
            return Ok(unread(
                "lizard is not on PATH, so no function's complexity was read".into(),
            ));
        }
        Err(refusal) => return Err(refusal),
    };
    if let Some((path, why)) = files
        .iter()
        .find_map(|path| unlistable(path).map(|w| (path, w)))
    {
        return Ok(unread(format!("{path:?} holds {why}")));
    }
    let Some(dir) = disk.tree_dir()? else {
        return Ok(unread("the tree is not on disk for lizard to read".into()));
    };
    // lizard skips a listed file it cannot open without a word, which would read as a file with
    // no functions. A file that an `export-ignore` in the repository's own `info/attributes`
    // drops from the export is one. A name git printed as invalid UTF-8 never gets here: the
    // reading leaves it unread first, since its decoded form can name a file the export holds.
    let mut source_bytes: u64 = 0;
    for path in files {
        match std::fs::symlink_metadata(dir.join(path)) {
            Ok(meta) if meta.is_file() => source_bytes = source_bytes.saturating_add(meta.len()),
            _ => {
                return Ok(unread(format!(
                    "{path:?} is in the tree but not in its export, so lizard could not read it"
                )));
            }
        }
    }
    let limits = Limits {
        timeout,
        max_stdout: source_bytes
            .saturating_mul(OUTPUT_PER_SOURCE_BYTE)
            .saturating_add(OUTPUT_FLOOR),
    };
    let functions = analyse(dir, files, limits)?;
    Ok(Outcome::Read { version, functions })
}

/// Why `path` cannot go to lizard and come back, if it cannot. lizard reads its file list one
/// path per line, so a line break cannot be named in it; its CSV quotes each path without
/// escaping a quote inside it, so a `"` comes back as a path it was not given.
fn unlistable(path: &str) -> Option<&'static str> {
    if has_line_break(path) {
        Some("a line break, which lizard's file list cannot carry")
    } else if path.contains('"') {
        Some("a double quote, which lizard's CSV cannot carry")
    } else {
        None
    }
}

fn analyse(dir: &Path, files: &[&str], limits: Limits) -> Result<Vec<Function>, Refusal> {
    let io = |path: &Path, source| Refusal::Io {
        path: path.display().to_string(),
        source,
    };
    let mut listing = tempfile::Builder::new()
        .prefix("maint-scorecard-lizard-")
        .tempfile()
        .map_err(|source| io(Path::new("a temporary file"), source))?;
    // lizard reads the list as UTF-8 with a byte-order mark when it starts with one, so a first
    // path beginning with U+FEFF would lose it. Each path is given as `./path`, which no list can
    // start with a mark from; lizard prints the path as given and `parse` takes the `./` off.
    let mut text = String::new();
    for path in files {
        text.push_str("./");
        text.push_str(path);
        text.push('\n');
    }
    listing
        .write_all(text.as_bytes())
        .and_then(|()| listing.flush())
        .map_err(|source| io(listing.path(), source))?;
    let args: [OsString; 5] = [
        "--csv".into(),
        "-t".into(),
        THREADS.into(),
        "-f".into(),
        listing.path().into(),
    ];
    let done = process::run_ok(PROGRAM, &args, Some(dir), None, limits, &[0])?;
    let out = String::from_utf8(done.stdout).map_err(|error| malformed(&error.to_string()))?;
    let listed: BTreeSet<&str> = files.iter().copied().collect();
    parse(&out, &listed)
}

/// A refusal for lizard output that cannot be read as it should.
#[must_use]
pub fn malformed(detail: &str) -> Refusal {
    Refusal::ToolOutput {
        program: PROGRAM,
        detail: format!("printed {detail}"),
    }
}

/// lizard's CSV rows as functions, each in a file that was `listed`.
///
/// # Errors
///
/// Refuses a row without exactly [`FIELDS`] fields, a count that is not a number, and a path
/// lizard was not given: each is output this parser misread or lizard should not have printed.
pub fn parse(out: &str, listed: &BTreeSet<&str>) -> Result<Vec<Function>, Refusal> {
    let mut functions = Vec::new();
    for record in records(out)? {
        let shown = || record.join(",");
        let [
            nloc,
            ccn,
            tokens,
            parameters,
            length,
            _,
            path,
            name,
            _,
            start,
            end,
        ] = record.as_slice()
        else {
            return Err(malformed(&format!(
                "a row with {} fields, not {FIELDS}: {}",
                record.len(),
                shown()
            )));
        };
        let not_a_number = || malformed(&format!("a count that is not a number: {}", shown()));
        let number = |field: &str| field.parse::<u64>().map_err(|_| not_a_number());
        for unread in [tokens, parameters, length, end] {
            number(unread)?;
        }
        let path = path.strip_prefix("./").unwrap_or(path);
        if !listed.contains(path) {
            return Err(malformed(&format!("a path it was not given: {path}")));
        }
        functions.push(Function {
            nloc: nloc.parse::<i64>().map_err(|_| not_a_number())?,
            ccn: number(ccn)?,
            path: path.to_owned(),
            name: name.clone(),
            start: number(start)?,
        });
    }
    Ok(functions)
}

/// The records of CSV `text` as Python's `csv.reader` reads them: a field opening with `"` runs
/// to the next lone `"`, `""` inside it is one quote, and a line break inside it is part of the
/// field. lizard quotes every name and path, and a name can hold a line break. Output that ends
/// inside a quoted field was cut short, so it is refused rather than read as a last row.
fn records(text: &str) -> Result<Vec<Vec<String>>, Refusal> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let (mut quoted, mut at_start) = (false, true);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c != '"' {
                field.push(c);
            } else if chars.next_if_eq(&'"').is_some() {
                field.push('"');
            } else {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' if at_start => quoted = true,
            ',' => record.push(std::mem::take(&mut field)),
            '\n' | '\r' => {
                if c == '\r' {
                    chars.next_if_eq(&'\n');
                }
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
                at_start = true;
                continue;
            }
            _ => field.push(c),
        }
        at_start = c == ',';
    }
    if quoted {
        return Err(malformed(&format!(
            "output that ends inside a quoted field: {field}"
        )));
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    Ok(records)
}
