//! High-level archive operations used by applications and the `zarc` CLI.
//! The CLI owns argument parsing and terminal UI; all archival logic
//! is implemented here.

pub mod add;
mod archive_input;
pub mod check;
mod commit_details;
mod commit_selection;
pub mod common;
pub mod create;
pub mod diff;
#[cfg(feature = "foreign-archives")]
pub mod export;
pub mod extract;
mod extraction_checksum;
pub mod filters;
pub mod grep;
pub mod info;
pub mod join;
pub mod list;
pub mod meta;
pub mod pipeline;
mod recovery;
pub mod remove;
pub mod remove_commits;
mod select_commits;
mod stream;
pub mod transform;
pub mod undo;
mod worker_priority;

#[cfg(all(test, feature = "foreign-archives", feature = "encryption"))]
mod coverage_tests;

pub use add::*;
pub use archive_input::{InputArchivePasswords, is_supported_import_archive};
pub use check::*;
pub use commit_details::{
    COMMIT_DESCRIPTION_MAX_CHARS, COMMIT_DESCRIPTION_MAX_LINE_CHARS, COMMIT_DESCRIPTION_MAX_LINES,
    CommitDetails, CommitDetailsUpdate, CommitField, is_valid_commit_description,
};
pub use commit_selection::CommitSelection;
pub use common::*;
pub use create::*;
pub use diff::*;
#[cfg(feature = "foreign-archives")]
pub use export::*;
pub use extract::*;
pub use extraction_checksum::extraction_needs_checksum_recheck;
pub use filters::*;
pub use grep::*;
pub use info::*;
pub use join::*;
pub use list::*;
pub use meta::*;
pub use pipeline::*;
pub use recovery::*;
pub use remove::*;
pub use remove_commits::*;
pub use select_commits::*;
pub use stream::*;
pub use transform::*;
pub use undo::*;
