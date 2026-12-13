//! The metrics: each one's id, what it counts and its default band.
//!
//! The default bands are judgment: they put a mid-sized repository's values where improvement
//! moves the number. Read a series' trend, never compare the absolute score across repositories.
//! A repository moves a band in its configuration, and doing so starts a new series.

use crate::config::Band;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Metric {
    TokenClones,
    WindowClones,
    ComplexFunctions,
    LargeFiles,
    Hotspots,
    IssueCitations,
    ConfigComments,
    DocWords,
    AgentFileWords,
    StaleDocPaths,
    ToolingRatio,
    FlakeChecks,
    ProcessCommits,
    CiMinutes,
    Orphans,
    Suppressions,
}

impl Metric {
    /// In the order a measurement reports them.
    pub const ALL: [Self; 16] = [
        Self::TokenClones,
        Self::WindowClones,
        Self::ComplexFunctions,
        Self::LargeFiles,
        Self::Hotspots,
        Self::IssueCitations,
        Self::ConfigComments,
        Self::DocWords,
        Self::AgentFileWords,
        Self::StaleDocPaths,
        Self::ToolingRatio,
        Self::FlakeChecks,
        Self::ProcessCommits,
        Self::CiMinutes,
        Self::Orphans,
        Self::Suppressions,
    ];

    /// The id a configuration and a measurement name the metric by.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::TokenClones => "token_clones",
            Self::WindowClones => "window_clones",
            Self::ComplexFunctions => "complex_functions",
            Self::LargeFiles => "large_files",
            Self::Hotspots => "hotspots",
            Self::IssueCitations => "issue_citations",
            Self::ConfigComments => "config_comments",
            Self::DocWords => "doc_words",
            Self::AgentFileWords => "agent_file_words",
            Self::StaleDocPaths => "stale_doc_paths",
            Self::ToolingRatio => "tooling_ratio",
            Self::FlakeChecks => "flake_checks",
            Self::ProcessCommits => "process_commits",
            Self::CiMinutes => "ci_minutes",
            Self::Orphans => "orphans",
            Self::Suppressions => "suppressions",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|metric| metric.id() == id)
    }

    /// The metric's number in the scorecard it was ported from (D1 to D18), kept so a history
    /// recorded there can be read against this one.
    #[must_use]
    pub const fn origin(self) -> &'static str {
        match self {
            Self::TokenClones => "D1",
            Self::WindowClones => "D2",
            Self::ComplexFunctions => "D3",
            Self::LargeFiles => "D4",
            Self::Hotspots => "D5",
            Self::IssueCitations => "D6",
            Self::ConfigComments => "D7",
            Self::DocWords => "D8",
            Self::AgentFileWords => "D9",
            Self::StaleDocPaths => "D10",
            Self::ToolingRatio => "D11",
            Self::FlakeChecks => "D13",
            Self::ProcessCommits => "D14",
            Self::CiMinutes => "D15",
            Self::Orphans => "D16",
            Self::Suppressions => "D17",
        }
    }

    /// What the metric counts, and the unit of its value.
    #[must_use]
    pub const fn definition(self) -> &'static str {
        match self {
            Self::TokenClones => {
                "% of in-scope Rust and Python lines inside a copy at least the configured \
                 number of tokens long, exact token for token"
            }
            Self::WindowClones => {
                "% of lines, per configured language family, inside a whitespace-normalized \
                 window that repeats"
            }
            Self::ComplexFunctions => {
                "% of code function lines (lizard's NLOC) in functions over the complexity threshold"
            }
            Self::LargeFiles => {
                "% of nonblank sized-file lines in files over the large-file threshold"
            }
            Self::Hotspots => {
                "code files both changed often in the window and high in summed complexity"
            }
            Self::IssueCitations => {
                "% of code comment lines citing an issue number (# and one to five digits)"
            }
            Self::ConfigComments => "comment lines per other nonblank line in build configuration",
            Self::DocWords => "words in current-state documentation",
            Self::AgentFileWords => "words in the files every agent session loads",
            Self::StaleDocPaths => {
                "% of backticked repository paths in current-state documentation that do not exist"
            }
            Self::ToolingRatio => "nonblank tooling lines per product line",
            Self::FlakeChecks => "attributes of the flake's checks for the configured system",
            Self::ProcessCommits => "% of the window's commits that touch no product path",
            Self::CiMinutes => {
                "median wall minutes of the configured workflow's last 100 green pull request \
                 runs finished by the commit time"
            }
            Self::Orphans => {
                "unused crates, confident dead Python, and just recipes and scripts nothing \
                 references"
            }
            Self::Suppressions => {
                "#[allow(, # noqa and type: ignore per 10,000 nonblank code lines"
            }
        }
    }

    /// What a rising value is a sign of.
    #[must_use]
    pub const fn catches(self) -> &'static str {
        match self {
            Self::TokenClones => "code copied instead of shared",
            Self::WindowClones => "copies outside the code",
            Self::ComplexFunctions => "branching too deep to test or follow",
            Self::LargeFiles => "files too big to hold in your head",
            Self::Hotspots => "complexity where the changes are",
            Self::IssueCitations => "comments narrating history",
            Self::ConfigComments => "configuration buried in prose",
            Self::DocWords => "prose nobody can keep true",
            Self::AgentFileWords => "per-session reading cost",
            Self::StaleDocPaths => "documentation rot",
            Self::ToolingRatio => "tooling outgrowing the product",
            Self::FlakeChecks => "gates piling up faster than they retire",
            Self::ProcessCommits => "effort spent on process",
            Self::CiMinutes => "a slower wait for every change",
            Self::Orphans => "code and tooling nobody calls",
            Self::Suppressions => "findings silenced, not fixed",
        }
    }

    #[must_use]
    pub const fn default_band(self) -> Band {
        let (green, red, weight) = match self {
            Self::TokenClones => (1.0, 6.0, 8),
            Self::WindowClones => (5.0, 25.0, 5),
            Self::ComplexFunctions => (10.0, 50.0, 7),
            Self::LargeFiles => (15.0, 70.0, 6),
            Self::Hotspots => (0.0, 20.0, 7),
            Self::IssueCitations => (2.0, 20.0, 5),
            Self::ConfigComments => (0.3, 2.5, 4),
            Self::DocWords => (60_000.0, 400_000.0, 3),
            Self::AgentFileWords => (1_000.0, 5_000.0, 2),
            Self::StaleDocPaths => (1.0, 10.0, 3),
            Self::ToolingRatio => (0.25, 1.25, 5),
            Self::FlakeChecks => (60.0, 250.0, 3),
            Self::ProcessCommits => (15.0, 50.0, 4),
            Self::CiMinutes => (10.0, 45.0, 3),
            Self::Orphans => (0.0, 20.0, 1),
            Self::Suppressions => (3.0, 15.0, 1),
        };
        Band { green, red, weight }
    }
}
