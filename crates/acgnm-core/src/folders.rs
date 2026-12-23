//! The folders the library is made of, as settings name them, and scanning all of them.

use crate::read::scan::{scan_reading_with, ReadFolder};
use crate::read::{ask, WithStore};
use crate::scan::{scan_with, ScanOptions, ScanReport};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::path::PathBuf;

pub fn videos(settings: &Value) -> Vec<PathBuf> {
    settings["library.folders"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(PathBuf::from).collect()
}

/// Folders with comics, novels and illustrations, and how each is read.
pub fn reading(settings: &Value) -> Vec<ReadFolder> {
    serde_json::from_value(settings["reader.folders"].clone()).unwrap_or_default()
}

fn options(settings: &Value, mark_new: bool) -> ScanOptions {
    ScanOptions {
        mark_new,
        new_work_status: settings["library.newWorkStatus"].as_str().unwrap_or("inbox").to_string(),
        clean_missing: settings["library.autoCleanMissing"].as_bool().unwrap_or(false),
    }
}

/// Videos and everything the Reader opens.
pub fn scan_all(store: WithStore, settings: &Value, mark_new: bool) -> Result<ScanReport> {
    let opts = options(settings, mark_new);
    let mut rep = ask(store, |s| scan_with(s, &videos(settings), &opts))?;
    rep.merge(scan_reading_with(store, &reading(settings), &opts)?);
    Ok(rep)
}

pub fn add_videos(store: WithStore, settings: &Value, path: PathBuf) -> Result<Value> {
    let mut all = videos(settings);
    if !all.contains(&path) {
        all.push(path.clone());
    }
    let rep = ask(store, |s| {
        s.set_setting("library.folders", &json!(all))?;
        // Adding a folder (again) asks for everything in it, also what was removed from the library before.
        s.unhide_under(&path)?;
        scan_with(s, &[path], &options(settings, false))
    })?;
    Ok(json!({ "folders": all, "report": rep }))
}

/// Checked before a folder is picked, and by `add_reading`.
pub fn check_kind(kind: &str) -> Result<()> {
    if !matches!(kind, "comic" | "novel" | "illustration") {
        bail!("請選擇漫畫、小說或插畫");
    }
    Ok(())
}

pub fn add_reading(store: WithStore, settings: &Value, folder: ReadFolder) -> Result<Value> {
    check_kind(&folder.kind)?;
    let mut all = reading(settings);
    all.retain(|x| x.path != folder.path);
    all.push(folder.clone());
    ask(store, |s| s.set_setting("reader.folders", &json!(all)))?;
    let rep = scan_reading_with(store, &[folder], &options(settings, false))?;
    Ok(json!({ "folders": all, "report": rep }))
}
