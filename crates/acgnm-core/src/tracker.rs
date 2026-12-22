//! 自動抓新集數: subscriptions to sources, periodic checks, and what to do with new items.

use crate::db::now;
use crate::library::Store;
use crate::provider::{Providers, RemoteItem};
use anyhow::{bail, Result};
use regex::Regex;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const ACTIONS: &[&str] = &["notify", "add", "download", "open"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Subscription {
    pub id: i64,
    pub work_id: i64,
    pub season_id: Option<i64>,
    /// youtube | feed | url | plugin:<id>
    pub provider: String,
    pub url: String,
    /// Optional regex (case-insensitive) a title must match.
    pub include_pattern: String,
    pub exclude_pattern: String,
    /// notify | add | download | open
    pub action: String,
    pub target_dir: String,
    pub enabled: bool,
    pub last_checked: Option<i64>,
    pub last_error: String,
    pub work_title: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedItem {
    pub id: i64,
    pub subscription_id: i64,
    pub work_id: i64,
    pub work_title: String,
    pub guid: String,
    pub title: String,
    pub url: String,
    pub episode: Option<f64>,
    pub published: Option<i64>,
    /// new | added | downloaded | ignored | baseline | failed
    pub status: String,
    pub media_id: Option<i64>,
    pub found_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    pub subscription_id: i64,
    pub found: usize,
    pub new_items: Vec<FeedItem>,
    /// URLs the app should hand to the system's default program (action = open).
    pub open_urls: Vec<String>,
    pub error: Option<String>,
}

const SUB_COLS: &str = "s.id, s.work_id, s.season_id, s.provider, s.url, s.include_pattern, s.exclude_pattern, s.action, s.target_dir, s.enabled, s.last_checked, s.last_error, w.title";

fn row_sub(r: &Row) -> rusqlite::Result<Subscription> {
    Ok(Subscription {
        id: r.get(0)?,
        work_id: r.get(1)?,
        season_id: r.get(2)?,
        provider: r.get(3)?,
        url: r.get(4)?,
        include_pattern: r.get(5)?,
        exclude_pattern: r.get(6)?,
        action: r.get(7)?,
        target_dir: r.get(8)?,
        enabled: r.get(9)?,
        last_checked: r.get(10)?,
        last_error: r.get(11)?,
        work_title: r.get(12)?,
    })
}

const ITEM_COLS: &str = "i.id, i.subscription_id, s.work_id, w.title, i.guid, i.title, i.url, i.episode, i.published, i.status, i.media_id, i.found_at";

fn row_item(r: &Row) -> rusqlite::Result<FeedItem> {
    Ok(FeedItem {
        id: r.get(0)?,
        subscription_id: r.get(1)?,
        work_id: r.get(2)?,
        work_title: r.get(3)?,
        guid: r.get(4)?,
        title: r.get(5)?,
        url: r.get(6)?,
        episode: r.get(7)?,
        published: r.get(8)?,
        status: r.get(9)?,
        media_id: r.get(10)?,
        found_at: r.get(11)?,
    })
}

impl Store {
    pub fn list_subscriptions(&self, work_id: Option<i64>) -> Result<Vec<Subscription>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {SUB_COLS} FROM subscriptions s JOIN works w ON w.id=s.work_id WHERE (?1 IS NULL OR s.work_id=?1) ORDER BY w.title, s.id"
        ))?;
        let rows = st.query_map([work_id], row_sub)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_subscription(&self, id: i64) -> Result<Subscription> {
        Ok(self.conn.query_row(
            &format!("SELECT {SUB_COLS} FROM subscriptions s JOIN works w ON w.id=s.work_id WHERE s.id=?1"),
            [id],
            row_sub,
        )?)
    }

    pub fn save_subscription(&self, s: &Subscription) -> Result<Subscription> {
        if s.url.trim().is_empty() {
            bail!("請填入來源網址");
        }
        if !ACTIONS.contains(&s.action.as_str()) {
            bail!("未知的動作 {}", s.action);
        }
        for p in [&s.include_pattern, &s.exclude_pattern] {
            if !p.is_empty() {
                Regex::new(&format!("(?i){p}")).map_err(|e| anyhow::anyhow!("比對規則寫法有誤：{e}"))?;
            }
        }
        if s.id == 0 {
            self.conn.execute(
                "INSERT INTO subscriptions (work_id, season_id, provider, url, include_pattern, exclude_pattern, action, target_dir, enabled, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![s.work_id, s.season_id, s.provider, s.url.trim(), s.include_pattern, s.exclude_pattern, s.action, s.target_dir, s.enabled, now()],
            )?;
            self.get_subscription(self.conn.last_insert_rowid())
        } else {
            self.conn.execute(
                "UPDATE subscriptions SET season_id=?2, provider=?3, url=?4, include_pattern=?5, exclude_pattern=?6, action=?7, target_dir=?8, enabled=?9 WHERE id=?1",
                params![s.id, s.season_id, s.provider, s.url.trim(), s.include_pattern, s.exclude_pattern, s.action, s.target_dir, s.enabled],
            )?;
            self.get_subscription(s.id)
        }
    }

    pub fn delete_subscription(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM subscriptions WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn list_feed_items(&self, status: Option<&str>, limit: i64) -> Result<Vec<FeedItem>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {ITEM_COLS} FROM feed_items i JOIN subscriptions s ON s.id=i.subscription_id JOIN works w ON w.id=s.work_id
             WHERE (?1 IS NULL OR i.status=?1) ORDER BY COALESCE(i.published, i.found_at) DESC LIMIT ?2"
        ))?;
        let rows = st.query_map(params![status, limit], row_item)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_feed_item(&self, id: i64) -> Result<FeedItem> {
        Ok(self.conn.query_row(
            &format!("SELECT {ITEM_COLS} FROM feed_items i JOIN subscriptions s ON s.id=i.subscription_id JOIN works w ON w.id=s.work_id WHERE i.id=?1"),
            [id],
            row_item,
        )?)
    }

    pub fn set_feed_item_status(&self, id: i64, status: &str) -> Result<()> {
        self.conn.execute("UPDATE feed_items SET status=?2 WHERE id=?1", params![id, status])?;
        Ok(())
    }

    /// File a remote item under its work as a playable (streamed) episode.
    pub fn add_remote_item(&self, sub: &Subscription, item: &RemoteItem, source: &str, uri: &str, mark_new: bool) -> Result<i64> {
        let season = match sub.season_id {
            Some(s) => self.get_season(s)?,
            None => self.find_or_create_season(sub.work_id, item.season.unwrap_or(1) as i64, "tv")?,
        };
        let ep_id = match self.find_episode(season.id, item.episode, "main")? {
            Some(e) => e,
            None => {
                let title = if item.episode.is_some() { String::new() } else { item.title.clone() };
                let e = self.add_episode(season.id, item.episode, &title, "main")?;
                if mark_new {
                    self.conn.execute("UPDATE episodes SET is_new=1 WHERE id=?1", [e.id])?;
                }
                let _ = self.refresh_auto_status(sub.work_id);
                e.id
            }
        };
        let media = self.get_or_create_media(source, uri, &item.title)?;
        self.attach_media(media.id, Some(ep_id))?;
        if let Some(d) = item.duration {
            self.update_media_meta(media.id, None, Some(d))?;
        }
        Ok(media.id)
    }
}

fn matches(sub: &Subscription, title: &str) -> bool {
    let inc = sub.include_pattern.trim();
    let exc = sub.exclude_pattern.trim();
    let ok_inc = inc.is_empty() || Regex::new(&format!("(?i){inc}")).map(|r| r.is_match(title)).unwrap_or(false);
    let ok_exc = exc.is_empty() || !Regex::new(&format!("(?i){exc}")).map(|r| r.is_match(title)).unwrap_or(false);
    ok_inc && ok_exc
}

/// Fetch the subscription's source and record new items. Network/tool work happens without holding the store,
/// so callers that keep the store behind a mutex should use `fetch` + `apply` separately.
pub fn fetch(providers: &Providers, sub: &Subscription) -> Result<Vec<RemoteItem>> {
    let p = providers.get(&sub.provider).or_else(|_| providers.for_url(&sub.url))?;
    p.list(&sub.url)
}

/// Record fetched items; returns the new ones (and performs the cheap `add` action).
/// Downloads are returned as `new` items with status left for `download_item`.
pub fn apply(store: &Store, sub: &Subscription, items: Vec<RemoteItem>) -> Result<CheckReport> {
    let first_check = sub.last_checked.is_none();
    let mut rep = CheckReport { subscription_id: sub.id, found: items.len(), ..Default::default() };
    let source = if sub.provider.is_empty() { "url".to_string() } else { sub.provider.clone() };
    for it in items.into_iter().filter(|i| matches(sub, &i.title)) {
        let exists: Option<i64> = store
            .conn
            .query_row("SELECT id FROM feed_items WHERE subscription_id=?1 AND guid=?2", params![sub.id, it.guid], |r| r.get(0))
            .optional()?;
        if exists.is_some() {
            continue;
        }
        // On the very first check, existing items become a baseline (still visible, never auto-downloaded).
        let status = if first_check && sub.action != "add" { "baseline" } else { "new" };
        store.conn.execute(
            "INSERT INTO feed_items (subscription_id, guid, title, url, episode, published, status, found_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![sub.id, it.guid, it.title, it.download_url.clone().unwrap_or(it.url.clone()), it.episode, it.published, status, now()],
        )?;
        let fid = store.conn.last_insert_rowid();
        if sub.action == "add" {
            let play_uri = it.url.clone();
            let mid = store.add_remote_item(sub, &it, if source == "feed" { "url" } else { &source }, &play_uri, !first_check)?;
            store.conn.execute("UPDATE feed_items SET status='added', media_id=?2 WHERE id=?1", params![fid, mid])?;
        } else if sub.action == "open" && !first_check {
            rep.open_urls.push(it.download_url.clone().unwrap_or(it.url.clone()));
        }
        if status != "baseline" {
            rep.new_items.push(store.get_feed_item(fid)?);
        }
    }
    store.conn.execute("UPDATE subscriptions SET last_checked=?2, last_error='' WHERE id=?1", params![sub.id, now()])?;
    Ok(rep)
}

pub fn record_error(store: &Store, sub_id: i64, err: &str) -> Result<()> {
    store.conn.execute("UPDATE subscriptions SET last_checked=?2, last_error=?3 WHERE id=?1", params![sub_id, now(), err])?;
    Ok(())
}

/// Where downloads for a subscription go.
pub fn download_dir(sub: &Subscription, default_root: &std::path::Path) -> PathBuf {
    if !sub.target_dir.trim().is_empty() {
        PathBuf::from(sub.target_dir.trim())
    } else {
        let safe: String = sub.work_title.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
        default_root.join(safe.trim())
    }
}

/// After a successful download: file the local file under the work.
pub fn file_download(store: &Store, item_id: i64, path: &std::path::Path) -> Result<i64> {
    let item = store.get_feed_item(item_id)?;
    let sub = store.get_subscription(item.subscription_id)?;
    let remote = RemoteItem { guid: item.guid.clone(), title: item.title.clone(), url: item.url.clone(), episode: item.episode, ..Default::default() };
    let mid = store.add_remote_item(&sub, &remote, "local", &path.to_string_lossy(), true)?;
    store.conn.execute("UPDATE feed_items SET status='downloaded', media_id=?2 WHERE id=?1", params![item_id, mid])?;
    Ok(mid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn baseline_then_new() {
        let store = Store::new(db::open_memory().unwrap());
        let w = store.create_work("anime", "Show").unwrap();
        let sub = store
            .save_subscription(&Subscription { work_id: w.id, provider: "feed".into(), url: "https://x/rss".into(), action: "notify".into(), enabled: true, exclude_pattern: "720p".into(), ..Default::default() })
            .unwrap();
        let mk = |n: f64, t: &str| RemoteItem { guid: format!("g{n}{t}"), title: format!("Show - {n:02} [{t}]"), url: format!("https://x/{n}"), episode: Some(n), ..Default::default() };
        let rep = apply(&store, &sub, vec![mk(1.0, "1080p"), mk(2.0, "1080p"), mk(2.0, "720p")]).unwrap();
        assert!(rep.new_items.is_empty(), "first check is a baseline");
        let sub = store.get_subscription(sub.id).unwrap();
        let rep = apply(&store, &sub, vec![mk(1.0, "1080p"), mk(2.0, "1080p"), mk(3.0, "1080p")]).unwrap();
        assert_eq!(rep.new_items.len(), 1);
        assert_eq!(rep.new_items[0].episode, Some(3.0));
        // add action files the item as a streamed episode
        let mut s2 = store.get_subscription(sub.id).unwrap();
        s2.action = "add".into();
        let s2 = store.save_subscription(&s2).unwrap();
        let rep = apply(&store, &s2, vec![mk(4.0, "1080p")]).unwrap();
        assert_eq!(rep.new_items[0].status, "added");
        let d = store.work_detail(w.id).unwrap();
        assert_eq!(d.seasons[0].episodes.len(), 1);
        assert!(d.seasons[0].episodes[0].episode.is_new);
    }
}
