//! What a repository tells the scorecard about itself: which paths are product, tooling, docs and
//! build configuration, and any band or weight it moves.
//!
//! Read from `maint-scorecard.toml` at the root of the measured commit, so a commit is measured
//! under the configuration it carried, or from a file named on the command line. A missing file
//! means every default. Unknown keys are refused: a typo must not silently fall back to a default.

use std::collections::BTreeMap;

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::error::Refusal;
use crate::metric::Metric;
use crate::tree::Tree;

pub const FILE_NAME: &str = "maint-scorecard.toml";

/// A set of glob patterns over repository paths. `*` stays inside one path component and `**`
/// crosses them, so `**/*.rs` matches every Rust file, at the root too.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "Vec<String>", into = "Vec<String>")]
pub struct PathSet {
    patterns: Vec<String>,
    set: GlobSet,
}

impl PathSet {
    #[must_use]
    pub fn is_match(&self, path: &str) -> bool {
        self.set.is_match(path)
    }

    #[must_use]
    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }
}

impl TryFrom<Vec<String>> for PathSet {
    type Error = globset::Error;

    fn try_from(patterns: Vec<String>) -> Result<Self, Self::Error> {
        let mut builder = GlobSetBuilder::new();
        for pattern in &patterns {
            builder.add(glob(pattern)?);
        }
        Ok(Self {
            set: builder.build()?,
            patterns,
        })
    }
}

impl From<PathSet> for Vec<String> {
    fn from(set: PathSet) -> Self {
        set.patterns
    }
}

fn glob(pattern: &str) -> Result<Glob, globset::Error> {
    GlobBuilder::new(pattern).literal_separator(true).build()
}

fn set(patterns: &[&str]) -> PathSet {
    let owned: Vec<String> = patterns.iter().map(|p| (*p).to_owned()).collect();
    // The defaults are literals in this file and covered by a test; an invalid one is a bug here.
    PathSet::try_from(owned).unwrap_or_else(|_| PathSet {
        patterns: Vec::new(),
        set: GlobSet::empty(),
    })
}

/// The path sets every metric reads.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// Never measured: vendored and minified files.
    pub exclude: PathSet,
    /// Source code: complexity, comments, suppressions.
    pub code: PathSet,
    /// Files whose size is counted for the large-files metric.
    pub sized: PathSet,
    /// The product: what the tooling ratio divides by and what a process commit does not touch.
    pub product: PathSet,
    /// Product Rust files counted as product lines up to their first `#[cfg(test)]` line, the
    /// rest being their tests. Other Rust files in the product (tests, benches, examples) are not
    /// product lines unless `product_lines` names them.
    pub product_rust: PathSet,
    /// Other product files counted as product lines, every nonblank line.
    pub product_lines: PathSet,
    /// Tooling: scripts, xtasks and internal tools, the tooling ratio's numerator.
    pub tooling: PathSet,
    /// Current-state documentation.
    pub docs: PathSet,
    /// Documentation that is a record rather than a description: plans, changelogs, exports.
    pub docs_exclude: PathSet,
    /// Files every agent session loads.
    pub agent_files: PathSet,
    /// Build and CI configuration, whose comment lines start with `#`.
    pub build_config: PathSet,
    /// The top-level directories a backticked path in the docs must start with to be checked.
    /// Empty means every top-level directory the tree holds.
    pub path_roots: Vec<String>,
}

impl Default for Paths {
    fn default() -> Self {
        Self {
            exclude: set(&["**/vendor/**", "**/*.min.*"]),
            code: set(&["**/*.rs", "**/*.py", "**/*.js", "**/*.ts"]),
            sized: set(&[
                "**/*.rs", "**/*.py", "**/*.js", "**/*.ts", "**/*.sh", "**/*.nix",
            ]),
            product: set(&[
                "src/**",
                "crates/**",
                "apps/**",
                "migrations/**",
                "sql/**",
                "assets/**",
                "templates/**",
            ]),
            product_rust: set(&["**/src/**/*.rs"]),
            product_lines: set(&["**/*.html", "**/*.css", "**/*.js", "**/*.ts", "**/*.sql"]),
            tooling: set(&[
                "scripts/**/*.{py,js,ts,sh,rs}",
                "xtask/**/*.rs",
                "tools/**/*.rs",
            ]),
            docs: set(&["**/*.md"]),
            docs_exclude: set(&["**/CHANGELOG.md"]),
            agent_files: set(&["AGENTS.md", "CLAUDE.md"]),
            build_config: set(&[
                "justfile",
                "Justfile",
                "Makefile",
                "flake.nix",
                "nix/**",
                ".github/**",
            ]),
            path_roots: Vec::new(),
        }
    }
}

/// A language family whose repeated line windows count as copies: its files and the prefix its
/// comment lines start with, which the comparison skips.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowFamily {
    pub name: String,
    pub files: PathSet,
    pub comment: String,
}

fn default_families() -> Vec<WindowFamily> {
    let family = |name: &str, files: &[&str], comment: &str| WindowFamily {
        name: name.to_owned(),
        files: set(files),
        comment: comment.to_owned(),
    };
    vec![
        family("sql", &["**/*.sql"], "--"),
        family("templates", &["**/templates/**/*.html"], "{#"),
        family("hcl", &["**/*.tf", "**/*.hcl"], "#"),
        family("ci", &[".github/**/*.yml", ".github/**/*.yaml"], "#"),
    ]
}

/// The heaviest weight one metric may carry, which keeps the weighted sum far from overflow.
pub const MAX_WEIGHT: u32 = 1_000;
/// The longest history window, in days: ten years.
pub const MAX_HISTORY_DAYS: u32 = 3_650;
/// The widest repeated-line window. Each window is hashed rather than stored, but its lines
/// are compared on a collision, so the width still bounds the work per window.
pub const MAX_WINDOW_LINES: usize = 200;

/// The thresholds the counts use.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Thresholds {
    /// A file over this many nonblank lines is large.
    pub large_file_lines: u64,
    /// The history window, in days, that commit counts read: 1 to [`MAX_HISTORY_DAYS`].
    pub history_days: u32,
    /// The width, in normalized lines, of a window that counts as copied when it repeats: 1 to
    /// [`MAX_WINDOW_LINES`].
    pub window_lines: usize,
    /// The bound on the regular files' total size the tree read accepts.
    pub max_tree_bytes: u64,
    /// A function whose cyclomatic complexity is above this is complex.
    pub complex_function_ccn: u64,
    /// A hotspot was changed by at least this many of the window's commits.
    pub hotspot_commits: u64,
    /// A hotspot's functions sum to at least this cyclomatic complexity.
    pub hotspot_ccn: u64,
    /// How long lizard may take over the whole tree, in seconds.
    pub lizard_timeout_seconds: u64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            large_file_lines: 1500,
            history_days: 90,
            window_lines: 10,
            max_tree_bytes: 1024 * 1024 * 1024,
            complex_function_ccn: 10,
            hotspot_commits: 50,
            hotspot_ccn: 500,
            lizard_timeout_seconds: 1800,
        }
    }
}

/// The exact-token clone inventory: which files it reads, how long a copy must be to count, and
/// which code is test code, compared apart from production code.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TokenClones {
    /// The files the inventory reads and whose lines are the share's whole: Rust (`.rs`) and
    /// Python (`.py`) files, outside `paths.exclude`.
    pub scope: PathSet,
    /// How many tokens in a row a copy must share to be found.
    pub tokens: usize,
    /// The winnowing window, in fingerprints: an anchor is the least of each run of this many.
    pub window: usize,
    /// Files that are test code throughout.
    pub fixture_paths: PathSet,
    /// Python `def` and `class` names whose bodies are test code. Rust test code is what
    /// `#[cfg(test)]` or a test attribute marks.
    pub fixture_names: PathSet,
    /// Files the inventory does not read, each with the reason: one `.rs` or `.py` file inside
    /// `scope` apiece. Every line of one the tree holds counts as copied, so an exclusion never
    /// improves the reading.
    pub exclusions: BTreeMap<String, String>,
}

impl Default for TokenClones {
    fn default() -> Self {
        Self {
            scope: set(&["**/*.rs", "**/*.py"]),
            tokens: 120,
            window: 20,
            fixture_paths: set(&[
                "**/tests/**",
                "**/fixtures/**",
                "**/tests.*",
                "**/*_tests.*",
                "**/test_*",
            ]),
            fixture_names: set(&["test_*", "Test*"]),
            exclusions: BTreeMap::new(),
        }
    }
}

impl TokenClones {
    /// The bounds the original inventory held its settings to.
    pub const TOKENS: std::ops::RangeInclusive<usize> = 40..=500;
    pub const WINDOW: std::ops::RangeInclusive<usize> = 1..=100;

    fn check(&self) -> Result<(), String> {
        for (key, value, range) in [
            ("tokens", self.tokens, Self::TOKENS),
            ("window", self.window, Self::WINDOW),
        ] {
            if !range.contains(&value) {
                return Err(format!(
                    "token_clones.{key} must be in {}..={}, not {value}",
                    range.start(),
                    range.end()
                ));
            }
        }
        for (path, reason) in &self.exclusions {
            let single = !path.contains(['*', '?', '[', '{', '\\'])
                && path.split('/').all(|part| !matches!(part, "" | "." | ".."));
            // The share's whole is only the scope's Rust and Python files, so an exclusion of any
            // other file would add lines to the part that are never in the whole.
            let source = crate::readings::has_extension(path, "rs")
                || crate::readings::has_extension(path, "py");
            if !single || !source || !self.scope.is_match(path) {
                return Err(format!(
                    "token_clones.exclusions: {path} is not one .rs or .py file inside \
                     token_clones.scope"
                ));
            }
            if reason.trim().is_empty() {
                return Err(format!("token_clones.exclusions: {path} needs a reason"));
            }
        }
        Ok(())
    }
}

/// What `flake_checks` evaluates: the flake's `checks` for one system.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Flake {
    /// The system whose checks are counted, such as `x86_64-linux`.
    pub system: String,
}

impl Default for Flake {
    fn default() -> Self {
        Self {
            system: "x86_64-linux".to_owned(),
        }
    }
}

/// Where `ci_minutes` reads CI wall time. With no workflow the metric is off.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ci {
    /// The workflow `gh run list --workflow` names: its file name or its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
}

/// What `orphans` looks for beyond cargo-machete's unused crates and the justfile's recipes.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Orphans {
    /// Scripts that are orphans when nothing names them.
    pub scripts: PathSet,
    /// Scripts that are never orphans: libraries imported under another name.
    pub scripts_exclude: PathSet,
    /// The files a name in counts as a reference, besides the justfile; the justfile's own
    /// recipes are references to each other.
    pub references: PathSet,
    /// The paths, relative to the root, vulture reads at 80% confidence. Empty turns vulture off.
    pub python: Vec<String>,
    /// What vulture skips: its `--exclude` patterns.
    pub python_exclude: Vec<String>,
}

impl Default for Orphans {
    fn default() -> Self {
        Self {
            scripts: set(&["scripts/**/*.{py,js,sh}"]),
            scripts_exclude: set(&["**/lib/**"]),
            references: set(&[".github/**", "nix/**", "scripts/**", "flake.nix", "**/*.md"]),
            python: Vec::new(),
            python_exclude: Vec::new(),
        }
    }
}

/// A repository's change to one metric's band, weight, or whether it is measured at all.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Override {
    pub green: Option<f64>,
    pub red: Option<f64>,
    pub weight: Option<u32>,
    pub enabled: Option<bool>,
}

/// A metric's band and weight once the repository's override is applied. Linear between green
/// (scores 100) and red (scores 0), clamped. A band read from a [`Config`] has finite ends, a
/// finite nonzero width and a weight of at most [`MAX_WEIGHT`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Band {
    pub green: f64,
    pub red: f64,
    pub weight: u32,
}

impl Band {
    fn is_valid(self) -> bool {
        let width = self.red - self.green;
        self.green.is_finite()
            && self.red.is_finite()
            && width.is_finite()
            && width.abs() > 0.0
            && self.weight <= MAX_WEIGHT
    }
}

/// The configuration as written, before it is checked. Only [`Config`]'s `try_from` reads it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Written {
    paths: Paths,
    thresholds: Thresholds,
    window_families: Vec<WindowFamily>,
    token_clones: TokenClones,
    flake: Flake,
    ci: Ci,
    orphans: Orphans,
    /// Keyed by the metric's id, such as `large_files`.
    metrics: BTreeMap<String, Override>,
}

impl Default for Written {
    fn default() -> Self {
        Self {
            paths: Paths::default(),
            thresholds: Thresholds::default(),
            window_families: default_families(),
            token_clones: TokenClones::default(),
            flake: Flake::default(),
            ci: Ci::default(),
            orphans: Orphans::default(),
            metrics: BTreeMap::new(),
        }
    }
}

impl Written {
    /// The outside readings' settings, checked before anything runs: a system name nix can put
    /// in an attribute path, a workflow that is not empty and one for an enabled `ci_minutes`,
    /// and vulture paths that stay inside the tree.
    fn check_outside(&self) -> Result<(), String> {
        let system = &self.flake.system;
        let attribute = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if system.is_empty() || !system.chars().all(attribute) {
            return Err(format!(
                "flake.system must be letters, digits, _ and -, not {system:?}"
            ));
        }
        if self.ci.workflow.as_ref().is_some_and(String::is_empty) {
            return Err("ci.workflow is empty; leave it out to turn ci_minutes off".to_owned());
        }
        let forced = self
            .metrics
            .get(Metric::CiMinutes.id())
            .and_then(|over| over.enabled);
        if forced == Some(true) && self.ci.workflow.is_none() {
            return Err("ci_minutes is enabled but ci.workflow names no workflow".to_owned());
        }
        for path in &self.orphans.python {
            let inside = std::path::Path::new(path).components().all(|part| {
                matches!(
                    part,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            });
            if path.is_empty() || !inside {
                return Err(format!(
                    "orphans.python must name paths inside the tree, not {path:?}"
                ));
            }
        }
        if let Some(bad) = self.orphans.python_exclude.iter().find(|p| p.contains(',')) {
            return Err(format!(
                "orphans.python_exclude pattern {bad:?} holds a comma, which vulture splits on"
            ));
        }
        Ok(())
    }
}

/// A checked configuration. Every way to build one, deserializing included, goes through the
/// checks, so a reading never sees an unknown metric, a band with no width or an unbounded
/// threshold.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(try_from = "Written", into = "Written")]
pub struct Config {
    written: Written,
}

impl TryFrom<Written> for Config {
    type Error = String;

    fn try_from(written: Written) -> Result<Self, String> {
        written.token_clones.check()?;
        written.check_outside()?;
        if let Some(id) = written
            .metrics
            .keys()
            .find(|id| Metric::from_id(id).is_none())
        {
            let known: Vec<&str> = Metric::ALL.iter().map(|m| m.id()).collect();
            return Err(format!(
                "no metric is called {id}; the metrics are {}",
                known.join(", ")
            ));
        }
        let config = Self { written };
        for metric in Metric::ALL {
            let band = config.band(metric);
            if !band.is_valid() {
                return Err(format!(
                    "{}: green and red must be finite numbers a finite nonzero distance apart, \
                     and the weight at most {MAX_WEIGHT}; not {}, {} and {}",
                    metric.id(),
                    band.green,
                    band.red,
                    band.weight
                ));
            }
        }
        let thresholds = &config.written.thresholds;
        if !(1..=MAX_HISTORY_DAYS).contains(&thresholds.history_days) {
            return Err(format!(
                "thresholds.history_days must be 1 to {MAX_HISTORY_DAYS}, not {}",
                thresholds.history_days
            ));
        }
        if !(1..=MAX_WINDOW_LINES).contains(&thresholds.window_lines) {
            return Err(format!(
                "thresholds.window_lines must be 1 to {MAX_WINDOW_LINES}, not {}",
                thresholds.window_lines
            ));
        }
        if thresholds.lizard_timeout_seconds == 0 {
            return Err("thresholds.lizard_timeout_seconds must be at least 1".into());
        }
        Ok(config)
    }
}

impl From<Config> for Written {
    fn from(config: Config) -> Self {
        config.written
    }
}

impl Config {
    /// Parse `text`, naming `origin` in a refusal.
    ///
    /// # Errors
    ///
    /// Refuses TOML that does not parse, an unknown key, an invalid glob, an override naming no
    /// metric, a band with no finite nonzero width, a weight above [`MAX_WEIGHT`], a threshold
    /// outside its range (a zero `lizard_timeout_seconds` among them), token-clone settings outside
    /// their bounds, and a token-clone exclusion that is not one `.rs` or `.py` file inside the
    /// scope or that gives no reason, and an outside reading configured in a way it cannot run: a
    /// `flake.system` that is not an attribute name, an empty `ci.workflow` or none for an enabled
    /// `ci_minutes`, an `orphans.python` path outside the tree, and an `orphans.python_exclude`
    /// pattern holding a comma.
    pub fn parse(text: &str, origin: &str) -> Result<Self, Refusal> {
        toml::from_str(text).map_err(|error| Refusal::Config {
            origin: origin.to_owned(),
            message: error.to_string(),
        })
    }

    #[must_use]
    pub fn paths(&self) -> &Paths {
        &self.written.paths
    }

    #[must_use]
    pub fn thresholds(&self) -> &Thresholds {
        &self.written.thresholds
    }

    #[must_use]
    pub fn window_families(&self) -> &[WindowFamily] {
        &self.written.window_families
    }

    #[must_use]
    pub fn token_clones(&self) -> &TokenClones {
        &self.written.token_clones
    }

    #[must_use]
    pub fn flake(&self) -> &Flake {
        &self.written.flake
    }

    #[must_use]
    pub fn ci(&self) -> &Ci {
        &self.written.ci
    }

    #[must_use]
    pub fn orphans(&self) -> &Orphans {
        &self.written.orphans
    }

    #[must_use]
    pub fn band(&self, metric: Metric) -> Band {
        let base = metric.default_band();
        let over = self
            .written
            .metrics
            .get(metric.id())
            .copied()
            .unwrap_or_default();
        Band {
            green: over.green.unwrap_or(base.green),
            red: over.red.unwrap_or(base.red),
            weight: over.weight.unwrap_or(base.weight),
        }
    }

    /// Whether `metric` is part of the series measured over `tree`. An override decides when it
    /// names one; otherwise `flake_checks` is on when the tree holds `flake.nix`, `ci_minutes`
    /// when a workflow is configured, and every other metric always.
    #[must_use]
    pub fn enabled(&self, metric: Metric, tree: &Tree) -> bool {
        let named = self
            .written
            .metrics
            .get(metric.id())
            .and_then(|over| over.enabled);
        named.unwrap_or_else(|| match metric {
            Metric::FlakeChecks => tree.contains("flake.nix"),
            Metric::CiMinutes => self.written.ci.workflow.is_some(),
            _ => true,
        })
    }

    /// The configuration as TOML, for `maint-scorecard defaults` and the measurement's record.
    ///
    /// # Errors
    ///
    /// Refuses a configuration TOML cannot represent, which a parsed one never is.
    pub fn to_toml(&self) -> Result<String, Refusal> {
        toml::to_string(self).map_err(|error| Refusal::Config {
            origin: "the resolved configuration".to_owned(),
            message: error.to_string(),
        })
    }
}
