//! 自動抓新集數: subscriptions to sources, periodic checks, and what to do with new items.

use crate::db::now;
use crate::library::Store;
use crate::parse::parse_filename;
use crate::provider::{is_torrent, normalize_input, Providers, RemoteItem};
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
    pub download_url: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<f64>,
    pub published: Option<i64>,
    /// new | added | downloaded | ignored | baseline | failed
    pub status: String,
    pub media_id: Option<i64>,
    pub found_at: i64,
}

impl FeedItem {
    /// The item as its source listed it.
    pub fn remote(&self) -> RemoteItem {
        RemoteItem {
            guid: self.guid.clone(),
            title: self.title.clone(),
            url: self.url.clone(),
            download_url: self.download_url.clone(),
            episode: self.episode,
            // Items found by older versions were stored without their season.
            season: self.season.or_else(|| parse_filename(&self.title, &[]).season),
            published: self.published,
            ..Default::default()
        }
    }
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

const ITEM_COLS: &str = "i.id, i.subscription_id, s.work_id, w.title, i.guid, i.title, i.url, i.episode, i.published, i.status, i.media_id, i.found_at, i.season, i.download_url";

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
        season: r.get(12)?,
        download_url: r.get(13)?,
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
        let url = source_url(&s.provider, &s.url)?;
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
                params![s.work_id, s.season_id, s.provider, url, s.include_pattern, s.exclude_pattern, s.action, s.target_dir, s.enabled, now()],
            )?;
            self.get_subscription(self.conn.last_insert_rowid())
        } else {
            // Another source or other rules bring up old items never seen before: the next check is a first check again.
            // An address an older version stored as it was typed is still the same source.
            self.conn.execute(
                "UPDATE subscriptions SET last_checked=NULL, last_error='' WHERE id=?1 AND NOT (provider=?2 AND url IN (?3, ?6) AND include_pattern=?4 AND exclude_pattern=?5)",
                params![s.id, s.provider, url, s.include_pattern, s.exclude_pattern, s.url.trim()],
            )?;
            self.conn.execute(
                "UPDATE subscriptions SET season_id=?2, provider=?3, url=?4, include_pattern=?5, exclude_pattern=?6, action=?7, target_dir=?8, enabled=?9 WHERE id=?1",
                params![s.id, s.season_id, s.provider, url, s.include_pattern, s.exclude_pattern, s.action, s.target_dir, s.enabled],
            )?;
            self.get_subscription(s.id)
        }
    }

    pub fn delete_subscription(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM subscriptions WHERE id=?1", [id])?;
        Ok(())
    }

    /// Without a status: everything but the baseline, which would push real finds out of the limit.
    pub fn list_feed_items(&self, status: Option<&str>, limit: i64) -> Result<Vec<FeedItem>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {ITEM_COLS} FROM feed_items i JOIN subscriptions s ON s.id=i.subscription_id JOIN works w ON w.id=s.work_id
             WHERE i.status=?1 OR (?1 IS NULL AND i.status<>'baseline') ORDER BY COALESCE(i.published, i.found_at) DESC LIMIT ?2"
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
        let found = match item.episode {
            Some(_) => self.find_episode(season.id, item.episode, "main")?,
            // Nothing says two items without a number are the same episode; only the same link is.
            None => self
                .conn
                .query_row(
                    "SELECT e.id FROM media m JOIN episodes e ON e.id=m.episode_id JOIN seasons s ON s.id=e.season_id WHERE m.uri=?1 AND s.work_id=?2",
                    params![uri, sub.work_id],
                    |r| r.get(0),
                )
                .optional()?,
        };
        let ep_id = match found {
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

/// The address of a list to read, as typed. `provider` may be empty; a plugin can have addresses of its own kind.
pub fn source_url(provider: &str, typed: &str) -> Result<String> {
    match normalize_input(typed) {
        Err(_) if provider.starts_with("plugin:") && !typed.trim().is_empty() => Ok(typed.trim().to_string()),
        r => r,
    }
}

/// Whether the rules of `sub` let a title through.
pub fn matches(sub: &Subscription, title: &str) -> bool {
    let inc = sub.include_pattern.trim();
    let exc = sub.exclude_pattern.trim();
    let ok_inc = inc.is_empty() || Regex::new(&format!("(?i){inc}")).map(|r| r.is_match(title)).unwrap_or(false);
    let ok_exc = exc.is_empty() || !Regex::new(&format!("(?i){exc}")).map(|r| r.is_match(title)).unwrap_or(false);
    ok_inc && ok_exc
}

/// File an item to be streamed from where it was found.
fn add_streamed(store: &Store, sub: &Subscription, item: &RemoteItem, mark_new: bool) -> Result<i64> {
    let source = if matches!(sub.provider.as_str(), "" | "feed") { "url" } else { &sub.provider };
    // A feed's link is usually a web page; the video is the enclosure.
    let uri = item.download_url.as_ref().filter(|u| sub.provider == "feed" && !is_torrent(u)).unwrap_or(&item.url);
    store.add_remote_item(sub, item, source, uri, mark_new)
}

/// 加入作品庫 / 播放 on a found item. Returns the media id.
pub fn add_found(store: &Store, item_id: i64) -> Result<i64> {
    let item = store.get_feed_item(item_id)?;
    if let Some(m) = item.media_id {
        return Ok(m);
    }
    let sub = store.get_subscription(item.subscription_id)?;
    let mid = add_streamed(store, &sub, &item.remote(), true)?;
    store.conn.execute("UPDATE feed_items SET status='added', media_id=?2 WHERE id=?1", params![item_id, mid])?;
    Ok(mid)
}

/// Make a new work of a playlist and keep tracking it. All or nothing.
pub fn import(store: &Store, provider: &str, url: &str, kind: &str, title: &str, mut items: Vec<RemoteItem>) -> Result<i64> {
    match items.as_slice() {
        [] => bail!("這個網址沒有讀到任何影片"),
        [one] if one.single => bail!("這個網址是單一影片，不是播放清單。要看這部影片請按「播放」。"),
        _ => {}
    }
    // No title says which episode it is: count them in playlist order.
    if items.iter().all(|i| i.episode.is_none()) {
        for (n, it) in items.iter_mut().enumerate() {
            it.episode = Some(n as f64 + 1.0);
        }
    }
    let tx = store.conn.unchecked_transaction()?;
    let w = store.create_work(kind, title)?;
    let sub = store.save_subscription(&Subscription { work_id: w.id, provider: provider.into(), url: url.into(), action: "add".into(), enabled: true, ..Default::default() })?;
    apply(store, &sub, items)?;
    tx.commit()?;
    Ok(w.id)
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
    // The source may have been edited while it was being fetched.
    let current = store.get_subscription(sub.id)?;
    if (&current.provider, &current.url) != (&sub.provider, &sub.url) {
        bail!("追蹤來源已經改過，請再檢查一次");
    }
    let sub = &current;
    let first_check = sub.last_checked.is_none();
    let mut rep = CheckReport { subscription_id: sub.id, found: items.len(), ..Default::default() };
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
            "INSERT INTO feed_items (subscription_id, guid, title, url, download_url, season, episode, published, status, found_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![sub.id, it.guid, it.title, it.url, it.download_url, it.season, it.episode, it.published, status, now()],
        )?;
        let fid = store.conn.last_insert_rowid();
        if sub.action == "add" {
            let mid = add_streamed(store, sub, &it, !first_check)?;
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

/// Leaves last_checked alone: only a check that worked can be the baseline.
pub fn record_error(store: &Store, sub_id: i64, err: &str) -> Result<()> {
    store.conn.execute("UPDATE subscriptions SET last_error=?2 WHERE id=?1", params![sub_id, err])?;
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
    let uri = path.to_string_lossy();
    // Already streamed from the library: the file is another source of that episode.
    let streamed = match item.media_id {
        Some(m) => store.get_media(m)?.episode_id,
        None => None,
    };
    let mid = match streamed {
        Some(ep) => {
            let m = store.get_or_create_media("local", &uri, &item.title)?;
            store.attach_media(m.id, Some(ep))?;
            m.id
        }
        None => store.add_remote_item(&store.get_subscription(item.subscription_id)?, &item.remote(), "local", &uri, true)?,
    };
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

    fn store_with(provider: &str, action: &str) -> (Store, i64, Subscription) {
        let store = Store::new(db::open_memory().unwrap());
        let w = store.create_work("anime", "Show").unwrap();
        let sub = Subscription { work_id: w.id, provider: provider.into(), url: "https://x/rss".into(), action: action.into(), enabled: true, ..Default::default() };
        let sub = store.save_subscription(&sub).unwrap();
        (store, w.id, sub)
    }

    fn item(guid: &str, title: &str) -> RemoteItem {
        let p = parse_filename(title, &[]);
        RemoteItem { guid: guid.into(), title: title.into(), url: format!("https://x/{guid}"), episode: p.episode, season: p.season, ..Default::default() }
    }

    /// (season, episode number, its sources) of everything in the work.
    fn filed(store: &Store, work: i64) -> Vec<(i64, Option<f64>, Vec<String>)> {
        let d = store.work_detail(work).unwrap();
        d.seasons.iter().flat_map(|s| s.episodes.iter().map(|e| (s.season.number, e.episode.number, e.media.iter().map(|m| m.uri.clone()).collect()))).collect()
    }

    #[test]
    fn failed_first_check_keeps_the_baseline() {
        let (store, _, sub) = store_with("feed", "open");
        record_error(&store, sub.id, "offline").unwrap();
        let sub = store.get_subscription(sub.id).unwrap();
        assert_eq!(sub.last_error, "offline");
        let rep = apply(&store, &sub, vec![item("1", "Show - 01"), item("2", "Show - 02")]).unwrap();
        assert!(rep.new_items.is_empty() && rep.open_urls.is_empty());
        // A failure later on doesn't bring the baseline back.
        record_error(&store, sub.id, "offline").unwrap();
        let rep = apply(&store, &sub, vec![item("1", "Show - 01"), item("3", "Show - 03")]).unwrap();
        assert_eq!(rep.open_urls, ["https://x/3"]);
    }

    #[test]
    fn edited_source_gets_a_new_baseline() {
        let (store, _, sub) = store_with("feed", "download");
        apply(&store, &sub, vec![item("1", "Show - 01")]).unwrap();
        let edit = |f: &dyn Fn(&mut Subscription)| {
            let mut s = store.get_subscription(sub.id).unwrap();
            f(&mut s);
            store.save_subscription(&s).unwrap()
        };
        assert!(edit(&|s| s.action = "open".into()).last_checked.is_some(), "same source, same rules");
        let moved = edit(&|s| s.url = "https://y/rss".into());
        assert!(apply(&store, &sub, vec![item("9", "Show - 09")]).is_err(), "fetched from the old address");
        assert!(apply(&store, &moved, vec![item("2", "Show - 02")]).unwrap().new_items.is_empty());
        let loose = edit(&|s| s.exclude_pattern = "720p".into());
        assert!(apply(&store, &loose, vec![item("3", "Show - 03")]).unwrap().new_items.is_empty());
        assert_eq!(apply(&store, &loose, vec![item("4", "Show - 04")]).unwrap().new_items.len(), 1);
    }

    #[test]
    fn typed_source_address() {
        let (store, _, sub) = store_with("feed", "notify");
        let save = |provider: &str, url: &str| store.save_subscription(&Subscription { provider: provider.into(), url: url.into(), ..store.get_subscription(sub.id).unwrap() }).map(|s| s.url);
        assert_eq!(save("youtube", " www.youtube.com/playlist?list=x ").unwrap(), "https://www.youtube.com/playlist?list=x");
        assert_eq!(save("plugin:x", "show:12").unwrap(), "show:12");
        assert!(save("feed", "show 12").is_err());
        // Stored without https:// before: saving it again is no reason for a new baseline.
        store.conn.execute("UPDATE subscriptions SET provider='youtube', url='youtu.be/x', last_checked=5", []).unwrap();
        assert_eq!(save("youtube", "youtu.be/x").unwrap(), "https://youtu.be/x");
        assert_eq!(store.get_subscription(sub.id).unwrap().last_checked, Some(5));
    }

    #[test]
    fn migration_restores_a_first_check_that_only_failed() {
        let path = std::env::temp_dir().join(format!("acgnm-tracker-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        db::create_old(&path, 6)
            .unwrap()
            .execute_batch(
                "INSERT INTO works (id, kind, title, created_at, updated_at) VALUES (1, 'anime', 'Show', 1, 1);
                 INSERT INTO subscriptions (id, work_id, provider, url, last_checked, last_error, created_at) VALUES (1, 1, 'feed', 'a', 5, 'offline', 1), (2, 1, 'feed', 'b', 5, 'offline', 1);
                 INSERT INTO feed_items (subscription_id, guid, title, url, episode, status, found_at) VALUES (2, 'g', 'Show S2 - 05', 'https://x/5', 5, 'new', 1);",
            )
            .unwrap();
        let store = Store::new(db::open(&path).unwrap());
        assert_eq!(store.get_subscription(1).unwrap().last_checked, None);
        assert_eq!(store.get_subscription(2).unwrap().last_checked, Some(5));
        add_found(&store, store.list_feed_items(None, 10).unwrap()[0].id).unwrap();
        assert_eq!(filed(&store, 1), [(2, Some(5.0), vec!["https://x/5".to_string()])], "season read from the title");
        drop(store);
        for ext in ["db", "db-wal", "db-shm"] {
            let _ = std::fs::remove_file(path.with_extension(ext));
        }
    }

    #[test]
    fn unnumbered_items_stay_apart() {
        let (store, w, sub) = store_with("youtube", "add");
        apply(&store, &sub, vec![item("a", "Making of"), item("b", "Interview")]).unwrap();
        apply(&store, &sub, vec![item("c", "Interview")]).unwrap();
        let one = |g: &str| (1, None, vec![format!("https://x/{g}")]);
        assert_eq!(filed(&store, w), [one("a"), one("b"), one("c")]);
        // Downloading one that is already streamed adds the file to its own episode.
        let b = store.list_feed_items(None, 10).unwrap().into_iter().find(|i| i.guid == "b").unwrap();
        file_download(&store, b.id, std::path::Path::new("b.mkv")).unwrap();
        assert_eq!(filed(&store, w)[1].2, ["b.mkv", "https://x/b"]);
        assert_eq!(filed(&store, w).len(), 3);
    }

    #[test]
    fn season_survives_until_the_item_is_filed() {
        let (store, w, sub) = store_with("plugin:x", "notify");
        apply(&store, &sub, vec![]).unwrap();
        let mk = |n: f64| RemoteItem { season: Some(2), episode: Some(n), ..item(&n.to_string(), "Show") };
        let rep = apply(&store, &sub, vec![mk(5.0), mk(6.0)]).unwrap();
        add_found(&store, rep.new_items[0].id).unwrap();
        file_download(&store, rep.new_items[1].id, std::path::Path::new("6.mkv")).unwrap();
        assert_eq!(filed(&store, w).iter().map(|x| (x.0, x.1)).collect::<Vec<_>>(), [(2, Some(5.0)), (2, Some(6.0))]);
    }

    #[test]
    fn feed_streams_the_enclosure() {
        for action in ["add", "notify"] {
            let (store, w, sub) = store_with("feed", action);
            apply(&store, &sub, vec![]).unwrap();
            let with = |n: &str, link: &str| RemoteItem { download_url: Some(link.into()), ..item(n, &format!("Show - 0{n}")) };
            let rep = apply(&store, &sub, vec![with("1", "https://x/1.mkv"), with("2", "https://x/2.torrent")]).unwrap();
            for i in &rep.new_items {
                add_found(&store, i.id).unwrap();
            }
            assert_eq!(filed(&store, w).into_iter().flat_map(|x| x.2).collect::<Vec<_>>(), ["https://x/1.mkv", "https://x/2"], "{action}");
        }
    }

    #[test]
    fn baseline_does_not_fill_the_list() {
        let (store, _, sub) = store_with("feed", "notify");
        apply(&store, &sub, vec![]).unwrap();
        apply(&store, &sub, vec![RemoteItem { published: Some(1), ..item("1", "Show - 01") }]).unwrap();
        let other = store.save_subscription(&Subscription { id: 0, url: "https://y".into(), ..sub }).unwrap();
        apply(&store, &other, (0..5).map(|n| item(&format!("o{n}"), "Song")).collect()).unwrap();
        let listed = store.list_feed_items(None, 3).unwrap();
        assert_eq!(listed.iter().map(|i| i.guid.as_str()).collect::<Vec<_>>(), ["1"]);
        assert_eq!(store.list_feed_items(Some("baseline"), 10).unwrap().len(), 5);
    }

    #[test]
    fn import_playlist() {
        let (store, _, _) = store_with("youtube", "add");
        let import = |items| import(&store, "youtube", "https://x/list", "anime", "MAD", items);
        let one = |g: &str, n: Option<f64>| (1, n, vec![format!("https://x/{g}")]);
        let w = import(vec![item("a", "Song"), item("b", "Other")]).unwrap();
        assert_eq!(filed(&store, w), [one("a", Some(1.0)), one("b", Some(2.0))]);
        // Some are numbered: the others aren't squeezed in between.
        let w = import(vec![item("c", "Making of"), item("d", "Show 第1話")]).unwrap();
        assert_eq!(filed(&store, w), [one("d", Some(1.0)), one("c", None)]);

        let count = || store.conn.query_row("SELECT (SELECT COUNT(*) FROM works) * 1000 + (SELECT COUNT(*) FROM media)", [], |r| r.get::<_, i64>(0)).unwrap();
        let before = count();
        assert!(import(vec![]).is_err());
        assert!(import(vec![RemoteItem { single: true, ..item("s", "Song") }]).is_err());
        store.conn.execute_batch("CREATE TEMP TRIGGER t BEFORE INSERT ON media WHEN NEW.uri LIKE '%/bad' BEGIN SELECT RAISE(ABORT, 'x'); END").unwrap();
        assert!(import(vec![item("e", "Song"), item("bad", "Other")]).is_err());
        assert_eq!(count(), before, "a failed import leaves nothing behind");
    }
}
