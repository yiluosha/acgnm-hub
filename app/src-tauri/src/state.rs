use acgnm_core::provider::{Providers, Tools};
use acgnm_core::read::Shelf;
use acgnm_core::{db, Store};
use anyhow::Result;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, TryLockError};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

pub struct Paths {
    pub data_dir: PathBuf,
    pub covers_dir: PathBuf,
    pub bin_dir: Option<PathBuf>,
    pub plugin_dirs: Vec<PathBuf>,
    pub screenshots_dir: PathBuf,
    pub default_downloads: PathBuf,
}

pub struct AppState {
    store: Arc<Mutex<Store>>,
    pub share: acgnm_share::Share,
    /// Opened comics, novels and pictures.
    pub shelf: Arc<Shelf>,
    pub providers: RwLock<Arc<Providers>>,
    pub paths: Paths,
    pub player: crate::player::PlayerState,
}

impl AppState {
    pub fn init(app: &AppHandle) -> Result<Self> {
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        // Portable mode: a `portable` file next to the exe keeps all data beside it.
        let data_dir = if exe_dir.join("portable").exists() || exe_dir.join("portable.txt").exists() {
            exe_dir.join("data")
        } else {
            app.path().app_data_dir()?
        };
        std::fs::create_dir_all(&data_dir)?;
        let covers_dir = data_dir.join("covers");
        std::fs::create_dir_all(&covers_dir)?;
        let resource_dir = app.path().resource_dir().ok();
        let bin_dir = [Some(exe_dir.join("bin")), resource_dir.as_ref().map(|r| r.join("bin"))]
            .into_iter()
            .flatten()
            .find(|d| d.join(if cfg!(windows) { "mpv.exe" } else { "mpv" }).exists() || d.join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" }).exists());
        let mut plugin_dirs = vec![data_dir.join("plugins"), exe_dir.join("plugins")];
        if let Some(r) = &resource_dir {
            plugin_dirs.push(r.join("plugins"));
        }
        let plugin_dirs = acgnm_core::paths::unique(plugin_dirs); // the resource folder is the program folder on Windows
        let videos = app.path().video_dir().unwrap_or_else(|_| data_dir.clone());
        let paths = Paths {
            covers_dir,
            bin_dir: bin_dir.clone(),
            plugin_dirs: plugin_dirs.clone(),
            screenshots_dir: app.path().picture_dir().unwrap_or_else(|_| data_dir.clone()).join("ACGNM Screenshots"),
            default_downloads: videos.join("ACGNM"),
            data_dir: data_dir.clone(),
        };
        let db_path = data_dir.join("library.db");
        let mut store = Store::new(db::open(&db_path)?);
        store.covers_dir = Some(paths.covers_dir.clone());
        let store = Arc::new(Mutex::new(store));
        let shelf = Arc::new(Shelf::new(data_dir.join("cache")));
        let share = acgnm_share::Share::new(Arc::new(crate::share::AppHost::new(app, &paths, shelf.clone())), store.clone(), db_path);
        let providers = Providers::new(Tools::discover(bin_dir.as_deref()), &plugin_dirs);
        let st = AppState { store, share, shelf, providers: RwLock::new(Arc::new(providers)), paths, player: Default::default() };
        st.apply_rules();
        Ok(st)
    }

    /// Let go of the library when the app exits, so that `library.db` alone is complete.
    pub fn close(&self) {
        self.share.stop();
        if let Some(mut s) = self.store_within(Duration::from_secs(5)) {
            return log_err(db::close(&mut s.conn));
        }
        // A long folder scan has the library: put what is saved so far into the file without waiting for it.
        log_err(db::open_read_only(&self.paths.data_dir.join("library.db")).and_then(|mut c| db::close(&mut c)));
    }

    /// Copy the settings that change library behaviour into the store.
    pub fn apply_rules(&self) {
        let s = self.settings();
        let d = acgnm_core::library::Rules::default();
        let rules = acgnm_core::library::Rules {
            finish_percent: s["player.finishedPercent"].as_f64().unwrap_or(d.finish_percent).clamp(50.0, 100.0),
            finish_tail_secs: s["player.finishedTailSeconds"].as_f64().unwrap_or(d.finish_tail_secs).clamp(0.0, 900.0),
            auto_status: s["library.autoStatus"].as_bool().unwrap_or(d.auto_status),
        };
        self.store().rules = rules;
    }

    /// The library, unless something long like a folder scan keeps it for more than `wait`.
    pub fn store_within(&self, wait: Duration) -> Option<MutexGuard<'_, Store>> {
        let until = Instant::now() + wait;
        loop {
            match self.store.try_lock() {
                Ok(s) => return Some(s),
                Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
                Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                Err(TryLockError::WouldBlock) => return None,
            }
        }
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn providers(&self) -> Arc<Providers> {
        self.providers.read().map(|p| p.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    pub fn reload_providers(&self) {
        let p = Providers::new(Tools::discover(self.paths.bin_dir.as_deref()), &self.paths.plugin_dirs);
        if let Ok(mut w) = self.providers.write() {
            *w = Arc::new(p);
        }
    }

    pub fn settings(&self) -> Value {
        let stored = self.store().all_settings().unwrap_or_default();
        acgnm_core::settings::merge(default_settings(&self.paths), stored)
    }

    /// Scan options from settings.
    pub fn scan_options(&self, mark_new: bool) -> acgnm_core::scan::ScanOptions {
        let s = self.settings();
        acgnm_core::scan::ScanOptions {
            mark_new,
            new_work_status: s["library.newWorkStatus"].as_str().unwrap_or("inbox").to_string(),
            clean_missing: s["library.autoCleanMissing"].as_bool().unwrap_or(false),
        }
    }

    pub fn setting(&self, key: &str) -> Value {
        self.settings().get(key).cloned().unwrap_or(Value::Null)
    }
}

fn log_err(r: Result<()>) {
    if let Err(e) = r {
        log::warn!("closing the library failed: {e:#}");
    }
}

pub fn default_settings(paths: &Paths) -> Value {
    json!({
        "library.folders": [],
        "library.newWorkStatus": "inbox",
        "library.autoCleanMissing": false,
        "library.autoStatus": true,
        "player.finishedPercent": 92,
        "player.finishedTailSeconds": 90,
        "player.autoNext": false,
        "player.resume": true,
        "player.rememberSpeed": true,
        "player.showMarks": true,
        "player.clickToPause": true,
        "player.dblClickFullscreen": true,
        "player.wheelVolume": true,
        "player.autoHideControls": true,
        "player.autoNextDelay": 5,
        "player.autoSkipIntro": false,
        "player.defaultSpeed": 1.0,
        "player.maxSpeed": 4.0,
        "player.volume": 80,
        "player.seekSmall": 5,
        "player.seekLarge": 10,
        "player.embed": cfg!(windows),
        "player.hwdec": "auto-safe",
        "player.extraArgs": "",
        "tracker.mode": "startup",
        "tracker.intervalMinutes": 60,
        "tracker.scanFolders": true,
        "tracker.notify": true,
        "tracker.downloadDir": paths.default_downloads.to_string_lossy(),
        "ui.theme": "dark",
        "ui.accent": "#7c9cff",
        "ui.cardSize": "m",
        "reader.folders": [],
        "reader.comicMode": "auto",
        "reader.comicDir": "rtl",
        "reader.comicFit": "page",
        "reader.coverAlone": true,
        "reader.gap": 0,
        "reader.background": "black",
        "reader.wheelTurns": true,
        "reader.clickZones": true,
        "reader.autoHide": true,
        "reader.animate": true,
        "reader.resume": true,
        "reader.autoNext": false,
        "reader.showMarks": true,
        "reader.novelSize": 18,
        "reader.novelLine": 1.9,
        "reader.novelWidth": 760,
        "reader.novelFont": "serif",
        "reader.novelTheme": "app",
        "reader.novelVertical": false,
        "reader.novelRuby": true,
        "reader.bilingual": "side",
        "share.enabled": false,
        "share.port": acgnm_share::DEFAULT_PORT,
        "shortcuts": {}
    })
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("avif") => "image/avif",
        _ => "application/octet-stream",
    }
}

/// `acgnm://localhost/…` (Windows: `http://acgnm.localhost/…`): images only. `cover/<file>`,
/// `thumb/<media uid>/<page>` (small) and `read/<media id>/page/<page>` (as in the file). Files are named by
/// their id in the library, never by path.
pub fn serve_asset(app: &AppHandle, req: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    let not_found = || tauri::http::Response::builder().status(404).body(Vec::new()).unwrap();
    let Some(st) = app.try_state::<AppState>() else { return not_found() };
    let path = req.uri().path();
    if let Some((small, media, page)) = acgnm_core::read::picture_path(path) {
        // Looked up first, so the library isn't held while a big file is read.
        let m = match (small, media.parse()) {
            (true, _) => st.store().media_by_uid(media),
            (false, Ok(id)) => st.store().get_media(id),
            _ => return not_found(),
        };
        let r = m.and_then(|m| if small { st.shelf.thumb(&m, page) } else { st.shelf.picture(&m, page) });
        return match r {
            Ok((bytes, mime)) => tauri::http::Response::builder()
                .header("Content-Type", mime)
                .header("X-Content-Type-Options", "nosniff")
                // Page addresses carry the file's version (?v=), thumbnails don't.
                .header("Cache-Control", if small { "max-age=600" } else { "max-age=86400, immutable" })
                .body(bytes)
                .unwrap(),
            Err(_) => not_found(),
        };
    }
    let Some(name) = path.strip_prefix("/cover/") else { return not_found() };
    let name = percent_decode(name);
    if name.contains("..") || name.contains('/') || name.contains('\\') {
        return not_found();
    }
    let file = st.paths.covers_dir.join(&name);
    match std::fs::read(&file) {
        Ok(bytes) => tauri::http::Response::builder()
            .header("Content-Type", mime(&file))
            .header("Cache-Control", "max-age=31536000, immutable")
            .body(bytes)
            .unwrap(),
        Err(_) => not_found(),
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            // By bytes: cutting the text there could split a character.
            if let Some(v) = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
