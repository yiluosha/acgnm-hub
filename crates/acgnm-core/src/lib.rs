//! ACGNM core: library data model, scanning, ratings, comments, providers and episode tracking.
//! UI-agnostic; the Tauri app and LAN sharing sit on top of it. `read` is the Reader's part.

pub mod anchors;
pub mod api;
pub mod db;
pub mod folders;
pub mod library;
pub mod meta;
pub mod model;
pub mod parse;
pub mod paths;
pub mod probe;
pub mod provider;
pub mod read;
pub mod scan;
pub mod settings;
pub mod sync;
pub mod tracker;

pub use library::Store;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod sync_tests;
