//! What a paired device may do. Everything not named here is refused: no settings, no folders, no files by
//! path, no running of programs, no deleting of works.

use acgnm_core::api::{self, arg, opt};
use acgnm_core::db::now;
use acgnm_core::library::file_name;
use acgnm_core::Store;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

pub const READ: &[&str] = &[
    "home", "search", "works.list", "works.get", "tags.list", "ratings.get", "comments.list", "timeline.marks", "creators.list", "creators.get", "player.context",
];
/// Need the files as well; checked and answered in `call`.
pub const BOOK: &[&str] = &["read.open", "read.chapter", "read.search"];
pub const WRITE: &[&str] = &[
    "read.save", "read.prefs", "read.pin", "read.clearPins", "bookmarks.toggle", "works.update", "works.clearNew", "works.addTag", "works.removeTag", "watched.set", "ratings.set", "comments.add", "comments.update", "comments.delete", "progress.save",
];
/// Of a work, only these can be changed from another device.
const WORK_FIELDS: &[&str] = &["watchStatus", "favorite"];

pub fn read(s: &Store, method: &str, a: &Value) -> Result<Value> {
    if method == "player.context" || method == "timeline.marks" {
        in_library(s, arg(a, "mediaId")?)?;
    }
    let mut v = library(s, method, a)?;
    if method == "home" {
        // Files played outside the library, and the inbox of found links, stay on the laptop.
        v["inbox"] = json!([]);
        if let Some(c) = v["continue"].as_array_mut() {
            c.retain(|i| !i["workId"].is_null());
        }
    }
    hide_paths(&mut v);
    Ok(v)
}

pub fn write(s: &Store, method: &str, a: &Value) -> Result<Value> {
    let mut v = match method {
        "works.update" => {
            let patch = a["patch"].as_object().ok_or_else(|| anyhow!("參數 patch 錯誤"))?;
            if let Some(k) = patch.keys().find(|k| !WORK_FIELDS.contains(&k.as_str())) {
                bail!("不能從這裡修改 {k}");
            }
            library(s, method, a)?
        }
        "read.pin" | "read.clearPins" | "bookmarks.toggle" => {
            in_library(s, arg(a, "mediaId")?)?;
            library(s, method, a)?
        }
        "progress.save" | "read.save" => {
            let id: i64 = arg(a, "mediaId")?;
            in_library(s, id)?;
            let position: f64 = arg(a, "position")?;
            if !position.is_finite() || position < 0.0 {
                bail!("參數 position 錯誤");
            }
            // Positions kept on the tablet while the laptop was away arrive late: `age` = seconds since then.
            let at = now() - opt::<i64>(a, "age")?.unwrap_or(0).max(0);
            if s.get_progress(id)?.is_some_and(|p| p.updated_at > at + 5) {
                return Ok(json!({ "ignored": true }));
            }
            if method == "read.save" {
                return library(s, method, a);
            }
            serde_json::to_value(s.save_progress(id, position, opt::<f64>(a, "duration")?.filter(|d| d.is_finite() && *d > 0.0))?)?
        }
        "comments.add" | "comments.update" if a["body"].as_str().is_some_and(|b| b.len() > 20_000) => bail!("留言太長"),
        _ => library(s, method, a)?,
    };
    hide_paths(&mut v);
    Ok(v)
}

fn library(s: &Store, method: &str, a: &Value) -> Result<Value> {
    api::dispatch(s, method, a).unwrap_or_else(|| Err(anyhow!("未知的 API：{method}")))
}

/// Media of an episode in the library; loose files that were only opened once are private to the laptop.
pub fn in_library(s: &Store, id: i64) -> Result<acgnm_core::model::Media> {
    s.get_media(id).ok().filter(|m| m.episode_id.is_some()).ok_or_else(|| anyhow!("找不到影片 #{id}"))
}

/// Wherever a media record appears in an answer, a local path becomes just the file's name.
pub fn hide_paths(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(hide_paths),
        Value::Object(o) => {
            let local = o.get("source").and_then(Value::as_str).is_some_and(|s| s == "local" || s == "peer");
            if let Some(Value::String(u)) = o.get_mut("uri").filter(|_| local) {
                *u = file_name(u);
            }
            o.values_mut().for_each(hide_paths);
        }
        _ => {}
    }
}
