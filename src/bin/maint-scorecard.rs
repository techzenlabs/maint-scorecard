//! `maint-scorecard measure` and `maint-scorecard defaults`.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use maint_scorecard::config::Config;
use maint_scorecard::measure::{self, Measurement};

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
