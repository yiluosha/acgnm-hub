use crate::state::AppState;
use acgnm_mpv::{find_mpv, Event, Mpv, Options};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct PlayerState {
    pub mpv: Mutex<Option<Arc<Mpv>>>,
    pub now: Mutex<Option<NowPlaying>>,
    /// Videos opened together, in order: 上一集 and 下一集 move through them. Empty otherwise.
    queue: Mutex<Vec<i64>>,
    spawn_lock: Mutex<()>,
    /// Counts mpv processes, so the last words of an old one aren't taken for the current one's.
    spawned: AtomicU64,
    web_windows: Mutex<u32>,
    /// Main window handle mpv is embedded in (Windows), 0 when not embedded.
    #[allow(dead_code)]
    wid: std::sync::atomic::AtomicI64,
}

#[derive(Clone, Debug)]
pub struct NowPlaying {
    pub media_id: i64,
    pub position: f64,
    pub duration: Option<f64>,
    pub last_saved: Instant,
    pub loaded: bool,
    /// False for an address without a known title: mpv finds out when it loads.
    pub titled: bool,
    pub prev: Option<i64>,
    pub next: Option<i64>,
}

pub const OBSERVED: &[&str] = &[
    "time-pos",
    "duration",
    "pause",
    "volume",
    "mute",
    "speed",
    "eof-reached",
    "paused-for-cache",
    "cache-buffering-state",
    "demuxer-cache-time",
    "track-list",
    "chapter-list",
    "chapter",
    "aid",
    "sid",
    "secondary-sid",
    "sub-delay",
    "audio-delay",
    "media-title",
    "ab-loop-a",
    "ab-loop-b",
    "loop-file",
    "video-params",
    "idle-active",
    "seeking",
    "hwdec-current",
];

fn st(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

fn emit(app: &AppHandle, payload: Value) {
    let _ = app.emit("mpv", payload);
}

pub fn current_mpv(app: &AppHandle) -> Option<Arc<Mpv>> {
    st(app).player.mpv.lock().ok().and_then(|m| m.clone()).filter(|m| m.is_alive())
}

/// mpv for a command about what is playing. Never starts one: it would have nothing to play.
pub fn running(app: &AppHandle) -> Result<Arc<Mpv>> {
    current_mpv(app).ok_or_else(|| anyhow!("播放器沒有在播放"))
}

pub fn ensure_mpv(app: &AppHandle) -> Result<Arc<Mpv>> {
    if let Some(m) = current_mpv(app) {
        return Ok(m);
    }
    let state = st(app);
    let _guard = state.player.spawn_lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = current_mpv(app) {
        return Ok(m);
    }
    let settings = state.settings();
    let embed = settings["player.embed"].as_bool().unwrap_or(cfg!(windows));
    #[allow(unused_mut)]
    let mut wid = None;
    #[cfg(windows)]
    if embed {
        if let Some(w) = app.get_webview_window("main") {
            if let Ok(h) = w.hwnd() {
                wid = Some(h.0 as isize as i64);
            }
        }
    }
    let mut extra: Vec<String> = vec![format!("--hwdec={}", settings["player.hwdec"].as_str().unwrap_or("auto-safe"))];
    if !embed || wid.is_none() {
        // Separate mpv window: give it its own keyboard shortcuts and on-screen controls.
        extra.extend(
            ["--force-window=no", "--input-default-bindings=yes", "--input-vo-keyboard=yes", "--osc=yes", "--osd-level=1", "--title=${media-title} — ACGNM Hub"]
                .iter()
                .map(|s| s.to_string()),
        );
        let conf = state.paths.data_dir.join("mpv-input.conf");
        let _ = std::fs::write(&conf, include_str!("../../../player/input.conf"));
        extra.push(format!("--input-conf={}", conf.display()));
    }
    extra.extend(settings["player.extraArgs"].as_str().unwrap_or("").split_whitespace().map(String::from));
    let tools = state.providers().tools.clone();
    let opts = Options {
        mpv_path: find_mpv(state.paths.bin_dir.as_deref()),
        wid,
        ytdl_path: Some(tools.ytdlp.clone()),
        screenshot_dir: Some(state.paths.screenshots_dir.clone()),
        extra_args: extra,
        observe: OBSERVED.iter().map(|s| s.to_string()).collect(),
    };
    let h = app.clone();
    let last_tick = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(1)));
    let id = state.player.spawned.fetch_add(1, Ordering::SeqCst) + 1;
    let mpv = Mpv::spawn(opts, move |ev| {
        if st(&h).player.spawned.load(Ordering::SeqCst) == id {
            on_event(&h, &last_tick, ev)
        }
    })
    .map_err(|e| {
        anyhow!("{e:#}\n找不到或無法啟動 mpv。請確認 mpv.exe 在程式資料夾的 bin\\ 裡（安裝包內建），或已加入 PATH。")
    })?;
    let mpv = Arc::new(mpv);
    #[cfg(windows)]
    if let Some(w) = wid {
        state.player.wid.store(w, std::sync::atomic::Ordering::Relaxed);
        tame_video_window(app);
    }
    let vol = settings["player.volume"].as_f64().unwrap_or(80.0).clamp(0.0, 100.0);
    let _ = mpv.set_property("volume", json!(vol));
    let _ = mpv.set_property("speed", json!(settings["player.defaultSpeed"].as_f64().unwrap_or(1.0)));
    *state.player.mpv.lock().unwrap_or_else(|e| e.into_inner()) = Some(mpv.clone());
    emit(app, json!({ "type": "ready", "embedded": wid.is_some() }));
    Ok(mpv)
}

fn on_event(app: &AppHandle, last_tick: &Mutex<Instant>, ev: Event) {
    match ev {
        Event::Property { name, value } => {
            if name == "time-pos" {
                if let Some(pos) = value.as_f64() {
                    track_position(app, pos);
                }
                // ~8 updates/s is plenty; the UI interpolates between them.
                let mut t = last_tick.lock().unwrap_or_else(|e| e.into_inner());
                if t.elapsed() < Duration::from_millis(120) {
                    return;
                }
                *t = Instant::now();
            }
            match name.as_str() {
                "duration" => {
                    if let Some(d) = value.as_f64() {
                        let st = st(app);
                        let mut now = st.player.now.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(n) = now.as_mut() {
                            n.duration = Some(d);
                            let _ = st.store().update_media_meta(n.media_id, None, Some(d));
                        }
                    }
                }
                "pause" if value.as_bool() == Some(true) => save_now(app),
                "eof-reached" if value.as_bool() == Some(true) => {
                    save_now(app);
                    emit(app, json!({ "type": "eof" }));
                }
                "media-title" => learn_title(app, &value),
                _ => {}
            }
            emit(app, json!({ "type": "prop", "name": name, "value": value }));
        }
        Event::Event { name, data } => {
            if name == "client-message" {
                // Keys of the separate window that the app answers, see player/input.conf.
                if let (Some("acgnm"), Some(id)) = (data["args"][0].as_str(), data["args"][1].as_str()) {
                    window_key(app, id);
                }
                return;
            }
            if name == "file-loaded" {
                // `start` is a global option; clear it so the next file doesn't inherit the resume point.
                if let Some(m) = current_mpv(app) {
                    let _ = m.set_property("start", json!("none"));
                }
                if let Some(n) = st(app).player.now.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    n.loaded = true;
                }
                if let Some(t) = current_mpv(app).and_then(|m| m.get_property("media-title").ok()) {
                    learn_title(app, &t);
                }
            }
            if name == "end-file" {
                if let Some(reason) = data.get("reason").and_then(Value::as_str) {
                    if reason == "error" {
                        let msg = data.get("file_error").and_then(Value::as_str).unwrap_or("無法播放這個檔案");
                        emit(app, json!({ "type": "error", "message": msg }));
                    }
                }
            }
            emit(app, json!({ "type": "event", "name": name }));
        }
        Event::Exited => {
            save_now(app);
            let st = st(app);
            *st.player.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let old = st.player.mpv.lock().unwrap_or_else(|e| e.into_inner()).take();
            drop(old); // after the lock: this waits for the process to end
            emit(app, json!({ "type": "exited" }));
        }
    }
}

/// The title yt-dlp or the stream itself gives an address that had none.
fn learn_title(app: &AppHandle, title: &Value) {
    let st = st(app);
    let id = match st.player.now.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some(n) if n.loaded && !n.titled => n.media_id,
        _ => return,
    };
    let Some(title) = title.as_str().filter(|t| !t.is_empty()) else { return };
    // Without a title mpv shows the end of the address.
    let name = current_mpv(app).and_then(|m| m.get_property("filename").ok());
    if name.as_ref().and_then(Value::as_str) == Some(title) {
        return;
    }
    if let Some(n) = st.player.now.lock().unwrap_or_else(|e| e.into_inner()).as_mut().filter(|n| n.media_id == id) {
        n.titled = true;
    }
    let _ = st.store().update_media_meta(id, Some(title), None);
    emit(app, json!({ "type": "title", "mediaId": id, "title": title }));
}

/// A key pressed in mpv's own window whose action belongs to the app: an action id of the UI's shortcuts.
fn window_key(app: &AppHandle, id: &str) {
    let now = st(app).player.now.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(now) = now else { return };
    let none = match id {
        "nextEp" if now.next.is_none() => Some("沒有下一集"),
        "prevEp" if now.prev.is_none() => Some("沒有上一集"),
        _ => None,
    };
    if let Some(text) = none {
        let _ = running(app).and_then(|m| m.command(json!(["show-text", text])));
        return;
    }
    if matches!(id, "comment" | "panelEpisodes" | "panelComments") {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.set_focus();
        }
    }
    emit(app, json!({ "type": "action", "id": id }));
}

/// The videos before and after `id` among those opened together; None if it isn't one of them.
fn neighbours(queue: &[i64], id: i64) -> Option<(Option<i64>, Option<i64>)> {
    let i = queue.iter().position(|q| *q == id)?;
    Some((i.checked_sub(1).map(|p| queue[p]), queue.get(i + 1).copied()))
}

fn track_position(app: &AppHandle, pos: f64) {
    let st = st(app);
    let save = {
        let mut now = st.player.now.lock().unwrap_or_else(|e| e.into_inner());
        match now.as_mut() {
            Some(n) if n.loaded => {
                n.position = pos;
                if n.last_saved.elapsed() > Duration::from_secs(5) {
                    n.last_saved = Instant::now();
                    Some(n.clone())
                } else {
                    None
                }
            }
            _ => None,
        }
    };
    if let Some(n) = save {
        let _ = st.store().save_progress(n.media_id, n.position, n.duration);
    }
}

/// Persist the current position now (pause, stop, switch, quit).
/// Windows embed mode: keep mpv's window under the UI and unable to take focus. Runs at mpv start and
/// after each file load (mpv may re-create its window).
#[cfg(windows)]
fn tame_video_window(app: &AppHandle) {
    let w = st(app).player.wid.load(std::sync::atomic::Ordering::Relaxed);
    if w != 0 {
        crate::win_embed::keep_video_below(w);
    }
}

pub fn save_now(app: &AppHandle) {
    let st = st(app);
    let n = st.player.now.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(n) = n.filter(|n| n.loaded) {
        let _ = st.store().save_progress(n.media_id, n.position, n.duration);
    }
}

pub fn play(app: &AppHandle, media_id: i64, start_at: Option<f64>) -> Result<Value> {
    save_now(app);
    let st = st(app);
    let mut ctx = st.store().play_context(media_id)?;
    {
        let mut queue = st.player.queue.lock().unwrap_or_else(|e| e.into_inner());
        match neighbours(&queue, media_id) {
            Some(n) => (ctx.prev_media_id, ctx.next_media_id) = n,
            None => queue.clear(),
        }
    }
    if ctx.media.source == acgnm_core::read::links::SOURCE {
        open_web_window(app, &ctx.media.uri, &ctx.display_title)?;
        return Ok(json!({ "external": true, "context": ctx }));
    }
    if ctx.media.is_reading() && ctx.media.source == "local" {
        return Ok(json!({ "read": true, "mediaId": media_id }));
    }
    if ctx.media.source == "peer" {
        return Err(anyhow!("這個檔案在另一台裝置上，這台沒有"));
    }
    let providers = st.providers();
    let provider = if ctx.media.source == "local" { providers.get("local")? } else { providers.get(&ctx.media.source).or_else(|_| providers.for_url(&ctx.media.uri))? };
    let playable = provider.resolve(&ctx.media.uri)?;
    if playable.external_page {
        open_web_window(app, &playable.uri, &ctx.display_title)?;
        let _ = st.store().save_progress(media_id, 1.0, None);
        return Ok(json!({ "external": true, "context": ctx }));
    }
    let mpv = ensure_mpv(app)?;
    let settings = st.settings();
    let resume = settings["player.resume"].as_bool().unwrap_or(true);
    let start = start_at.unwrap_or(if resume { ctx.resume_at } else { 0.0 }).max(0.0);
    ctx.resume_at = start; // the UI shows where it really starts
    let mut titled = true;
    if ctx.work.is_none() && ctx.media.source != "local" && (ctx.media.title.is_empty() || ctx.media.title == acgnm_core::library::file_name(&ctx.media.uri)) {
        titled = !playable.title.is_empty();
        if titled {
            let _ = st.store().update_media_meta(media_id, Some(&playable.title), None);
            ctx.display_title = playable.title.clone();
        }
    }
    if !settings["player.rememberSpeed"].as_bool().unwrap_or(true) {
        let _ = mpv.set_property("speed", json!(settings["player.defaultSpeed"].as_f64().unwrap_or(1.0)));
    }
    *st.player.now.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(NowPlaying { media_id, position: start, duration: ctx.media.duration, last_saved: Instant::now(), loaded: false, titled, prev: ctx.prev_media_id, next: ctx.next_media_id });
    mpv.set_property("start", json!(if start > 0.5 { format!("{start:.3}") } else { "none".into() }))?;
    // yt-dlp's title is only used when none is forced.
    let title = match (titled, ctx.display_subtitle.is_empty()) {
        (false, _) => String::new(),
        (_, true) => ctx.display_title.clone(),
        _ => format!("{} — {}", ctx.display_title, ctx.display_subtitle),
    };
    let _ = mpv.set_property("force-media-title", json!(title));
    // As a list: in a single string mpv would split at every comma, and User-Agents have some.
    let headers: Vec<String> = playable.headers.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    let _ = mpv.set_property("http-header-fields", json!(headers));
    mpv.command(json!(["loadfile", playable.uri, "replace"]))?;
    #[cfg(windows)]
    tame_video_window(app);
    mpv.set_property("pause", json!(false))?;
    if let Some(e) = &ctx.episode {
        if e.is_new {
            let _ = st.store().conn.execute("UPDATE episodes SET is_new=0 WHERE id=?1", [e.id]);
        }
    }
    Ok(json!({ "external": false, "context": ctx }))
}

/// Open a path or URL that may not be in the library yet.
pub fn open_uri(app: &AppHandle, uri: &str) -> Result<Value> {
    let st = st(app);
    let uri = st.store().known_uri(uri, acgnm_core::provider::normalize_input(uri)?)?;
    if acgnm_core::read::links::is_reading_site(&uri) {
        open_web_window(app, &uri, &acgnm_core::read::links::site(&uri))?;
        return Ok(json!({ "external": true, "web": true }));
    }
    let source = st.providers().for_url(&uri)?.info().id;
    if source == "local" {
        let path = std::path::Path::new(&uri);
        if let Some(format) = acgnm_core::read::format_of(path) {
            let m = st.store().reading_media(path, format)?;
            return Ok(json!({ "read": true, "mediaId": m.id }));
        }
    }
    let media = st.store().get_or_create_media(&source, &uri, "")?;
    play(app, media.id, None)
}

/// Open files picked together. Videos play one after another, each with its own place in the library; a comic,
/// novel or picture opens alone.
pub fn open_files(app: &AppHandle, mut paths: Vec<String>) -> Result<Value> {
    let reads = |p: &String| acgnm_core::read::format_of(std::path::Path::new(p)).is_some();
    match paths.first() {
        None => return Ok(Value::Null),
        Some(first) if paths.len() == 1 || reads(first) => return open_uri(app, first),
        _ => {}
    }
    // Subtitles and other files that came along (drag and drop has no filter) are nothing to play.
    let first = paths[0].clone();
    paths.retain(|p| std::path::Path::new(p).extension().is_some_and(|e| acgnm_core::parse::is_video_ext(&e.to_string_lossy())));
    if paths.is_empty() {
        return open_uri(app, &first);
    }
    // The order the dialog gives depends on which file was clicked last.
    paths.sort_by(|a, b| acgnm_core::read::names::natural_cmp(a, b));
    let st = st(app);
    let mut queue: Vec<i64> = vec![];
    for p in &paths {
        let uri = acgnm_core::provider::normalize_input(p)?;
        let s = st.store();
        let id = s.get_or_create_media("local", &s.known_uri(p, uri)?, "")?.id;
        if !queue.contains(&id) {
            queue.push(id);
        }
    }
    let first = queue[0];
    *st.player.queue.lock().unwrap_or_else(|e| e.into_inner()) = queue;
    play(app, first, None)
}

pub fn open_web_window(app: &AppHandle, url: &str, title: &str) -> Result<()> {
    let st = st(app);
    let n = {
        let mut c = st.player.web_windows.lock().unwrap_or_else(|e| e.into_inner());
        *c += 1;
        *c
    };
    let parsed: tauri::Url = url.parse().map_err(|e| anyhow!("網址格式錯誤：{e}"))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(anyhow!("只能開啟 http(s) 網址"));
    }
    tauri::WebviewWindowBuilder::new(app, format!("web-{n}"), tauri::WebviewUrl::External(parsed))
        .title(if title.is_empty() { "ACGNM Hub".to_string() } else { title.to_string() })
        .inner_size(1280.0, 760.0)
        .build()?;
    Ok(())
}

pub fn stop(app: &AppHandle) -> Result<()> {
    save_now(app);
    *st(app).player.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
    st(app).player.queue.lock().unwrap_or_else(|e| e.into_inner()).clear();
    if let Some(m) = current_mpv(app) {
        m.command(json!(["stop"]))?;
    }
    Ok(())
}

pub fn shutdown(app: &AppHandle) {
    let now = st(app).player.now.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(n) = now.filter(|n| n.loaded) {
        // The window waits for this: a folder scan that has the library must not freeze it.
        if let Some(s) = st(app).store_within(Duration::from_secs(2)) {
            let _ = s.save_progress(n.media_id, n.position, n.duration);
        }
    }
    let m = st(app).player.mpv.lock().ok().and_then(|mut m| m.take());
    if let Some(m) = m {
        m.quit();
    }
}

/// Property writes with app-level guarantees (volume 0–100, speed steps of 0.01, ≥ 0.1).
pub fn set(app: &AppHandle, name: &str, value: Value) -> Result<()> {
    let st = st(app);
    let value = match name {
        "volume" => {
            let v = value.as_f64().unwrap_or(0.0).clamp(0.0, 100.0).round();
            let _ = st.store().set_setting("player.volume", &json!(v));
            json!(v)
        }
        "speed" => {
            let max = st.setting("player.maxSpeed").as_f64().unwrap_or(4.0).max(0.1);
            json!(((value.as_f64().unwrap_or(1.0) * 100.0).round() / 100.0).clamp(0.1, max))
        }
        _ => value,
    };
    running(app)?.set_property(name, value)
}

pub fn command(app: &AppHandle, args: Value) -> Result<Value> {
    running(app)?.command(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_opened_together_follow_each_other() {
        let q = [7, 3, 9];
        assert_eq!(neighbours(&q, 7), Some((None, Some(3))));
        assert_eq!(neighbours(&q, 3), Some((Some(7), Some(9))));
        assert_eq!(neighbours(&q, 9), Some((Some(3), None)));
        assert_eq!(neighbours(&q, 1), None);
        assert_eq!(neighbours(&[], 1), None);
    }
}
