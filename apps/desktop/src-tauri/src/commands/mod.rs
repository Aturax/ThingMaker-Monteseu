//! Narrow renderer-facing API (spec section 20.1).
//!
//! Every command returns a result or a `DesktopError` exactly once. Inputs are
//! validated in Rust even though the TypeScript client is typed.

pub mod app;
pub mod crew;
pub mod screen;
pub mod web;
pub mod screen_stream;
pub mod screen_tools;
pub mod suggestions;
pub mod voice;
pub mod artifacts;
pub mod attachments;
pub mod catalogs;
pub mod delegation;
pub mod continuity;
pub mod forks;
pub mod git;
pub mod mcp;
pub mod member_resources;
pub mod odyssey;
pub mod open_jobs;
pub mod providers;
pub mod review;
pub mod runtime_env;
pub mod session;
pub mod skills;
pub mod artifact_view;
pub mod bigthing;
pub mod support;
pub mod terminal;
pub mod ultrareview;
pub mod local;
pub mod local_images;
#[cfg(windows)]
mod local_mcp;
pub mod accounts;
pub mod update;
pub mod workspace;
pub mod rename;
pub mod wipe;
pub mod quick;

use thingmaker_supervisor::DesktopError;

pub type CommandResult<T> = Result<T, DesktopError>;

pub(crate) fn storage_error(error: thingmaker_supervisor::storage::StorageError) -> DesktopError {
    use thingmaker_supervisor::storage::StorageError;
    match error {
        StorageError::Conflict(message) => DesktopError::conflict(message),
        StorageError::NotFound(message) => DesktopError::not_ready(message),
        StorageError::NewerSchema { .. } => DesktopError::unsupported(error.to_string()),
        other => DesktopError::io(other.to_string()),
    }
}
