//! LAN sharing in the app: what the server needs from the UI files and settings, and keeping the computer
//! awake while a tablet is watching.

use crate::state::{AppState, Paths};
use acgnm_core::read::Shelf;
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Settings the tablet follows. Nothing with a path in it.
const SHARED_SETTINGS: &[&str] = &[
    "player.autoNext",
    "player.autoNextDelay",
    "player.autoSkipIntro",
    "player.resume",
    "player.rememberSpeed",
    "player.defaultSpeed",
    "player.maxSpeed",
    "player.seekSmall",
    "player.seekLarge",
    "player.showMarks",
    "ui.theme",
    "ui.accent",
    "ui.cardSize",
];

pub struct AppHost {
    app: AppHandle,
    covers: PathBuf,
    shelf: Arc<Shelf>,
    /// Tauri answers unknown paths with index.html, so known ones are listed first.
    assets: HashSet<String>,
}

impl AppHost {
    pub fn new(app: &AppHandle, paths: &Paths, shelf: Arc<Shelf>) -> Self {
        let assets = app.asset_resolver().iter().map(|(k, _)| k.trim_start_matches('/').to_string()).collect();
        AppHost { app: app.clone(), covers: paths.covers_dir.clone(), shelf, assets }
    }
}

impl acgnm_share::Host for AppHost {
    fn asset(&self, path: &str) -> Option<Vec<u8>> {
        self.assets.contains(path).then(|| self.app.asset_resolver().get(path.to_string())).flatten().map(|a| a.bytes)
    }
    fn covers_dir(&self) -> PathBuf {
        self.covers.clone()
    }
    fn shelf(&self) -> Arc<Shelf> {
        self.shelf.clone()
    }
    fn settings(&self) -> Value {
        let all = self.app.state::<AppState>().settings();
        Value::Object(all.as_object().into_iter().flatten().filter(|(k, _)| SHARED_SETTINGS.contains(&k.as_str()) || (k.starts_with("reader.") && *k != "reader.folders")).map(|(k, v)| (k.clone(), v.clone())).collect())
    }
    fn changed(&self, method: &str) {
        let _ = self.app.emit("library-changed", json!({ "method": method }));
    }
    fn devices_changed(&self) {
        let _ = self.app.emit("share", json!({}));
    }
}

fn start(st: &AppState) -> Result<u16> {
    st.share.start(st.setting("share.port").as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p >= 1024).unwrap_or(acgnm_share::DEFAULT_PORT))
}

/// Sharing stays as the user left it.
pub fn init(app: AppHandle) {
    std::thread::spawn(move || {
        let st = app.state::<AppState>();
        if st.setting("share.enabled").as_bool() == Some(true) {
            if let Err(e) = start(&st) {
                log::warn!("sharing didn't start: {e:#}");
            }
            let _ = app.emit("share", json!({}));
        }
        loop {
            std::thread::sleep(Duration::from_secs(30));
            if st.share.is_streaming() {
                stay_awake();
            }
        }
    });
}

/// Restarts Windows' idle countdown once, so an episode isn't cut off by sleep. Closing the lid still sleeps.
fn stay_awake() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_SYSTEM_REQUIRED};
        SetThreadExecutionState(ES_SYSTEM_REQUIRED);
    }
}

pub fn set(st: &AppState, on: bool) -> Result<Value> {
    if on {
        start(st)?;
    } else {
        st.share.stop();
    }
    st.store().set_setting("share.enabled", &json!(on))?;
    st.share.status()
}
