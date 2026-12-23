//! One entry point for the UI: `invoke('api', { method, args })`. Each module of the UI only talks
//! to the methods of its own namespace, which keeps modules independent.

use crate::state::AppState;
use crate::{player, share, tracker_task};
use acgnm_core::api::{arg, opt, v};
use acgnm_core::folders;
use acgnm_core::model::WorkPatch;
use acgnm_core::provider::normalize_input;
use acgnm_core::read::{self, links, scan::ReadFolder};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::path::PathBuf;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// What the Reader opens, for file dialogs. PDF isn't in here: it would need a renderer of its own.
const PAGES_FILTER: &[&str] = &["cbz", "zip", "cbr", "rar", "cb7", "7z", "cbt", "tar", "epub"];
const TEXT_FILTER: &[&str] = &["epub", "txt", "html", "htm", "xhtml", "md"];
const IMAGE_FILTER: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "avif", "bmp"];
const VIDEO_FILTER: &[&str] = &["mkv", "mp4", "m4v", "avi", "webm", "mov", "wmv", "flv", "ts", "m2ts", "rmvb"];

pub fn dispatch(app: &AppHandle, method: &str, a: &Value) -> Result<Value> {
    let st = app.state::<AppState>();
    let ok = || Ok(Value::Null);
    match method {
        // ── app ──
        "app.info" => v(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "platform": std::env::consts::OS,
            "dataDir": st.paths.data_dir,
            "binDir": st.paths.bin_dir,
            "pluginDirs": st.paths.plugin_dirs,
            "assetBase": if cfg!(windows) { "http://acgnm.localhost/" } else { "acgnm://localhost/" },
            "embedded": player::current_mpv(app).is_some() && st.setting("player.embed").as_bool().unwrap_or(false) && cfg!(windows),
            "settings": st.settings(),
            "startupFiles": std::env::args().skip(1).filter(|a| !a.starts_with('-')).collect::<Vec<_>>(),
        })),
        "settings.get" => v(st.settings()),
        "settings.set" => {
            let key: String = arg(a, "key")?;
            st.store().set_setting(&key, &a["value"])?;
            if matches!(key.as_str(), "player.finishedPercent" | "player.finishedTailSeconds" | "library.autoStatus") {
                st.apply_rules();
            }
            if key == "player.hwdec" {
                if let Some(m) = player::current_mpv(app) {
                    let _ = m.set_property("hwdec", a["value"].clone());
                }
            }
            v(st.settings())
        }

        // ── library folders & scan ──
        "library.folders" => v(folders::videos(&st.settings())),
        "library.addFolder" => {
            let picked = match opt::<String>(a, "path")? {
                Some(p) => Some(PathBuf::from(p)),
                None => app.dialog().file().set_title("選擇影片資料夾").blocking_pick_folder().and_then(|p| p.into_path().ok()),
            };
            let Some(p) = picked else { return ok() };
            let _ = tauri::Emitter::emit(app, "scan-start", ());
            folders::add_videos(&|f| f(&st.store()), &st.settings(), p)
        }
        "library.removeFolder" => {
            let p: String = arg(a, "path")?;
            let f: Vec<PathBuf> = folders::videos(&st.settings()).into_iter().filter(|x| x.to_string_lossy() != p).collect();
            st.store().set_setting("library.folders", &json!(f))?;
            v(f)
        }
        "library.scan" => v(folders::scan_all(&|f| f(&st.store()), &st.settings(), opt::<bool>(a, "markNew")?.unwrap_or(true))?),

        // ── Reader ──
        "read.addFolder" => {
            let f: ReadFolder = serde_json::from_value(a["folder"].clone()).map_err(|_| anyhow!("參數 folder 錯誤"))?;
            folders::check_kind(&f.kind)?;
            let what = match f.kind.as_str() {
                "comic" => "選擇漫畫資料夾",
                "novel" => "選擇小說資料夾",
                _ => "選擇插畫資料夾",
            };
            let picked = if f.path.as_os_str().is_empty() { app.dialog().file().set_title(what).blocking_pick_folder().and_then(|p| p.into_path().ok()) } else { Some(f.path.clone()) };
            let Some(path) = picked else { return ok() };
            let _ = tauri::Emitter::emit(app, "scan-start", ());
            folders::add_reading(&|f| f(&st.store()), &st.settings(), ReadFolder { path, ..f })
        }
        "read.removeFolder" => {
            let p: PathBuf = arg(a, "path")?;
            let all: Vec<ReadFolder> = folders::reading(&st.settings()).into_iter().filter(|x| x.path != p).collect();
            st.store().set_setting("reader.folders", &json!(all))?;
            v(all)
        }
        "read.openFile" => {
            let f = app.dialog().file().set_title("開啟漫畫、小說或插畫");
            let all: Vec<&str> = PAGES_FILTER.iter().chain(TEXT_FILTER).chain(IMAGE_FILTER).copied().collect();
            match f.add_filter("漫畫、小說、插畫", &all).blocking_pick_file().and_then(|p| p.into_path().ok()) {
                Some(p) => player::open_uri(app, &p.to_string_lossy()),
                None => ok(),
            }
        }
        "read.cacheSize" => v(st.shelf.cache_size()),
        "read.clearCache" => {
            st.shelf.clear_cache();
            v(st.shelf.cache_size())
        }

        // ── works ──
        "works.pickCover" => {
            let id: i64 = arg(a, "id")?;
            let Some(p) = app
                .dialog()
                .file()
                .set_title("選擇封面圖片")
                .add_filter("圖片", &["jpg", "jpeg", "png", "webp", "gif", "avif"])
                .blocking_pick_file()
                .and_then(|p| p.into_path().ok())
            else {
                return ok();
            };
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("jpg").to_ascii_lowercase();
            let name = format!("w{id}-{}.{ext}", acgnm_core::db::now());
            std::fs::copy(&p, st.paths.covers_dir.join(&name))?;
            v(st.store().update_work(id, &WorkPatch { cover: Some(format!("cover/{name}")), ..Default::default() })?)
        }

        // ── seasons / episodes / media ──
        "episodes.addSource" => {
            // Attach a local file or an online URL to an episode.
            let ep: i64 = arg(a, "episodeId")?;
            let kind = {
                let s = st.store();
                let season = s.get_episode(ep)?.season_id;
                s.get_work(s.get_season(season)?.work_id)?.kind
            };
            let locate = |u: &str| -> Result<String> {
                let uri = normalize_input(u)?;
                st.store().known_uri(u, uri)
            };
            let given = opt::<String>(a, "uri")?.map(|u| locate(&u)).transpose()?;
            let reading = matches!(kind.as_str(), "comic" | "novel" | "illustration");
            if let Some(u) = given.as_deref().filter(|u| u.starts_with("http") && (reading || links::is_reading_site(u))) {
                return links::add(&st.store(), &json!({ "url": u, "episodeId": ep }));
            }
            if reading {
                let (name, ext) = match kind.as_str() {
                    "novel" => ("小說", TEXT_FILTER),
                    "comic" => ("漫畫", PAGES_FILTER),
                    _ => ("圖片", IMAGE_FILTER),
                };
                let path = match given {
                    Some(u) => Some(u),
                    None => app.dialog().file().add_filter(name, ext).blocking_pick_file().and_then(|p| p.into_path().ok()).map(|p| locate(&p.to_string_lossy())).transpose()?,
                };
                let Some(path) = path.map(PathBuf::from) else { return ok() };
                let format = read::format_of(&path).filter(|_| path.exists()).ok_or_else(|| anyhow!("Reader 打不開這個檔案"))?;
                // Looking into the file takes a moment: before the library is locked.
                let lang = if kind == "novel" { read::scan::language(&path) } else { None };
                let s = st.store();
                let m = s.reading_media(&path, if kind == "novel" { "text" } else { format })?;
                if let Some(l) = lang {
                    s.set_media_lang(m.id, l)?;
                }
                s.add_version(ep, m.id)?;
                return v(s.get_media(m.id)?);
            }
            let uri: String = match given {
                Some(u) => u,
                None => match app.dialog().file().add_filter("影片", VIDEO_FILTER).blocking_pick_file().and_then(|p| p.into_path().ok()) {
                    Some(p) => locate(&p.to_string_lossy())?,
                    None => return ok(),
                },
            };
            let provider = st.providers().for_url(&uri)?.info().id;
            let s = st.store();
            let m = s.get_or_create_media(&provider, &uri, "")?;
            s.attach_media(m.id, Some(ep))?;
            v(m)
        }

        // ── player ──
        "player.play" => player::play(app, arg(a, "mediaId")?, opt(a, "start")?),
        "player.open" => player::open_uri(app, &arg::<String>(a, "uri")?),
        "player.openFiles" => {
            let files = app.dialog().file().set_title("開啟檔案").add_filter("影片、漫畫、小說、插畫", &VIDEO_FILTER.iter().chain(PAGES_FILTER).chain(TEXT_FILTER).chain(IMAGE_FILTER).copied().collect::<Vec<_>>()).blocking_pick_files().unwrap_or_default();
            let paths: Vec<String> = files.into_iter().filter_map(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()).collect();
            player::open_files(app, paths)
        }
        "player.openPaths" => player::open_files(app, arg(a, "paths")?),
        "player.cmd" => player::command(app, a["args"].clone()),
        "player.set" => {
            player::set(app, &arg::<String>(a, "name")?, a["value"].clone())?;
            ok()
        }
        "player.get" => player::running(app)?.get_property(&arg::<String>(a, "name")?),
        "player.stop" => {
            player::stop(app)?;
            ok()
        }
        "player.save" => {
            player::save_now(app);
            ok()
        }
        "player.screenshot" => {
            std::fs::create_dir_all(&st.paths.screenshots_dir)?;
            player::command(app, json!(["screenshot", opt::<String>(a, "mode")?.unwrap_or("subtitles".into())]))?;
            v(st.paths.screenshots_dir.to_string_lossy())
        }
        "player.addSubtitle" => {
            let Some(p) = app.dialog().file().add_filter("字幕", &["ass", "ssa", "srt", "vtt", "sup"]).blocking_pick_file().and_then(|p| p.into_path().ok()) else {
                return ok();
            };
            player::command(app, json!(["sub-add", p.to_string_lossy(), "select"]))
        }
        "player.webWindow" => {
            player::open_web_window(app, &arg::<String>(a, "url")?, &opt::<String>(a, "title")?.unwrap_or_default())?;
            ok()
        }

        // ── online sources ──
        "tools.updateYtdlp" => {
            // yt-dlp needs frequent updates to keep up with site changes.
            let tools = st.providers().tools.clone();
            let out = tools.ytdlp_command().arg("-U").output().map_err(|e| anyhow!("無法執行 yt-dlp：{e}"))?;
            let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
            v(text.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").to_string())
        }
        "providers.reload" => {
            st.reload_providers();
            v(st.providers().infos())
        }

        // ── tracker (自動抓新集數) ──
        "tracker.runAll" => tracker_task::run_all(app, false),
        "tracker.check" => {
            let sub = st.store().get_subscription(arg(a, "id")?)?;
            let mut lines = vec![];
            v(tracker_task::check_one(app, &sub, &mut lines))
        }
        "tracker.itemAction" => {
            let id: i64 = arg(a, "id")?;
            let action: String = arg(a, "action")?;
            match action.as_str() {
                "ignore" => {
                    st.store().set_feed_item_status(id, "ignored")?;
                    ok()
                }
                "download" => v(tracker_task::download_item(app, id)?),
                "add" | "play" => {
                    let mid = acgnm_core::tracker::add_found(&st.store(), id)?;
                    if action == "play" { player::play(app, mid, None) } else { v(mid) }
                }
                "open" => {
                    let item = st.store().get_feed_item(id)?;
                    app.opener().open_url(item.download_url.as_ref().unwrap_or(&item.url), None::<&str>)?;
                    ok()
                }
                _ => bail!("未知的動作 {action}"),
            }
        }

        // ── LAN sharing (docs/SHARING.md) ──
        "share.status" => st.share.status(),
        "share.set" => share::set(&st, arg(a, "on")?),
        "share.pair" => st.share.begin_pairing(opt::<String>(a, "url")?.as_deref()),
        "share.pairCancel" => {
            st.share.cancel_pairing();
            ok()
        }
        "share.revoke" => {
            st.share.revoke(arg(a, "id")?)?;
            st.share.status()
        }
        "share.rename" => {
            st.share.rename(arg(a, "id")?, &arg::<String>(a, "name")?)?;
            st.share.status()
        }

        // ── window & system ──
        "window.minimize" => {
            main_window(app)?.minimize()?;
            ok()
        }
        "window.toggleMaximize" => {
            let w = main_window(app)?;
            if w.is_maximized()? { w.unmaximize()? } else { w.maximize()? }
            ok()
        }
        "window.fullscreen" => {
            let w = main_window(app)?;
            let on = opt::<bool>(a, "on")?.unwrap_or(!w.is_fullscreen()?);
            w.set_fullscreen(on)?;
            v(on)
        }
        "window.close" => {
            player::shutdown(app);
            main_window(app)?.close()?;
            ok()
        }
        "window.setTitle" => {
            main_window(app)?.set_title(&arg::<String>(a, "title")?)?;
            ok()
        }
        "system.openUrl" => {
            let url: String = arg(a, "url")?;
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                bail!("只能開啟 http(s) 網址");
            }
            app.opener().open_url(url, None::<&str>)?;
            ok()
        }
        "system.reveal" => {
            app.opener().reveal_item_in_dir(arg::<String>(a, "path")?)?;
            ok()
        }
        "system.openPath" => {
            app.opener().open_path(arg::<String>(a, "path")?, None::<&str>)?;
            ok()
        }
        // Everything that needs no window: files being read, the network, or only the library.
        _ => read::dispatch(&st.shelf, &|f| f(&st.store()), method, a)
            .or_else(|| acgnm_core::api::dispatch_online(&|f| f(&st.store()), &st.providers(), &st.paths.covers_dir, method, a))
            .or_else(|| acgnm_core::api::dispatch(&st.store(), method, a))
            .unwrap_or_else(|| Err(anyhow!("未知的 API：{method}"))),
    }
}

fn main_window(app: &AppHandle) -> Result<tauri::WebviewWindow> {
    app.get_webview_window("main").ok_or_else(|| anyhow!("找不到主視窗"))
}
