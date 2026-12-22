#![recursion_limit = "256"]
// Hide the console window on Windows release builds.
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod api;
mod meta;
mod player;
mod share;
mod state;
mod tracker_task;
#[cfg(windows)]
mod win_embed;

use state::AppState;
use tauri::{Emitter, Manager};

#[tauri::command]
async fn api(app: tauri::AppHandle, method: String, args: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    let args = args.unwrap_or(serde_json::Value::Null);
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || api::dispatch(&app2, &method, &args))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

fn main() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // A second launch (e.g. double-clicking a video) hands its files to the running window.
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
            let files: Vec<String> = argv.iter().skip(1).filter(|a| !a.starts_with('-')).cloned().collect();
            if !files.is_empty() {
                let _ = app.emit("open-files", files);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .register_asynchronous_uri_scheme_protocol("acgnm", |ctx, req, responder| {
            // Pages are read and scaled on worker threads; the window stays responsive.
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || responder.respond(state::serve_asset(&app, &req)));
        })
        .setup(|app| {
            let st = AppState::init(app.handle())?;
            app.manage(st);
            tracker_task::start(app.handle().clone());
            share::init(app.handle().clone());
            // Warm up mpv shortly after start so the first play is instant.
            let h = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(1200));
                if let Err(e) = player::ensure_mpv(&h) {
                    log::warn!("mpv warm-up failed: {e:#}");
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                if window.label() == "main" {
                    player::shutdown(window.app_handle());
                    window.app_handle().state::<AppState>().share.stop();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![api]);

    builder.run(tauri::generate_context!()).expect("error while running ACGNM Hub");
}
