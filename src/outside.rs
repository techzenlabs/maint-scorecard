//! The readings that need the outside world: the flake's check count through `nix`, CI wall time
//! through `gh`, and orphans through `cargo-machete`, `vulture` and `just`.
//!
//! Each is optional. A program that is not installed leaves its metric without a reading; a
//! program that runs and fails refuses, because a failed tool is never a zero. The one exception
//! is `nix eval`: an evaluation that exits nonzero or prints no count is no reading, since a flake
//! that does not evaluate at an old commit is a fact about that commit, not about the measurement.

use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{Config, Orphans};
use crate::error::Refusal;
use crate::process::{self, Done, Limits};
use crate::readings::{Inputs, Reading, len, select};
use crate::tree::{Tree, lines};

/// Evaluating a flake can fetch its inputs first.
const NIX: Limits = Limits {
    timeout: Duration::from_secs(600),
    max_stdout: 1024 * 1024,
};
/// 300 runs of two timestamps each are about 30 KB.
const GH: Limits = Limits {
    timeout: Duration::from_secs(120),
    max_stdout: 16 * 1024 * 1024,
};
/// cargo-machete and vulture read the whole tree; `just --dump` prints the justfile once.
const TOOL: Limits = Limits {
    timeout: Duration::from_secs(600),
    max_stdout: 64 * 1024 * 1024,
};
const COUNT_CHECKS: &str = "x: builtins.length (builtins.attrNames x)";
/// The names `just` finds a justfile under, in the order it is looked for here.
const JUSTFILES: [&str; 2] = ["justfile", "Justfile"];
/// The confidence vulture reports at, and the part's name in `measure.json`.
const VULTURE_CONFIDENCE: &str = "80";
/// How a run ends in an optional program's refusal or missing reason.
const REASON_CHARS: usize = 400;

fn missing(reason: impl Into<String>) -> Reading {
    Reading::Missing {
        reason: reason.into(),
    }
}

fn not_installed(program: &str) -> String {
    format!("{program} is not installed")
}

/// [`process::run_ok`], with a program that is not installed as `None`.
fn optional<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    cwd: &Path,
    limits: Limits,
    ok: &[i32],
) -> Result<Option<Done>, Refusal> {
    match process::run_ok(program, args, Some(cwd), None, limits, ok) {
        Ok(done) => Ok(Some(done)),
        Err(error) if process::is_absent(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// `flake_checks`: how many attributes the commit's flake has under `checks.<system>`.
///
/// # Errors
///
/// Refuses when the repository's path cannot be resolved and when `nix` runs past its deadline
/// or output cap. `nix` not installed, or an evaluation that exits nonzero or prints no count, is
/// no reading.
pub fn flake_checks(inputs: &Inputs<'_>) -> Result<Reading, Refusal> {
    let Some(repo) = inputs.disk.repo() else {
        return Ok(missing("no repository is behind the tree"));
    };
    let root = std::fs::canonicalize(repo).map_err(|source| Refusal::Io {
        path: repo.display().to_string(),
        source,
    })?;
    let Some(url) = flake_url(&root, &inputs.tree.sha, &inputs.config.flake().system) else {
        return Ok(missing("the repository's path is not UTF-8"));
    };
    let args = ["eval", "--json", url.as_str(), "--apply", COUNT_CHECKS];
    let done = match process::run("nix", &args, Some(&root), None, NIX) {
        Ok(done) => done,
        Err(error) if process::is_absent(&error) => return Ok(missing(not_installed("nix"))),
        Err(error) => return Err(error),
    };
    // A failed evaluation is no reading whatever it printed: only an exit of 0 vouches for a count.
    if done.code != Some(0) {
        let code = done
            .code
            .map_or_else(|| "on a signal".to_owned(), |c| c.to_string());
        return Ok(missing(format!(
            "nix eval exited {code}: {}",
            process::tail(&done.stderr, REASON_CHARS)
        )));
    }
    Ok(match flake_count(&String::from_utf8_lossy(&done.stdout)) {
        Some(count) => Reading::count(count),
        None => missing(format!(
            "nix eval printed no check count: {}",
            process::tail(&done.stderr, REASON_CHARS)
        )),
    })
}

/// The flake reference of `sha` in the repository at `root`, its path percent-encoded so a space
/// or a `#` in it stays part of the path. `None` when the path is not UTF-8.
#[must_use]
pub fn flake_url(root: &Path, sha: &str, system: &str) -> Option<String> {
    let mut encoded = String::new();
    for byte in root.to_str()?.bytes() {
        if byte.is_ascii_alphanumeric() || b"/._~-".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            push_hex(&mut encoded, u32::from(byte), 2, true);
        }
    }
    Some(format!("git+file://{encoded}?rev={sha}#checks.{system}"))
}

/// The count `nix eval --json` printed: digits and nothing else, surrounding whitespace aside.
#[must_use]
pub fn flake_count(stdout: &str) -> Option<u64> {
    let text = stdout.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `ci_minutes`: the median wall minutes, to one decimal, of the configured workflow's last 100
/// green pull request runs created and finished by the commit time. Its numerator is how many
/// runs the median was taken over.
///
/// # Errors
///
/// Refuses when `gh` fails, printing its error, and when it prints what is not a list of runs.
/// `gh` not installed, or no such run, is no reading.
pub fn ci_minutes(inputs: &Inputs<'_>) -> Result<Reading, Refusal> {
    let Some(workflow) = inputs.config.ci().workflow.as_deref() else {
        return Ok(missing("no CI workflow is configured"));
    };
    let Some(repo) = inputs.disk.repo() else {
        return Ok(missing("no repository is behind the tree"));
    };
    let created = format!("<={}", inputs.tree.committed);
    let args = [
        "run",
        "list",
        "--workflow",
        workflow,
        "--event",
        "pull_request",
        "--status",
        "success",
        "--created",
        &created,
        "--limit",
        "300",
        "--json",
        "createdAt,updatedAt",
    ];
    let Some(done) = optional("gh", &args, repo, GH, &[0])? else {
        return Ok(missing(not_installed("gh")));
    };
    let listing = String::from_utf8_lossy(&done.stdout);
    Ok(match median_minutes(&listing, inputs.tree.commit_unix)? {
        Some((minutes, runs)) => Reading::Value {
            value: minutes,
            numerator: len(runs),
            denominator: None,
        },
        None => missing(format!(
            "no green pull request run of {workflow} finished by the commit time"
        )),
    })
}

#[derive(Deserialize)]
struct Run {
    #[serde(rename = "createdAt")]
    created: String,
    #[serde(rename = "updatedAt")]
    updated: String,
}

/// The median minutes of `listing`'s runs that finished by `commit_unix`, the latest-created 100
/// of them, rounded to one decimal half to even; and how many runs that was. `None` when no run
/// finished by then.
///
/// # Errors
///
/// Refuses a listing that is not JSON runs with `createdAt` and `updatedAt` timestamps.
pub fn median_minutes(listing: &str, commit_unix: i64) -> Result<Option<(f64, usize)>, Refusal> {
    let refuse = |detail: String| Refusal::ToolOutput {
        program: "gh",
        detail,
    };
    let runs: Vec<Run> = if listing.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(listing)
            .map_err(|error| refuse(format!("printed a run list that does not parse: {error}")))?
    };
    let mut finished = Vec::new();
    for run in runs {
        let updated = instant(&run.updated)
            .ok_or_else(|| refuse(format!("printed a run time {:?}", run.updated)))?;
        if updated <= (commit_unix, 0) {
            finished.push((run.created, updated));
        }
    }
    // A stable sort on the timestamps' text, as the series this was ported from sorted them.
    finished.sort_by(|a, b| a.0.cmp(&b.0));
    let latest = &finished[finished.len().saturating_sub(100)..];
    let mut minutes = Vec::with_capacity(latest.len());
    for (created, updated) in latest {
        let started =
            instant(created).ok_or_else(|| refuse(format!("printed a run time {created:?}")))?;
        let seconds = i32::try_from(updated.0 - started.0).map_err(|_| {
            refuse(format!(
                "printed a run that lasted past a lifetime: {created}"
            ))
        })?;
        let fraction = f64::from(updated.1) - f64::from(started.1);
        minutes.push((f64::from(seconds) + fraction / 1e9) / 60.0);
    }
    Ok(median(&mut minutes).map(|m| (round_half_even(m), minutes.len())))
}

fn median(values: &mut [f64]) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    match values.len() {
        0 => None,
        n if n % 2 == 1 => values.get(middle).copied(),
        _ => Some(f64::midpoint(values[middle - 1], values[middle])),
    }
}

/// `value` to one decimal, rounded half to even on its exact binary value: formatting is exact,
/// where scaling by ten first would round twice.
fn round_half_even(value: f64) -> f64 {
    format!("{value:.1}").parse().unwrap_or(value)
}

/// An RFC 3339 timestamp, `2026-01-02T03:04:05Z` or with a fraction and a `±HH:MM` offset, as
/// seconds since the epoch and nanoseconds.
#[must_use]
pub fn instant(stamp: &str) -> Option<(i64, u32)> {
    let (date, time) = stamp.split_once('T')?;
    let [year, month, day] = fields(date, '-')?;
    let (clock, offset) = if let Some(clock) = time.strip_suffix('Z') {
        (clock, 0)
    } else {
        let at = time.rfind(['+', '-'])?;
        let [hours, minutes] = fields(time.get(at + 1..)?, ':')?;
        let sign = if time[at..].starts_with('-') { -1 } else { 1 };
        (&time[..at], sign * (hours * 3600 + minutes * 60))
    };
    let (whole, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    let [hour, minute, second] = fields(whole, ':')?;
    let in_range = (0..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second <= 60;
    if !in_range || fraction.is_empty() || fraction.len() > 9 {
        return None;
    }
    let digits: u32 = all_digits(fraction).then(|| fraction.parse().ok())??;
    let nanos = digits * 10_u32.pow(9 - u32::try_from(fraction.len()).ok()?);
    let days = days_from_civil(year, month, day);
    Some((
        days * 86_400 + hour * 3600 + minute * 60 + second - offset,
        nanos,
    ))
}

fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn fields<const N: usize>(text: &str, separator: char) -> Option<[i64; N]> {
    let parsed: Option<Vec<i64>> = text
        .split(separator)
        .map(|part| all_digits(part).then(|| part.parse().ok()).flatten())
        .collect();
    parsed?.try_into().ok()
}

/// Days since 1970-01-01 of a calendar date, with leap years as the modern calendar counts them.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// What `orphans` counted, recorded in `measure.json` beside the total.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OrphanParts {
    /// The dependencies cargo-machete lists as unused.
    pub unused_crates: u64,
    /// vulture's findings at 80% confidence or more.
    pub vulture80: u64,
    /// Each recipe (as `recipe NAME`) and script nothing references.
    pub orphans: Vec<String>,
}

impl OrphanParts {
    #[must_use]
    pub fn total(&self) -> u64 {
        self.unused_crates + self.vulture80 + len(self.orphans.len())
    }
}

/// `orphans`: cargo-machete's unused crates when the tree has a `Cargo.toml`, vulture's
/// confident findings over the configured Python paths, and the justfile's recipes and the
/// configured scripts that nothing references; with the parts it was summed from.
///
/// # Errors
///
/// Refuses when the tree cannot be exported, when a tool fails, and when cargo-machete's or
/// vulture's exit code disagrees with what it printed. A tool that is not installed, or a tree
/// with no repository behind it when a tool must read it, is no reading.
pub fn orphans(inputs: &Inputs<'_>) -> Result<(Reading, Option<OrphanParts>), Refusal> {
    Ok(match orphan_parts(inputs)? {
        Ok(parts) => (Reading::count(parts.total()), Some(parts)),
        Err(reason) => (missing(reason), None),
    })
}

/// The parts, or the reason there is no reading.
fn orphan_parts(inputs: &Inputs<'_>) -> Result<Result<OrphanParts, String>, Refusal> {
    let Inputs {
        tree, config, disk, ..
    } = *inputs;
    let settings = config.orphans();
    let justfile = JUSTFILES.into_iter().find(|name| tree.contains(name));
    let cargo = tree.contains("Cargo.toml");
    let mut parts = OrphanParts::default();
    let corpus = corpus(tree, settings);
    let python = held_paths(tree, &settings.python);
    if cargo || !python.is_empty() || justfile.is_some() {
        let Some(dir) = disk.tree_dir()? else {
            return Ok(Err("no tree on disk for the tools to read".to_owned()));
        };
        if cargo {
            let Some(found) = unused_crates(dir)? else {
                return Ok(Err(not_installed("cargo-machete")));
            };
            parts.unused_crates = found;
        }
        if !python.is_empty() {
            let Some(found) = vulture(dir, &python, &settings.python_exclude)? else {
                return Ok(Err(not_installed("vulture")));
            };
            parts.vulture80 = found;
        }
        if let Some(name) = justfile {
            let Some(recipes) = recipes(dir, name)? else {
                return Ok(Err(not_installed("just")));
            };
            parts.orphans = orphan_recipes(&recipes, &corpus);
        }
    }
    parts.orphans.extend(orphan_scripts(tree, config, justfile));
    Ok(Ok(parts))
}

/// The text a name must appear in to count as referenced: every file the `references` set
/// matches, in path order, joined by newlines.
fn corpus(tree: &Tree, settings: &Orphans) -> String {
    let texts: Vec<&str> = tree
        .files()
        .filter(|path| settings.references.is_match(path))
        .map(|path| tree.text(path))
        .collect();
    texts.join("\n")
}

fn count_lines(stdout: &[u8], hit: impl Fn(&str) -> bool) -> u64 {
    let text = String::from_utf8_lossy(stdout);
    len(lines(&text).filter(|line| hit(line)).count())
}

/// A tool that exits `found_code` exactly when it found something: an exit that disagrees with
/// its output is a failed reading, not a count.
fn agree(
    program: &'static str,
    code: Option<i32>,
    found_code: i32,
    found: u64,
) -> Result<(), Refusal> {
    if (code == Some(found_code)) == (found > 0) {
        return Ok(());
    }
    let code = code.map_or_else(|| "on a signal".to_owned(), |c| c.to_string());
    Err(Refusal::ToolOutput {
        program,
        detail: format!("exited {code} but its output lists {found} findings"),
    })
}

fn unused_crates(dir: &Path) -> Result<Option<u64>, Refusal> {
    let Some(done) = optional("cargo-machete", &["."], dir, TOOL, &[0, 1])? else {
        return Ok(None);
    };
    let found = count_lines(&done.stdout, |line| line.starts_with('\t'));
    agree("cargo-machete", done.code, 1, found)?;
    Ok(Some(found))
}

/// The configured paths the commit holds, as a file or as a directory with a file under it, in
/// their configured order and spelling. vulture exits 1 on a path that does not exist, so a
/// configuration shared across a history hands it only what each commit has.
fn held_paths<'a>(tree: &Tree, paths: &'a [String]) -> Vec<&'a str> {
    paths
        .iter()
        .map(String::as_str)
        .filter(|path| {
            let parts: Vec<&str> = path
                .split('/')
                .filter(|part| !part.is_empty() && *part != ".")
                .collect();
            if parts.is_empty() {
                return true;
            }
            let key = parts.join("/");
            let under = format!("{key}/");
            tree.contains(&key) || tree.files().any(|file| file.starts_with(&under))
        })
        .collect()
}

fn vulture(dir: &Path, paths: &[&str], exclude: &[String]) -> Result<Option<u64>, Refusal> {
    let excluded = exclude.join(",");
    let mut args: Vec<&str> = paths.to_vec();
    args.extend(["--min-confidence", VULTURE_CONFIDENCE]);
    if !excluded.is_empty() {
        args.extend(["--exclude", &excluded]);
    }
    let Some(done) = optional("vulture", &args, dir, TOOL, &[0, 3])? else {
        return Ok(None);
    };
    let found = count_lines(&done.stdout, |line| line.contains("% confidence"));
    agree("vulture", done.code, 3, found)?;
    Ok(Some(found))
}

/// Each recipe's name and its `just --dump` record written as Python's `json.dumps` writes it,
/// so a name is searched for in the same text the series this was ported from searched.
fn recipes(dir: &Path, justfile: &str) -> Result<Option<Vec<(String, String)>>, Refusal> {
    let path = dir.join(justfile);
    let args = [
        OsStr::new("--justfile"),
        path.as_os_str(),
        OsStr::new("--dump"),
        OsStr::new("--dump-format"),
        OsStr::new("json"),
    ];
    let Some(done) = optional("just", &args, dir, TOOL, &[0])? else {
        return Ok(None);
    };
    let refuse = |detail: String| Refusal::ToolOutput {
        program: "just",
        detail,
    };
    let dump: Value = serde_json::from_slice(&done.stdout)
        .map_err(|error| refuse(format!("--dump printed what does not parse: {error}")))?;
    let Some(recipes) = dump.get("recipes").and_then(Value::as_object) else {
        return Err(refuse("--dump printed no recipes".to_owned()));
    };
    Ok(Some(
        recipes
            .iter()
            .map(|(name, recipe)| {
                let mut body = String::new();
                python_json(recipe, &mut body);
                (name.clone(), body)
            })
            .collect(),
    ))
}

/// The recipes no other recipe's record and no reference names.
#[must_use]
pub fn orphan_recipes(recipes: &[(String, String)], corpus: &str) -> Vec<String> {
    recipes
        .iter()
        .filter(|(name, _)| {
            let by_recipe = recipes
                .iter()
                .any(|(other, body)| other != name && mentions(body, name));
            !by_recipe && !mentions(corpus, name)
        })
        .map(|(name, _)| format!("recipe {name}"))
        .collect()
}

/// The configured scripts that no file but their own names: no file in the references and not
/// the justfile. Each file is searched on its own, so no name forms across the end of one file
/// and the start of the next, and a script's own text is skipped by its path, so a copy of that
/// text in another file still counts there.
fn orphan_scripts(tree: &Tree, config: &Config, justfile: Option<&str>) -> Vec<String> {
    let settings = config.orphans();
    let referrers: Vec<&str> = tree
        .files()
        .filter(|path| settings.references.is_match(path))
        .chain(justfile)
        .collect();
    select(tree, config, &settings.scripts)
        .filter(|path| !settings.scripts_exclude.is_match(path))
        .filter(|path| {
            !referrers
                .iter()
                .any(|other| other != path && script_referenced(path, tree.text(other)))
        })
        .map(str::to_owned)
        .collect()
}

/// Whether `text` names the script at `path`: its file name anywhere, or `import STEM` or
/// `from STEM` standing as words of their own.
#[must_use]
pub fn script_referenced(path: &str, text: &str) -> bool {
    let file = Path::new(path);
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or(path);
    let stem = file.file_stem().and_then(|n| n.to_str()).unwrap_or(name);
    if text.contains(name) {
        return true;
    }
    Regex::new(&format!(r"\b(?:import|from) {}\b", regex::escape(stem)))
        .is_ok_and(|imported| imported.is_match(text))
}

/// Whether `name` appears in `text` with no word character or `-` on either side.
#[must_use]
pub fn mentions(text: &str, name: &str) -> bool {
    let joined = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let mut from = 0;
    while let Some(found) = text.get(from..).and_then(|rest| rest.find(name)) {
        let at = from + found;
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        if !before.is_some_and(joined) && !after.is_some_and(joined) {
            return true;
        }
        let Some(step) = text[at..].chars().next() else {
            return false;
        };
        from = at + step.len_utf8();
    }
    false
}

/// `value` as Python's `json.dumps` writes it by default: `", "` and `": "` between items, and
/// every character outside printable ASCII escaped, as lowercase `\uXXXX` UTF-16 units.
pub fn python_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => python_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                python_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                python_string(key, out);
                out.push_str(": ");
                python_json(item, out);
            }
            out.push('}');
        }
    }
}

fn python_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut units = [0_u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str("\\u");
                    push_hex(out, u32::from(*unit), 4, false);
                }
            }
        }
    }
    out.push('"');
}

/// `value`'s last `digits` hexadecimal digits, most significant first.
fn push_hex(out: &mut String, value: u32, digits: u32, upper: bool) {
    for place in (0..digits).rev() {
        let nibble = (value >> (4 * place)) & 0xf;
        let digit = char::from_digit(nibble, 16).unwrap_or('0');
        out.push(if upper {
            digit.to_ascii_uppercase()
        } else {
            digit
        });
    }
}
