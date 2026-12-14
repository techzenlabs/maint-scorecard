//! An advisory maintainability scorecard for a git repository.
//!
//! `measure` reads one commit's tree and the history before it, and scores each metric linearly
//! between a green and a red value. It is a measurement to watch over time, not a gate: nothing
//! here fails a build because a number moved.

pub mod clones;
pub mod config;
pub mod disk;
pub mod error;
mod git;
pub mod history;
pub mod lizard;
pub mod measure;
pub mod metric;
pub mod outside;
mod process;
pub mod readings;
pub mod report;
pub mod tokens;
pub mod tree;

pub use error::Refusal;
