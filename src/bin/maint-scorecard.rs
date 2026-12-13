//! `maint-scorecard measure`, `maint-scorecard report` and `maint-scorecard defaults`.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use maint_scorecard::config::Config;
use maint_scorecard::measure::{self, Measurement};
use maint_scorecard::report::{self, Limits};

#[derive(Parser)]
#[command(
    version,
    about = "An advisory maintainability scorecard for a git repository"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Measure one commit and write OUT/measure.json.
    Measure {
        /// The repository to read.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// The commit to measure.
        #[arg(long, default_value = "HEAD")]
        rev: String,
        /// A configuration file on disk, used in place of the commit's own maint-scorecard.toml.
        #[arg(long)]
        config: Option<PathBuf>,
        /// The directory measure.json is written to.
        #[arg(long)]
        out: PathBuf,
    },
    /// Write one self-contained HTML page over the stored runs in RUNS.
    Report {
        /// A directory holding one subdirectory per run, each with its measure.json.
        #[arg(long)]
        runs: PathBuf,
        /// The HTML file to write.
        #[arg(long)]
        out: PathBuf,
        /// Refuse a runs directory holding more runs than this.
        #[arg(long, default_value_t = Limits::default().max_runs, value_parser = clap::value_parser!(u32).range(1..))]
        max_runs: u32,
        /// Refuse a measure.json larger than this many bytes.
        #[arg(long, default_value_t = Limits::default().max_measure_bytes, value_parser = clap::value_parser!(u64).range(1..))]
        max_measure_bytes: u64,
    },
    /// Print the default configuration, a starting maint-scorecard.toml.
    Defaults,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("maint-scorecard: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Measure {
            repo,
            rev,
            config,
            out,
        } => {
            let value = measure::measure(&repo, &rev, config.as_deref())?;
            std::fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;
            let path = out.join("measure.json");
            let json = serde_json::to_string_pretty(&value)?;
            std::fs::write(&path, json + "\n")
                .with_context(|| format!("writing {}", path.display()))?;
            print!("{}", summary(&value));
            Ok(())
        }
        Command::Report {
            runs,
            out,
            max_runs,
            max_measure_bytes,
        } => {
            let limits = Limits {
                max_runs,
                max_measure_bytes,
            };
            let page = report::report(&runs, limits)?;
            std::fs::write(&out, page).with_context(|| format!("writing {}", out.display()))?;
            println!("wrote {}", out.display());
            Ok(())
        }
        Command::Defaults => {
            print!("{}", Config::default().to_toml()?);
            Ok(())
        }
    }
}

fn summary(value: &Measurement) -> String {
    let shown = |n: Option<f64>| n.map_or_else(|| "none".to_owned(), |n| n.to_string());
    let mut lines: Vec<String> = value
        .metrics
        .iter()
        .map(|row| {
            format!(
                "{:<17} {:>12}  score {:>5}  weight {}",
                row.id,
                shown(row.value),
                shown(row.score),
                row.weight
            )
        })
        .collect();
    let missing = if value.missing.is_empty() {
        "none".to_owned()
    } else {
        value.missing.join(", ")
    };
    lines.push(format!(
        "score {} (partial {} over weight {}/{}) at {}; missing {missing}",
        shown(value.score),
        shown(value.partial_score),
        value.weight_measured,
        value.weight_enabled,
        value.rev.get(..10).unwrap_or(&value.rev),
    ));
    lines.join("\n") + "\n"
}
