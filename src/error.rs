//! The one error type: a reading the tool cannot stand behind.
//!
//! A failed tool, a shallow history or a malformed configuration is a refusal, never a zero.
//! A metric that reads as zero is a claim about the repository; a refusal is a claim about the
//! measurement, and the two must never be confused.

use std::io;

#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error("{program} could not start: {source}")]
    Spawn { program: String, source: io::Error },

    #[error("{program} {args} exited {code}: {stderr}")]
    Exit {
        program: String,
        args: String,
        code: String,
        stderr: String,
    },

    #[error("{program} {args} ran past {seconds}s and was stopped")]
    Timeout {
        program: String,
        args: String,
        seconds: u64,
    },

    #[error("{program} {args} wrote more than {limit} bytes and was stopped")]
    OutputTooLarge {
        program: String,
        args: String,
        limit: u64,
    },

    #[error("{program} {args}: {source}")]
    Pipe {
        program: String,
        args: String,
        source: io::Error,
    },

    /// A tool's output this tool cannot read, or an exit status its output contradicts. The
    /// detail starts with what the tool did, such as `printed` or `exited`.
    #[error("{program} {detail}")]
    ToolOutput {
        program: &'static str,
        detail: String,
    },

    #[error("git {what}: {detail}")]
    GitOutput { what: &'static str, detail: String },

    #[error(
        "the history is shallow inside the {days} days before {sha}: run git fetch --unshallow"
    )]
    ShallowHistory { days: u32, sha: String },

    #[error("the tree at {sha} holds {bytes} bytes of regular files, above the {limit} byte bound")]
    TreeTooLarge { sha: String, bytes: u64, limit: u64 },

    #[error("the {language} grammar built into this tool does not load: {detail}")]
    Grammar {
        language: &'static str,
        detail: String,
    },

    #[error("configuration {origin}: {message}")]
    Config { origin: String, message: String },

    #[error("{path}: {source}")]
    Io { path: String, source: io::Error },

    #[error("stored runs {path}: {message}")]
    Runs { path: String, message: String },
}
