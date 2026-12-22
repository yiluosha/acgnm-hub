//! Background job for 自動抓新集數: rescans library folders and checks subscriptions on an interval.

use crate::state::AppState;
use acgnm_core::read::scan::{scan_reading_with, ReadFolder};
use acgnm_core::scan::{scan_with, ScanReport};
use acgnm_core::tracker::{self, Subscription};
use anyhow::Result;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

static RUNNING: AtomicBool = AtomicBool::new(false);

pub fn start(app: AppHandle) {
    std::thread::Builder::new()
        .name("tracker".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(8));
            // Modes: "startup" = check once when the app opens (default), "interval" = also every N minutes
            // while the app is open, "manual" = only when asked. Nothing runs when the app is closed.
            let mut last_run: Option<Instant> = None;
            loop {
                let st = app.state::<AppState>();
                let mode = st.setting("tracker.mode").as_str().unwrap_or("startup").to_string();
                let every = st.setting("tracker.intervalMinutes").as_u64().unwrap_or(60).max(5);
                let due = match (mode.as_str(), last_run) {
                    ("manual", _) => false,
                    (_, None) => true,
                    ("interval", Some(t)) => t.elapsed() >= Duration::from_secs(every * 60),
                    _ => false,
                };
                if due {
                    last_run = Some(Instant::now());
                    if let Err(e) = run_all(&app, true) {
                        log::warn!("tracker run failed: {e:#}");
                    }
                }
                std::thread::sleep(Duration::from_secs(30));
            }
        })
        .ok();
}

/// Rescan folders and check every enabled subscription. Returns a summary for the UI.
pub fn run_all(app: &AppHandle, background: bool) -> Result<Value> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Ok(json!({ "busy": true }));
    }
    let res = run_inner(app, background);
    if res.is_err() {
        // Otherwise the page would show a check that never ends.
        let _ = app.emit("tracker", json!({ "type": "done", "summary": null }));
    }
    RUNNING.store(false, Ordering::SeqCst);
    res
}

fn run_inner(app: &AppHandle, background: bool) -> Result<Value> {
    let st = app.state::<AppState>();
    let _ = app.emit("tracker", json!({ "type": "start" }));
    let mut new_lines: Vec<String> = vec![];
    let mut scan_report = Value::Null;
    if st.setting("tracker.scanFolders").as_bool().unwrap_or(true) {
        if !folders(&st).is_empty() || !read_folders(&st).is_empty() {
            let rep = scan_all(&st, true)?;
            for ne in &rep.new_episodes {
                new_lines.push(format!("{} {}", ne.work_title, ne.label));
            }
            scan_report = serde_json::to_value(&rep)?;
        }
    }
    let subs: Vec<Subscription> = st.store().list_subscriptions(None)?.into_iter().filter(|s| s.enabled).collect();
    let mut checked = vec![];
    for sub in subs {
        checked.push(check_one(app, &sub, &mut new_lines));
    }
    let summary = json!({ "scan": scan_report, "subscriptions": checked, "newCount": new_lines.len(), "new": new_lines });
    if background && !new_lines.is_empty() && st.setting("tracker.notify").as_bool().unwrap_or(true) {
        let body = if new_lines.len() <= 3 { new_lines.join("\n") } else { format!("{}\n…等 {} 項", new_lines[..3].join("\n"), new_lines.len()) };
        let _ = app.notification().builder().title("有新內容").body(body).show();
    }
    let _ = app.emit("tracker", json!({ "type": "done", "summary": summary }));
    Ok(summary)
}

pub fn folders(st: &AppState) -> Vec<PathBuf> {
    st.setting("library.folders")
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).map(PathBuf::from).collect())
        .unwrap_or_default()
}

/// Folders with comics, novels and illustrations, and how each is read.
pub fn read_folders(st: &AppState) -> Vec<ReadFolder> {
    serde_json::from_value(st.setting("reader.folders")).unwrap_or_default()
}

pub fn scan_reading(st: &AppState, folders: &[ReadFolder], mark_new: bool) -> Result<ScanReport> {
    let opts = st.scan_options(mark_new);
    scan_reading_with(&|f| f(&st.store()), folders, &opts)
}

/// Videos and everything the Reader opens.
pub fn scan_all(st: &AppState, mark_new: bool) -> Result<ScanReport> {
    let opts = st.scan_options(mark_new);
    let videos = folders(st); // before the library is locked: reading settings locks it too
    let mut rep = scan_with(&st.store(), &videos, &opts)?;
    rep.merge(scan_reading(st, &read_folders(st), mark_new)?);
    Ok(rep)
}

pub fn check_one(app: &AppHandle, sub: &Subscription, new_lines: &mut Vec<String>) -> Value {
    let st = app.state::<AppState>();
    let providers = st.providers();
    // Network work happens without holding the library lock.
    let fetched = tracker::fetch(&providers, sub);
    let items = match fetched {
        Ok(i) => i,
        Err(e) => {
            let _ = tracker::record_error(&st.store(), sub.id, &format!("{e:#}"));
            return json!({ "id": sub.id, "error": format!("{e:#}") });
        }
    };
    let rep = match tracker::apply(&st.store(), sub, items) {
        Ok(r) => r,
        Err(e) => return json!({ "id": sub.id, "error": format!("{e:#}") }),
    };
    for it in &rep.new_items {
        new_lines.push(format!("{} {}", it.work_title, it.episode.map(|e| format!("第 {} 集", acgnm_core::library::fmt_num(e))).unwrap_or_else(|| it.title.clone())));
    }
    for url in &rep.open_urls {
        let _ = app.opener().open_url(url, None::<&str>);
    }
    if sub.action == "download" {
        for it in rep.new_items.iter().filter(|i| i.status == "new") {
            let _ = download_item(app, it.id);
        }
    }
    serde_json::to_value(&rep).unwrap_or(Value::Null)
}

pub fn download_item(app: &AppHandle, item_id: i64) -> Result<i64> {
    let st = app.state::<AppState>();
    let (item, sub) = {
        let s = st.store();
        let item = s.get_feed_item(item_id)?;
        let sub = s.get_subscription(item.subscription_id)?;
        (item, sub)
    };
    let providers = st.providers();
    let provider = providers.get(&sub.provider).or_else(|_| providers.for_url(&item.url))?;
    let root = st.setting("tracker.downloadDir").as_str().map(PathBuf::from).unwrap_or_else(|| st.paths.default_downloads.clone());
    let dir = tracker::download_dir(&sub, &root);
    let _ = app.emit("tracker", json!({ "type": "download-start", "id": item_id, "title": item.title }));
    let remote = acgnm_core::provider::RemoteItem { guid: item.guid.clone(), title: item.title.clone(), url: item.url.clone(), episode: item.episode, ..Default::default() };
    match provider.download(&remote, &dir) {
        Ok(path) => {
            let mid = tracker::file_download(&st.store(), item_id, &path)?;
            let _ = app.emit("tracker", json!({ "type": "download-done", "id": item_id, "mediaId": mid }));
            Ok(mid)
        }
        Err(e) => {
            let _ = st.store().set_feed_item_status(item_id, "failed");
            let _ = app.emit("tracker", json!({ "type": "download-failed", "id": item_id, "error": format!("{e:#}") }));
            Err(e)
        }
    }
}
