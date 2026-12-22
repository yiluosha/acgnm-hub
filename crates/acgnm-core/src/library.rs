use crate::anchors;
use crate::db::{self, now};
use crate::model::*;
use crate::parse::title_key;
use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// User-adjustable library behaviour (from settings; no database columns).
#[derive(Debug, Clone)]
pub struct Rules {
    /// An episode counts as watched once this share of it has been played (0–100).
    pub finish_percent: f64,
    /// …or once fewer than this many seconds are left (credits). 0 turns this rule off. Only for videos
    /// longer than 3 minutes, and never earlier than 80 % in, so it can't mark a short video watched early.
    pub finish_tail_secs: f64,
    /// Set a work's watch status from viewing history (see `Store::refresh_auto_status`).
    pub auto_status: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Rules { finish_percent: 92.0, finish_tail_secs: 90.0, auto_status: true }
    }
}

impl Rules {
    pub fn is_finished(&self, position: f64, duration: Option<f64>) -> bool {
        match duration {
            Some(d) if d > 0.0 => {
                let pct = self.finish_percent.clamp(1.0, 100.0) / 100.0;
                let share = position / d;
                share >= pct || (self.finish_tail_secs > 0.0 && d > 180.0 && d - position < self.finish_tail_secs && share >= 0.8)
            }
            _ => false,
        }
    }

    pub fn resume_position(&self, p: Option<&Progress>, duration: Option<f64>) -> f64 {
        match p {
            Some(p) if p.position > 5.0 && !self.is_finished(p.position, duration.or(p.duration)) => p.position,
            _ => 0.0,
        }
    }
}

/// Default rule: ≥ 92 %, or fewer than 90 s left once past 80 % (videos over 3 min).
pub fn is_finished(position: f64, duration: Option<f64>) -> bool {
    Rules::default().is_finished(position, duration)
}

pub fn resume_position(p: Option<&Progress>, duration: Option<f64>) -> f64 {
    Rules::default().resume_position(p, duration)
}

/// Episode kinds that decide whether a work is finished (specials, OP/ED and PVs don't).
const COUNTED_KINDS: &str = "('main','movie')";
/// Episode kinds whose playback doesn't count as "started watching".
const IGNORED_KINDS: &str = "('op','ed','pv')";

pub fn score_to_db(score: f64) -> Result<i64> {
    if !(0.0..=10.0).contains(&score) || score.is_nan() {
        bail!("評分必須在 0.0 到 10.0 之間");
    }
    Ok((score * 10.0).round() as i64)
}

fn score_from_db(v: Option<i64>) -> Option<f64> {
    v.map(|s| s as f64 / 10.0)
}

pub struct Store {
    pub conn: Connection,
    pub rules: Rules,
    /// Folder of the pictures that `works.cover` = "cover/<file>" names. When set, a file is deleted as soon
    /// as the last work using it is gone or has another cover.
    pub covers_dir: Option<PathBuf>,
}

const WORK_COLS: &str = "w.id, w.kind, w.title, w.title_native, w.title_alt, w.year, w.synopsis, w.cover, w.watch_status, w.favorite, w.universe_id, w.external_ids, w.created_at, w.updated_at, w.doujin, w.reader";

fn row_work(r: &Row) -> rusqlite::Result<Work> {
    let alt: String = r.get(4)?;
    let ext: String = r.get(11)?;
    Ok(Work {
        id: r.get(0)?,
        kind: r.get(1)?,
        title: r.get(2)?,
        title_native: r.get(3)?,
        title_alt: alt.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect(),
        year: r.get(5)?,
        synopsis: r.get(6)?,
        cover: r.get(7)?,
        watch_status: r.get(8)?,
        favorite: r.get(9)?,
        universe_id: r.get(10)?,
        external_ids: serde_json::from_str(&ext).unwrap_or(serde_json::json!({})),
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
        doujin: r.get(14)?,
        reader: serde_json::from_str(&r.get::<_, String>(15)?).unwrap_or(serde_json::json!({})),
    })
}

fn row_season(r: &Row) -> rusqlite::Result<Season> {
    Ok(Season {
        id: r.get(0)?,
        work_id: r.get(1)?,
        number: r.get(2)?,
        title: r.get(3)?,
        kind: r.get(4)?,
        year: r.get(5)?,
        sort_order: r.get(6)?,
        skip_intro_start: r.get(7)?,
        skip_intro_end: r.get(8)?,
        skip_outro_start: r.get(9)?,
    })
}
const SEASON_COLS: &str = "id, work_id, number, title, kind, year, sort_order, skip_intro_start, skip_intro_end, skip_outro_start";

fn row_episode(r: &Row) -> rusqlite::Result<Episode> {
    Ok(Episode { id: r.get(0)?, season_id: r.get(1)?, number: r.get(2)?, title: r.get(3)?, kind: r.get(4)?, is_new: r.get(5)?, watched: r.get(6)? })
}
const EP_COLS: &str = "id, season_id, number, title, kind, is_new, watched";
/// SQL: episode `e` has been watched.
const WATCHED: &str = "(e.watched=1 OR EXISTS (SELECT 1 FROM media m JOIN progress p ON p.media_id=m.id WHERE m.episode_id=e.id AND p.finished=1))";

fn row_media(r: &Row) -> rusqlite::Result<Media> {
    Ok(Media {
        id: r.get(0)?,
        episode_id: r.get(1)?,
        source: r.get(2)?,
        uri: r.get(3)?,
        title: r.get(4)?,
        duration: r.get(5)?,
        missing: r.get(6)?,
        added_at: r.get(7)?,
        format: r.get(8)?,
        lang: r.get(9)?,
        uid: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
    })
}
const MEDIA_COLS: &str = "id, episode_id, source, uri, title, duration, missing, added_at, format, lang, uid";

/// Position in a reading format where reopening should land: where you left off, or the start again if
/// that was the end.
pub fn resume_reading(p: Option<&Progress>) -> f64 {
    match p {
        Some(p) if p.finished && p.duration.is_some_and(|d| p.position >= d * 0.97 - 2.0) => 0.0,
        Some(p) => p.position,
        None => 0.0,
    }
}

/// Begun but not at the very start: seconds for videos, any page for reading formats.
fn has_begun(m: &Media, position: f64) -> bool {
    position > if m.is_reading() { 0.0 } else { 5.0 }
}

/// SQL condition for the episodes (`e`) that belong to a target with id ?1.
fn episodes_of(target_type: &str) -> Result<&'static str> {
    Ok(match target_type {
        "media" => "e.id=(SELECT episode_id FROM media WHERE id=?1)",
        "episode" => "e.id=?1",
        "season" => "e.season_id=?1",
        "work" => "e.season_id IN (SELECT id FROM seasons WHERE work_id=?1)",
        _ => bail!("無法標記 {target_type}"),
    })
}

fn is_main(e: &Episode) -> bool {
    matches!(e.kind.as_str(), "main" | "movie")
}

/// The one entry of `into` that `x`, one of `from`, matches. None when several on either side do: merging can't
/// be undone, so nothing is guessed.
fn only_match<'a, T>(x: &T, from: &[T], into: &'a [T], same: impl Fn(&T, &T) -> bool) -> Option<&'a T> {
    let mut found = into.iter().filter(|t| same(t, x));
    let t = found.next()?;
    (found.next().is_none() && from.iter().filter(|s| same(t, s)).count() == 1).then_some(t)
}

/// The season that `s` becomes part of when its work is merged. `same_work`: the works share a name.
fn same_season<'a>(s: &Season, from: &[Season], into: &'a [Season], same_work: bool) -> Option<&'a Season> {
    let reading = reading_unit(&s.kind).is_some();
    // Volumes and chapters go by kind and videos by number, like the scanners. A season 1 can be a movie or a series.
    let counted = |a: &Season, b: &Season| if reading || reading_unit(&a.kind).is_some() { a.kind == b.kind } else { a.number == b.number && (a.number == 0 || a.kind == b.kind) };
    let found = only_match(s, from, into, |a, b| counted(a, b) && a.title.trim() == b.title.trim())
        // The other work may just not have a title for it. For books that would be a list of one volume among others.
        .or_else(|| only_match(s, from, into, counted).filter(|t| !reading && (t.title.trim().is_empty() || s.title.trim().is_empty())));
    found.filter(|t| (s.kind != "movie" || same_work) && (t.year.is_none() || s.year.is_none() || t.year == s.year))
}

/// The episode that `e` becomes another source of, in a season that is merged into another.
fn same_episode<'a>(e: &EpisodeView, from: &[EpisodeView], into: &'a [EpisodeView], reading: bool, same_work: bool) -> Option<&'a EpisodeView> {
    let title = |x: &EpisodeView| x.episode.title.trim().to_lowercase();
    let counted = |a: &EpisodeView, b: &EpisodeView| a.episode.kind == b.episode.kind && a.episode.number == b.episode.number;
    let langs = |e: &EpisodeView| e.media.iter().map(|m| m.lang.split('-').next().unwrap_or("").to_string()).collect::<Vec<_>>();
    let translated = |t: &EpisodeView| {
        let (a, b) = (langs(t), langs(e));
        reading && !a.is_empty() && !b.is_empty() && a.iter().chain(&b).all(|l| !l.is_empty()) && a.iter().all(|l| !b.contains(l))
    };
    let (numbered, untitled) = (e.episode.number.is_some(), title(e).is_empty());
    only_match(e, from, into, |a, b| counted(a, b) && title(a) == title(b)).filter(|_| numbered || !untitled).or_else(|| {
        only_match(e, from, into, counted).filter(|t| match (numbered, untitled && title(t).is_empty()) {
            (true, _) => untitled || title(t).is_empty() || translated(t),
            // Neither number nor title: a movie, an opening. For books only the other language of the only one there is.
            (false, true) if reading => into.len() == 1 && translated(t),
            (false, both) => both && same_work,
        })
    })
}

/// The source of an episode to open: the version that was being read or watched (e.g. the Japanese one), or
/// the preferred one. Never a file known to be gone.
fn playable(e: &EpisodeView) -> Option<&Media> {
    let begun = e.progress.as_ref().filter(|p| !p.finished).map(|p| p.media_id);
    let there = || e.media.iter().filter(|m| !m.missing);
    there().find(|m| Some(m.id) == begun).or_else(|| there().next())
}

fn row_progress(r: &Row) -> rusqlite::Result<Progress> {
    Ok(Progress { media_id: r.get(0)?, position: r.get(1)?, duration: r.get(2)?, finished: r.get(3)?, play_count: r.get(4)?, updated_at: r.get(5)? })
}

fn row_creator(r: &Row) -> rusqlite::Result<Creator> {
    Ok(Creator { id: r.get(0)?, name: r.get(1)?, name_native: r.get(2)?, kind: r.get(3)?, note: r.get(4)? })
}

pub fn episode_label(season: Option<&Season>, ep: &Episode) -> String {
    let num = ep.number.map(fmt_num).unwrap_or_default();
    // Comics and novels: volumes and chapters instead of seasons and episodes.
    if let Some((s, unit)) = season.and_then(|s| reading_unit(&s.kind).map(|u| (s, u))) {
        let core = if num.is_empty() { String::new() } else { format!("第 {num} {unit}") };
        return match (s.title.is_empty(), core.is_empty()) {
            (true, _) => core,
            (false, true) => s.title.clone(),
            (false, false) => format!("{} · {core}", s.title),
        };
    }
    let prefix = match ep.kind.as_str() {
        "sp" => "SP",
        "ova" => "OVA",
        "op" => "OP",
        "ed" => "ED",
        "pv" => "PV",
        "movie" => "",
        _ => "第",
    };
    let core = if prefix == "第" {
        if num.is_empty() { String::new() } else { format!("第 {num} 集") }
    } else {
        format!("{prefix}{num}")
    };
    match season {
        Some(s) if s.number > 1 || !s.title.is_empty() => {
            let st = if s.title.is_empty() { format!("第 {} 季", s.number) } else { s.title.clone() };
            if core.is_empty() { st } else { format!("{st} · {core}") }
        }
        _ => core,
    }
}

/// The word that counts episodes of a reading "season", or None for video seasons.
pub fn reading_unit(season_kind: &str) -> Option<&'static str> {
    match season_kind {
        "volume" => Some("卷"),
        "chapter" => Some("話"),
        "book" => Some("冊"),
        "art" => Some("張"),
        _ => None,
    }
}

pub fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") }
}

impl Store {
    pub fn new(conn: Connection) -> Self {
        Store { conn, rules: Rules::default(), covers_dir: None }
    }

    // ───────────────────────── works ─────────────────────────

    pub fn create_work(&self, kind: &str, title: &str) -> Result<Work> {
        let kind = if WORK_KINDS.contains(&kind) { kind } else { "anime" };
        let t = now();
        self.conn.execute(
            "INSERT INTO works (kind, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![kind, title.trim(), t],
        )?;
        let id = self.conn.last_insert_rowid();
        self.refresh_work_keys(id)?;
        self.get_work(id)
    }

    pub fn get_work(&self, id: i64) -> Result<Work> {
        self.conn
            .query_row(&format!("SELECT {WORK_COLS} FROM works w WHERE w.id = ?1"), [id], row_work)
            .optional()?
            .ok_or_else(|| anyhow!("找不到作品 #{id}"))
    }

    pub fn update_work(&self, id: i64, p: &WorkPatch) -> Result<Work> {
        let mut w = self.get_work(id)?;
        let old_cover = w.cover.clone();
        if let Some(v) = &p.kind {
            if !WORK_KINDS.contains(&v.as_str()) {
                bail!("未知的作品類型 {v}");
            }
            w.kind = v.clone();
        }
        if let Some(v) = &p.title {
            if v.trim().is_empty() {
                bail!("標題不可空白");
            }
            w.title = v.trim().into();
        }
        if let Some(v) = &p.title_native { w.title_native = v.trim().into(); }
        if let Some(v) = &p.title_alt { w.title_alt = v.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(); }
        if let Some(v) = p.year { w.year = v; }
        if let Some(v) = &p.synopsis { w.synopsis = v.clone(); }
        if let Some(v) = &p.cover { w.cover = v.clone(); }
        if let Some(v) = &p.watch_status {
            if !WATCH_STATUSES.contains(&v.as_str()) {
                bail!("未知的觀看狀態 {v}");
            }
            w.watch_status = v.clone();
        }
        if let Some(v) = p.favorite { w.favorite = v; }
        if let Some(v) = p.universe_id { w.universe_id = v; }
        if let Some(v) = &p.external_ids { w.external_ids = v.clone(); }
        self.conn.execute(
            "UPDATE works SET kind=?2, title=?3, title_native=?4, title_alt=?5, year=?6, synopsis=?7, cover=?8,
             watch_status=?9, favorite=?10, universe_id=?11, external_ids=?12, updated_at=?13 WHERE id=?1",
            params![
                id, w.kind, w.title, w.title_native, w.title_alt.join("\n"), w.year, w.synopsis, w.cover,
                w.watch_status, w.favorite, w.universe_id, w.external_ids.to_string(), now()
            ],
        )?;
        self.refresh_work_keys(id)?;
        if w.cover != old_cover {
            self.drop_cover(&old_cover);
        }
        self.get_work(id)
    }

    /// Delete a cover's file unless a work still uses it, here or in the copy kept from before an upgrade. Only
    /// plain names in the covers folder: `cover` can also be a page of a comic ("thumb/…"), and a synced one may
    /// be anything.
    pub(crate) fn drop_cover(&self, cover: &str) {
        let (Some(dir), Some(name)) = (&self.covers_dir, cover.strip_prefix("cover/")) else { return };
        if name.is_empty() || name.contains(['/', '\\', ':']) || name.contains("..") {
            return;
        }
        // Windows file names ignore case.
        let used = self.conn.query_row("SELECT EXISTS (SELECT 1 FROM works WHERE cover=?1 COLLATE NOCASE)", [cover], |r| r.get(0)).unwrap_or(true);
        if !used && !db::backup_has_cover(&self.conn, cover) {
            let _ = std::fs::remove_file(dir.join(name));
        }
    }

    /// All covers that name a file, to find out afterwards which ones a bigger change left unused.
    pub(crate) fn cover_files(&self) -> Result<HashSet<String>> {
        if self.covers_dir.is_none() {
            return Ok(HashSet::new());
        }
        let mut st = self.conn.prepare("SELECT DISTINCT cover FROM works WHERE cover LIKE 'cover/%'")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_work(&self, id: i64) -> Result<()> {
        let cover: Option<String> = self.conn.query_row("SELECT cover FROM works WHERE id=?1", [id], |r| r.get(0)).optional()?;
        let tx = self.conn.unchecked_transaction()?;
        // Keep media rows (and their progress) but detach them; drop comments/ratings tied to this work's tree.
        tx.execute(
            "DELETE FROM comments WHERE (target_type='work' AND target_id=?1)
             OR (target_type='season' AND target_id IN (SELECT id FROM seasons WHERE work_id=?1))
             OR (target_type='episode' AND target_id IN (SELECT e.id FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=?1))",
            [id],
        )?;
        tx.execute(
            "DELETE FROM ratings WHERE (target_type='work' AND target_id=?1)
             OR (target_type='season' AND target_id IN (SELECT id FROM seasons WHERE work_id=?1))
             OR (target_type='episode' AND target_id IN (SELECT e.id FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=?1))",
            [id],
        )?;
        self.remove("work", id)?;
        tx.commit()?;
        self.drop_cover(&cover.unwrap_or_default());
        Ok(())
    }

    /// Delete a work, season or episode because the user said so. Its files stay on disk and are hidden, or the
    /// next scan would file them again; the mark on the tombstone has other devices do the same with theirs.
    fn remove(&self, target_type: &str, id: i64) -> Result<()> {
        let table = format!("{target_type}s");
        let uid: Option<String> = self.conn.query_row(&format!("SELECT uid FROM {table} WHERE id=?1"), [id], |r| r.get(0)).optional()?.flatten();
        let files = self.conn.execute(&format!("UPDATE media SET hidden=1 WHERE episode_id IN (SELECT e.id FROM episodes e WHERE {})", episodes_of(target_type)?), [id])?;
        self.conn.execute(&format!("DELETE FROM {table} WHERE id=?1"), [id])?;
        // Without files it was tidying up, which says nothing about files elsewhere.
        if files > 0 {
            self.mark_removed(&table, &uid.unwrap_or_default())?;
        }
        Ok(())
    }

    /// Let the scanner file removed files below this folder again. Returns how many there are.
    pub fn unhide_under(&self, dir: &std::path::Path) -> Result<usize> {
        let removed: Vec<(i64, String)> = {
            let mut st = self.conn.prepare("SELECT id, uri FROM media WHERE hidden=1 AND source='local' AND episode_id IS NULL")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut n = 0;
        for (id, _) in removed.iter().filter(|(_, uri)| std::path::Path::new(uri).starts_with(dir)) {
            n += self.conn.execute("UPDATE media SET hidden=0 WHERE id=?1", [id])?;
        }
        Ok(n)
    }

    /// Merge `from` into `into`: seasons and episodes (equal ones become one, with the sources of both), tags,
    /// creators, relations, comments, ratings (kept if target had none).
    pub fn merge_works(&self, into: i64, from: i64) -> Result<()> {
        if into == from {
            bail!("不能把作品合併到自己");
        }
        let cover = self.get_work(from)?.cover;
        let tx = self.conn.unchecked_transaction()?;
        self.merge_seasons(into, from)?;
        tx.execute("UPDATE works SET cover=?2 WHERE id=?1 AND cover=''", params![into, cover])?;
        tx.execute("INSERT OR IGNORE INTO work_tags (work_id, tag_id) SELECT ?1, tag_id FROM work_tags WHERE work_id=?2", params![into, from])?;
        tx.execute("INSERT OR IGNORE INTO work_creators (work_id, creator_id, role) SELECT ?1, creator_id, role FROM work_creators WHERE work_id=?2", params![into, from])?;
        tx.execute("INSERT OR IGNORE INTO relations (from_work, to_work, kind) SELECT ?1, to_work, kind FROM relations WHERE from_work=?2 AND to_work<>?1", params![into, from])?;
        tx.execute("INSERT OR IGNORE INTO relations (from_work, to_work, kind) SELECT from_work, ?1, kind FROM relations WHERE to_work=?2 AND from_work<>?1", params![into, from])?;
        self.move_feedback("work", from, "work", into)?;
        tx.execute("INSERT OR IGNORE INTO work_keys (work_id, key) SELECT ?1, key FROM work_keys WHERE work_id=?2", params![into, from])?;
        tx.execute("UPDATE subscriptions SET work_id=?1 WHERE work_id=?2", params![into, from])?;
        tx.execute("UPDATE works SET doujin=1 WHERE id=?1 AND doujin=0 AND EXISTS (SELECT 1 FROM works WHERE id=?2 AND doujin=1)", params![into, from])?;
        tx.execute("UPDATE doujin_origins SET work_id=?1 WHERE work_id=?2", params![into, from])?;
        tx.execute("UPDATE doujin_origins SET origin_work_id=?1 WHERE origin_work_id=?2", params![into, from])?;
        // The merged work can't be its own original, nor list the same original twice.
        tx.execute(
            "DELETE FROM doujin_origins WHERE origin_work_id=work_id OR id NOT IN
               (SELECT min(id) FROM doujin_origins GROUP BY work_id, COALESCE('w'||origin_work_id, 'u'||universe_id, 'n'||lower(name)))",
            [],
        )?;
        tx.execute("DELETE FROM works WHERE id=?1", [from])?;
        self.refresh_auto_status(into)?;
        tx.commit()?;
        self.drop_cover(&cover);
        Ok(())
    }

    /// Only what is clearly the same becomes one; everything else moves over as it is.
    fn merge_seasons(&self, into: i64, from: i64) -> Result<()> {
        // Two films in one work are both "season 1" without a number or title: only their names tell them apart.
        let same_work: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM work_keys a JOIN work_keys b ON b.key=a.key WHERE a.work_id=?1 AND b.work_id=?2)
               AND NOT EXISTS (SELECT 1 FROM works a JOIN works b ON b.year<>a.year WHERE a.id=?1 AND b.id=?2)",
            [into, from],
            |r| r.get(0),
        )?;
        let old_title = self.get_work(from)?.title;
        let (have, incoming) = (self.seasons(into)?, self.seasons(from)?);
        for s in &incoming {
            let reading = reading_unit(&s.kind).is_some();
            let Some(t) = same_season(s, &incoming, &have, same_work) else {
                // Beside another season of that number, it needs a name to be told apart.
                let title = if !reading && s.title.is_empty() && have.iter().any(|t| t.number == s.number) { &old_title } else { &s.title };
                self.conn.execute("UPDATE seasons SET work_id=?1, title=?3 WHERE id=?2", params![into, s.id, title])?;
                continue;
            };
            let (there, eps) = (self.episode_views(t.id)?, self.episode_views(s.id)?);
            for e in &eps {
                if let Some(x) = same_episode(e, &eps, &there, reading, same_work) {
                    self.merge_episode(x.episode.id, &e.episode)?;
                    continue;
                }
                let nameless = |e: &Episode| e.number.is_none() && e.title.is_empty();
                let clash = nameless(&e.episode) && there.iter().any(|x| nameless(&x.episode) && x.episode.kind == e.episode.kind);
                let title = if clash { &old_title } else { &e.episode.title };
                self.conn.execute("UPDATE episodes SET season_id=?1, title=?3 WHERE id=?2", params![t.id, e.episode.id, title])?;
            }
            self.move_feedback("season", s.id, "season", t.id)?;
            self.conn.execute("UPDATE subscriptions SET season_id=?1 WHERE season_id=?2", params![t.id, s.id])?;
            let mut p = SeasonPatch { year: Some(t.year.or(s.year)), ..Default::default() };
            if t.title.is_empty() {
                p.title = Some(s.title.clone());
            }
            if t.skip_intro_start.or(t.skip_intro_end).or(t.skip_outro_start).is_none() {
                (p.skip_intro_start, p.skip_intro_end, p.skip_outro_start) = (Some(s.skip_intro_start), Some(s.skip_intro_end), Some(s.skip_outro_start));
            }
            self.update_season(t.id, &p)?;
            self.conn.execute("DELETE FROM seasons WHERE id=?1", [s.id])?;
        }
        Ok(())
    }

    /// Progress belongs to the sources, so it comes along with them.
    fn merge_episode(&self, into: i64, from: &Episode) -> Result<()> {
        self.conn.execute("UPDATE media SET episode_id=?1 WHERE episode_id=?2", params![into, from.id])?;
        self.move_feedback("episode", from.id, "episode", into)?;
        self.conn.execute(
            "UPDATE episodes SET title=CASE title WHEN '' THEN ?2 ELSE title END, is_new=min(is_new, ?3), watched=max(watched, ?4) WHERE id=?1",
            params![into, from.title, from.is_new, from.watched],
        )?;
        self.conn.execute("DELETE FROM episodes WHERE id=?1", [from.id])?;
        Ok(())
    }

    pub(crate) fn refresh_work_keys(&self, id: i64) -> Result<()> {
        let w = self.get_work(id)?;
        let mut keys: Vec<String> = vec![title_key(&w.title), title_key(&w.title_native)];
        keys.extend(w.title_alt.iter().map(|t| title_key(t)));
        // Keep keys added by the scanner (folder names etc.), add current titles.
        for k in keys.into_iter().filter(|k| !k.is_empty()) {
            self.conn.execute("INSERT OR IGNORE INTO work_keys (work_id, key) VALUES (?1, ?2)", params![id, k])?;
        }
        Ok(())
    }

    pub fn add_work_key(&self, id: i64, name: &str) -> Result<()> {
        let k = title_key(name);
        if !k.is_empty() {
            self.conn.execute("INSERT OR IGNORE INTO work_keys (work_id, key) VALUES (?1, ?2)", params![id, k])?;
        }
        Ok(())
    }

    /// The work of this title that could be what `kind` says: a video is never filed into the comic or novel
    /// of the same name, nor the other way round.
    pub fn find_work_of_kind(&self, title: &str, kind: &str) -> Result<Option<i64>> {
        let video = !matches!(kind, "comic" | "novel" | "illustration");
        Ok(self
            .conn
            .query_row(
                "SELECT k.work_id FROM work_keys k JOIN works w ON w.id=k.work_id
                 WHERE k.key=?1 AND k.key<>'' AND (w.kind=?2 OR (?3 AND w.kind NOT IN ('comic','novel','illustration')))
                 ORDER BY w.kind=?2 DESC, w.kind IN ('anime','movie') DESC, w.id LIMIT 1",
                rusqlite::params![title_key(title), kind, video],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn find_work_by_title(&self, title: &str) -> Result<Option<i64>> {
        let k = title_key(title);
        if k.is_empty() {
            return Ok(None);
        }
        Ok(self.conn.query_row("SELECT work_id FROM work_keys WHERE key=?1 LIMIT 1", [k], |r| r.get(0)).optional()?)
    }

    pub fn list_works(&self, f: &WorkFilter) -> Result<Vec<WorkSummary>> {
        let mut wh: Vec<String> = vec!["1=1".into()];
        let mut args: Vec<rusqlite::types::Value> = vec![];
        use rusqlite::types::Value as V;
        if let Some(k) = &f.kind {
            wh.push("w.kind = ?".into());
            args.push(V::Text(k.clone()));
        }
        if !f.not_kinds.is_empty() {
            wh.push(format!("w.kind NOT IN ({})", vec!["?"; f.not_kinds.len()].join(",")));
            args.extend(f.not_kinds.iter().cloned().map(V::Text));
        }
        if let Some(s) = &f.watch_status {
            wh.push("w.watch_status = ?".into());
            args.push(V::Text(s.clone()));
        }
        if let Some(d) = f.doujin {
            wh.push(format!("w.doujin = {}", d as i64));
        }
        if let Some(true) = f.favorite {
            wh.push("w.favorite = 1".into());
        }
        if !f.tag_ids.is_empty() {
            let ph = vec!["?"; f.tag_ids.len()].join(",");
            if f.tag_mode.as_deref() == Some("any") {
                wh.push(format!("w.id IN (SELECT work_id FROM work_tags WHERE tag_id IN ({ph}))"));
            } else {
                wh.push(format!(
                    "w.id IN (SELECT work_id FROM work_tags WHERE tag_id IN ({ph}) GROUP BY work_id HAVING COUNT(*) = {})",
                    f.tag_ids.len()
                ));
            }
            args.extend(f.tag_ids.iter().map(|t| V::Integer(*t)));
        }
        if let Some(c) = f.creator_id {
            wh.push("w.id IN (SELECT work_id FROM work_creators WHERE creator_id = ?)".into());
            args.push(V::Integer(c));
        }
        if let Some(q) = f.query.as_ref().map(|q| q.trim()).filter(|q| !q.is_empty()) {
            let like = like(q);
            // Nothing is left of a symbol like ★ in a key, and an empty key would match every work.
            let key = title_key(q);
            let by_key = if key.is_empty() { "" } else { " OR w.id IN (SELECT work_id FROM work_keys WHERE key LIKE ?)" };
            wh.push(format!("(w.title LIKE ? ESCAPE '\\' OR w.title_native LIKE ? ESCAPE '\\' OR w.title_alt LIKE ? ESCAPE '\\'{by_key})"));
            args.extend([V::Text(like.clone()), V::Text(like.clone()), V::Text(like)]);
            if !key.is_empty() {
                args.push(V::Text(format!("%{key}%")));
            }
        }
        if let Some(m) = f.min_score {
            wh.push("r.score >= ?".into());
            args.push(V::Integer((m * 10.0).round() as i64));
        }
        let desc = f.desc.unwrap_or(false);
        let order = match f.sort.as_deref().unwrap_or("recent") {
            "title" => format!("w.title COLLATE NOCASE {}", if desc { "DESC" } else { "ASC" }),
            "year" => format!("w.year IS NULL, w.year {}", if desc { "DESC" } else { "ASC" }),
            "score" => format!("r.score IS NULL, r.score {}", if desc { "ASC" } else { "DESC" }),
            "added" => format!("w.created_at {}", if desc { "ASC" } else { "DESC" }),
            "updated" => format!("w.updated_at {}", if desc { "ASC" } else { "DESC" }),
            _ => format!("COALESCE(lp.t, w.updated_at) {}", if desc { "ASC" } else { "DESC" }),
        };
        let sql = format!(
            "SELECT w.id FROM works w
             LEFT JOIN ratings r ON r.target_type='work' AND r.target_id=w.id
             LEFT JOIN (SELECT s.work_id, MAX(p.updated_at) t FROM progress p JOIN media m ON m.id=p.media_id
                        JOIN episodes e ON e.id=m.episode_id JOIN seasons s ON s.id=e.season_id GROUP BY s.work_id) lp ON lp.work_id=w.id
             WHERE {} ORDER BY {} LIMIT {} OFFSET {}",
            wh.join(" AND "),
            order,
            f.limit.unwrap_or(500).clamp(1, 20_000),
            f.offset.unwrap_or(0).max(0)
        );
        let ids: Vec<i64> = {
            let mut st = self.conn.prepare(&sql)?;
            let rows = st.query_map(rusqlite::params_from_iter(args), |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        self.summaries(&ids)
    }

    pub fn summaries(&self, ids: &[i64]) -> Result<Vec<WorkSummary>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let ph = ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT w.id, w.kind, w.title, w.title_native, w.year, w.cover, w.watch_status, w.favorite, w.updated_at,
                (SELECT score FROM ratings WHERE target_type='work' AND target_id=w.id),
                (SELECT COUNT(*) FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=w.id AND e.kind IN ('main','movie')),
                (SELECT COUNT(*) FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=w.id AND e.kind IN ('main','movie') AND {WATCHED}),
                (SELECT COUNT(*) FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=w.id AND e.is_new=1),
                (SELECT MAX(p.updated_at) FROM progress p JOIN media m ON m.id=p.media_id JOIN episodes e ON e.id=m.episode_id
                    JOIN seasons s ON s.id=e.season_id WHERE s.work_id=w.id),
                (SELECT COUNT(*) FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=w.id
                    AND EXISTS (SELECT 1 FROM media m WHERE m.episode_id=e.id)
                    AND NOT EXISTS (SELECT 1 FROM media m WHERE m.episode_id=e.id AND m.missing=0)),
                w.doujin,
                (SELECT m.id FROM media m JOIN episodes e ON e.id=m.episode_id JOIN seasons s ON s.id=e.season_id WHERE s.work_id=w.id
                    ORDER BY m.missing, m.source<>'local', s.sort_order, s.number, e.number, m.id LIMIT 1)
             FROM works w WHERE w.id IN ({ph})"
        );
        let mut map: HashMap<i64, WorkSummary> = HashMap::new();
        {
            let mut st = self.conn.prepare(&sql)?;
            let rows = st.query_map([], |r| {
                Ok(WorkSummary {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    title: r.get(2)?,
                    title_native: r.get(3)?,
                    year: r.get(4)?,
                    cover: r.get(5)?,
                    watch_status: r.get(6)?,
                    favorite: r.get(7)?,
                    updated_at: r.get(8)?,
                    score: score_from_db(r.get(9)?),
                    episode_count: r.get(10)?,
                    watched_count: r.get(11)?,
                    new_count: r.get(12)?,
                    last_played_at: r.get(13)?,
                    missing_count: r.get(14)?,
                    doujin: r.get(15)?,
                    media_id: r.get(16)?,
                    tags: vec![],
                })
            })?;
            for w in rows {
                let w = w?;
                map.insert(w.id, w);
            }
        }
        {
            let mut st = self.conn.prepare(&format!(
                "SELECT wt.work_id, t.id, t.name, t.color FROM work_tags wt JOIN tags t ON t.id=wt.tag_id WHERE wt.work_id IN ({ph}) ORDER BY t.name COLLATE NOCASE"
            ))?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, TagRef { id: r.get(1)?, name: r.get(2)?, color: r.get(3)? })))?;
            for row in rows {
                let (wid, t) = row?;
                if let Some(w) = map.get_mut(&wid) {
                    w.tags.push(t);
                }
            }
        }
        Ok(ids.iter().filter_map(|i| map.remove(i)).collect())
    }

    pub fn work_detail(&self, id: i64) -> Result<WorkDetail> {
        let work = self.get_work(id)?;
        let seasons = self.season_views(id)?;
        let tags = self.work_tags(id)?;
        let score = self.get_rating("work", id)?;
        let creators = self.work_creators(id)?;
        let related = self.related_works(id)?;
        let universe = match work.universe_id {
            Some(u) => self.conn.query_row("SELECT id, name, note FROM universes WHERE id=?1", [u], |r| {
                Ok(Universe { id: r.get(0)?, name: r.get(1)?, note: r.get(2)? })
            }).optional()?,
            None => None,
        };
        let same_universe = match work.universe_id {
            Some(u) => {
                let ids: Vec<i64> = self.ids("SELECT id FROM works WHERE universe_id=?1 AND id<>?2 AND doujin=0 ORDER BY year, title", params![u, id])?;
                self.summaries(&ids)?
            }
            None => vec![],
        };
        let mut same_creator = vec![];
        for cr in &creators {
            if same_creator.iter().any(|c: &CreatorWorks| c.creator.id == cr.creator.id) {
                if let Some(c) = same_creator.iter_mut().find(|c: &&mut CreatorWorks| c.creator.id == cr.creator.id) {
                    c.roles.push(cr.role.clone());
                }
                continue;
            }
            let ids = self.ids(
                "SELECT DISTINCT w.id FROM works w JOIN work_creators wc ON wc.work_id=w.id WHERE wc.creator_id=?1 AND w.id<>?2 ORDER BY w.year, w.title",
                params![cr.creator.id, id],
            )?;
            if !ids.is_empty() {
                same_creator.push(CreatorWorks { creator: cr.creator.clone(), roles: vec![cr.role.clone()], works: self.summaries(&ids)? });
            }
        }
        let comment_count = self.comment_count_tree("work", id)?;
        let next_up = self.next_up(id)?;
        let origins = self.doujin_origins(id)?;
        let doujins = self.doujins_of(id, work.universe_id)?;
        let same_title = self.same_title(&work)?;
        Ok(WorkDetail { work, seasons, tags, score, creators, related, universe, same_universe, origins, doujins, same_title, same_creator, comment_count, next_up })
    }

    /// The anime, comic or novel of the same name that isn't linked yet: most likely the original or an
    /// adaptation, offered on the work page.
    fn same_title(&self, w: &Work) -> Result<Vec<WorkSummary>> {
        if w.doujin || w.kind == "illustration" {
            return Ok(vec![]);
        }
        let ids = self.ids(
            "SELECT DISTINCT o.id FROM work_keys k JOIN work_keys j ON j.key=k.key AND j.work_id<>k.work_id JOIN works o ON o.id=j.work_id
             WHERE k.work_id=?1 AND o.kind<>?2 AND o.kind<>'illustration' AND o.doujin=0
               AND NOT EXISTS (SELECT 1 FROM relations r WHERE (r.from_work=?1 AND r.to_work=o.id) OR (r.from_work=o.id AND r.to_work=?1)) LIMIT 6",
            params![w.id, w.kind],
        )?;
        self.summaries(&ids)
    }

    pub(crate) fn ids<P: rusqlite::Params>(&self, sql: &str, p: P) -> Result<Vec<i64>> {
        let mut st = self.conn.prepare(sql)?;
        let rows = st.query_map(p, |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// First unfinished main episode after the last main one watched, with playable media.
    pub fn next_up(&self, work_id: i64) -> Result<Option<i64>> {
        let seasons = self.season_views(work_id)?;
        let mut last_watched: Option<(usize, usize)> = None;
        let mut last_touched: Option<(i64, (usize, usize))> = None;
        for (si, s) in seasons.iter().enumerate() {
            for (ei, e) in s.episodes.iter().enumerate() {
                if let Some(p) = &e.progress {
                    // Specials come after all seasons, so a finished one says nothing about where you are.
                    if p.finished && is_main(&e.episode) {
                        last_watched = Some((si, ei));
                    }
                    if last_touched.map(|(t, _)| p.updated_at > t).unwrap_or(true) {
                        last_touched = Some((p.updated_at, (si, ei)));
                    }
                }
            }
        }
        // Resume an unfinished most-recent episode first.
        if let Some((_, (si, ei))) = last_touched {
            let e = &seasons[si].episodes[ei];
            if let (Some(p), Some(m)) = (&e.progress, playable(e)) {
                if !p.finished && has_begun(m, p.position) {
                    return Ok(Some(m.id));
                }
            }
        }
        let flat: Vec<&EpisodeView> = seasons.iter().flat_map(|s| s.episodes.iter()).collect();
        let start = match last_watched {
            Some((si, ei)) => seasons[..si].iter().map(|s| s.episodes.len()).sum::<usize>() + ei + 1,
            None => 0,
        };
        Ok(flat
            .iter()
            .skip(start)
            .filter(|e| is_main(&e.episode) && !e.progress.as_ref().map(|p| p.finished).unwrap_or(false))
            .find_map(|e| playable(e).map(|m| m.id)))
    }

    // ───────────────────────── seasons & episodes ─────────────────────────

    pub fn seasons(&self, work_id: i64) -> Result<Vec<Season>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {SEASON_COLS} FROM seasons WHERE work_id=?1 ORDER BY sort_order, CASE WHEN number=0 THEN 1 ELSE 0 END, number, id"
        ))?;
        let rows = st.query_map([work_id], row_season)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_season(&self, id: i64) -> Result<Season> {
        self.conn
            .query_row(&format!("SELECT {SEASON_COLS} FROM seasons WHERE id=?1"), [id], row_season)
            .optional()?
            .ok_or_else(|| anyhow!("找不到季 #{id}"))
    }

    pub fn season_views(&self, work_id: i64) -> Result<Vec<SeasonView>> {
        let seasons = self.seasons(work_id)?;
        let mut out = Vec::with_capacity(seasons.len());
        for s in seasons {
            let eps = self.episode_views(s.id)?;
            let score = self.get_rating("season", s.id)?;
            let comment_count = self.comment_count("season", s.id)?;
            out.push(SeasonView { season: s, episodes: eps, score, comment_count });
        }
        Ok(out)
    }

    pub fn add_season(&self, work_id: i64, number: Option<i64>, title: &str, kind: &str) -> Result<Season> {
        let n = match number {
            Some(n) => n,
            None => self.conn.query_row("SELECT COALESCE(MAX(number),0)+1 FROM seasons WHERE work_id=?1 AND number>0", [work_id], |r| r.get(0))?,
        };
        self.conn.execute(
            "INSERT INTO seasons (work_id, number, title, kind) VALUES (?1, ?2, ?3, ?4)",
            params![work_id, n, title, if kind.is_empty() { "tv" } else { kind }],
        )?;
        self.touch_work(work_id)?;
        self.get_season(self.conn.last_insert_rowid())
    }

    pub fn update_season(&self, id: i64, p: &SeasonPatch) -> Result<Season> {
        let mut s = self.get_season(id)?;
        if let Some(v) = p.number { s.number = v; }
        if let Some(v) = &p.title { s.title = v.clone(); }
        if let Some(v) = &p.kind { s.kind = v.clone(); }
        if let Some(v) = p.year { s.year = v; }
        if let Some(v) = p.sort_order { s.sort_order = v; }
        if let Some(v) = p.skip_intro_start { s.skip_intro_start = v; }
        if let Some(v) = p.skip_intro_end { s.skip_intro_end = v; }
        if let Some(v) = p.skip_outro_start { s.skip_outro_start = v; }
        self.conn.execute(
            "UPDATE seasons SET number=?2, title=?3, kind=?4, year=?5, sort_order=?6, skip_intro_start=?7, skip_intro_end=?8, skip_outro_start=?9 WHERE id=?1",
            params![id, s.number, s.title, s.kind, s.year, s.sort_order, s.skip_intro_start, s.skip_intro_end, s.skip_outro_start],
        )?;
        Ok(s)
    }

    pub fn delete_season(&self, id: i64) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        self.remove("season", id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn find_or_create_season(&self, work_id: i64, number: i64, kind: &str) -> Result<Season> {
        if let Some(id) = self
            .conn
            .query_row("SELECT id FROM seasons WHERE work_id=?1 AND number=?2 ORDER BY id LIMIT 1", params![work_id, number], |r| r.get::<_, i64>(0))
            .optional()?
        {
            return self.get_season(id);
        }
        let title = if number == 0 { "特別篇" } else { "" };
        self.add_season(work_id, Some(number), title, kind)
    }

    pub fn episode_views(&self, season_id: i64) -> Result<Vec<EpisodeView>> {
        let eps: Vec<Episode> = {
            let mut st = self.conn.prepare(&format!(
                "SELECT {EP_COLS} FROM episodes WHERE season_id=?1
                 ORDER BY CASE kind WHEN 'main' THEN 0 WHEN 'movie' THEN 0 WHEN 'sp' THEN 1 WHEN 'ova' THEN 2 WHEN 'op' THEN 3 WHEN 'ed' THEN 4 ELSE 5 END, number IS NULL, number, id"
            ))?;
            let rows = st.query_map([season_id], row_episode)?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::with_capacity(eps.len());
        for e in eps {
            let media = self.episode_media(e.id)?;
            let mut progress = self.best_progress(&media)?;
            if e.watched {
                progress.get_or_insert_with(Default::default).finished = true;
            }
            let score = self.get_rating("episode", e.id)?;
            let comment_count = self.comment_count("episode", e.id)?;
            out.push(EpisodeView { episode: e, media, progress, score, comment_count });
        }
        Ok(out)
    }

    fn best_progress(&self, media: &[Media]) -> Result<Option<Progress>> {
        let mut best: Option<Progress> = None;
        for m in media {
            if let Some(p) = self.get_progress(m.id)? {
                let better = match &best {
                    None => true,
                    Some(b) => (p.finished && !b.finished) || (p.finished == b.finished && p.updated_at > b.updated_at),
                };
                if better {
                    best = Some(p);
                }
            }
        }
        Ok(best)
    }

    pub fn get_episode(&self, id: i64) -> Result<Episode> {
        self.conn
            .query_row(&format!("SELECT {EP_COLS} FROM episodes WHERE id=?1"), [id], row_episode)
            .optional()?
            .ok_or_else(|| anyhow!("找不到集數 #{id}"))
    }

    pub fn add_episode(&self, season_id: i64, number: Option<f64>, title: &str, kind: &str) -> Result<Episode> {
        self.conn.execute(
            "INSERT INTO episodes (season_id, number, title, kind, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![season_id, number, title, if kind.is_empty() { "main" } else { kind }, now()],
        )?;
        let id = self.conn.last_insert_rowid();
        let wid: i64 = self.conn.query_row("SELECT work_id FROM seasons WHERE id=?1", [season_id], |r| r.get(0))?;
        self.touch_work(wid)?;
        self.get_episode(id)
    }

    pub fn update_episode(&self, id: i64, number: Option<Option<f64>>, title: Option<String>, kind: Option<String>, season_id: Option<i64>) -> Result<Episode> {
        let mut e = self.get_episode(id)?;
        if let Some(n) = number { e.number = n; }
        if let Some(t) = title { e.title = t; }
        if let Some(k) = kind { e.kind = k; }
        if let Some(s) = season_id { e.season_id = s; }
        self.conn.execute(
            "UPDATE episodes SET number=?2, title=?3, kind=?4, season_id=?5 WHERE id=?1",
            params![id, e.number, e.title, e.kind, e.season_id],
        )?;
        Ok(e)
    }

    pub fn delete_episode(&self, id: i64) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        self.remove("episode", id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn find_episode(&self, season_id: i64, number: Option<f64>, kind: &str) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM episodes WHERE season_id=?1 AND kind=?2 AND ((number IS NULL AND ?3 IS NULL) OR number=?3) LIMIT 1",
                params![season_id, kind, number],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn clear_new(&self, work_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE episodes SET is_new=0 WHERE season_id IN (SELECT id FROM seasons WHERE work_id=?1)",
            [work_id],
        )?;
        Ok(())
    }

    fn touch_work(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE works SET updated_at=?2 WHERE id=?1", params![id, now()])?;
        Ok(())
    }

    // ───────────────────────── media & progress ─────────────────────────

    pub fn episode_media(&self, episode_id: i64) -> Result<Vec<Media>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {MEDIA_COLS} FROM media WHERE episode_id=?1 ORDER BY missing, CASE source WHEN 'local' THEN 0 WHEN 'peer' THEN 2 ELSE 1 END, lang<>'ja', added_at DESC"
        ))?;
        let rows = st.query_map([episode_id], row_media)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_media(&self, id: i64) -> Result<Media> {
        self.conn
            .query_row(&format!("SELECT {MEDIA_COLS} FROM media WHERE id=?1"), [id], row_media)
            .optional()?
            .ok_or_else(|| anyhow!("找不到檔案 #{id}"))
    }

    pub fn media_by_uri(&self, uri: &str) -> Result<Option<Media>> {
        Ok(self.conn.query_row(&format!("SELECT {MEDIA_COLS} FROM media WHERE uri=?1"), [uri], row_media).optional()?)
    }

    /// The address to use for what was typed or picked: `uri` (see `provider::normalize_input`), unless the
    /// library already knows the file by the path as `given`. Scans keep the path through a junction or
    /// symlink, which `uri` resolves, and the file would get a second record.
    pub fn known_uri(&self, given: &str, uri: String) -> Result<String> {
        let typed = std::path::absolute(crate::provider::typed_path(given)).map(|p| p.to_string_lossy().into_owned());
        match typed {
            Ok(p) if p != uri && self.media_by_uri(&p)?.is_some() => Ok(p),
            _ => Ok(uri),
        }
    }

    /// Used when something is opened or added by hand or by a tracker, so it also takes back a removed file:
    /// the next scan files it again.
    pub fn get_or_create_media(&self, source: &str, uri: &str, title: &str) -> Result<Media> {
        if let Some(m) = self.media_by_uri(uri)? {
            self.conn.execute("UPDATE media SET hidden=0 WHERE id=?1 AND hidden=1", [m.id])?;
            if m.missing && source == "local" {
                self.conn.execute("UPDATE media SET missing=0 WHERE id=?1", [m.id])?;
            }
            return self.get_media(m.id);
        }
        self.conn.execute(
            "INSERT INTO media (source, uri, title, added_at) VALUES (?1, ?2, ?3, ?4)",
            params![source, uri, title, now()],
        )?;
        self.get_media(self.conn.last_insert_rowid())
    }

    pub fn attach_media(&self, media_id: i64, episode_id: Option<i64>) -> Result<()> {
        self.conn.execute("UPDATE media SET episode_id=?2 WHERE id=?1", params![media_id, episode_id])?;
        if let Some(e) = episode_id {
            // Rated or commented on while it was a loose file: from now on that is about the episode.
            self.move_feedback("media", media_id, "episode", e)?;
        }
        Ok(())
    }

    /// Hand comments and the rating over to another target, which keeps its own rating if it has one.
    fn move_feedback(&self, from_type: &str, from: i64, to_type: &str, to: i64) -> Result<()> {
        self.conn.execute("UPDATE comments SET target_type=?3, target_id=?4 WHERE target_type=?1 AND target_id=?2", params![from_type, from, to_type, to])?;
        self.conn.execute(
            "INSERT OR IGNORE INTO ratings (target_type, target_id, score, updated_at) SELECT ?3, ?4, score, updated_at FROM ratings WHERE target_type=?1 AND target_id=?2",
            params![from_type, from, to_type, to],
        )?;
        self.conn.execute("DELETE FROM ratings WHERE target_type=?1 AND target_id=?2", params![from_type, from])?;
        Ok(())
    }

    pub fn update_media_meta(&self, media_id: i64, title: Option<&str>, duration: Option<f64>) -> Result<()> {
        if let Some(t) = title.filter(|t| !t.is_empty()) {
            self.conn.execute("UPDATE media SET title=?2 WHERE id=?1 AND (title='' OR source<>'local')", params![media_id, t])?;
        }
        if let Some(d) = duration.filter(|d| *d > 0.0) {
            self.conn.execute("UPDATE media SET duration=?2 WHERE id=?1", params![media_id, d])?;
        }
        Ok(())
    }

    pub fn delete_media(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM media WHERE id=?1", [id])?;
        Ok(())
    }

    /// Forget local files that are gone, for episodes you never touched: no watch progress, no rating,
    /// no comment. Those lose their missing file records (and the episode itself if no other source is left).
    /// Episodes you watched, rated or commented on are kept as "information only".
    /// Returns (file records removed, episodes removed).
    pub fn clean_missing(&self, work_id: Option<i64>) -> Result<(usize, usize)> {
        let ids: Vec<i64> = {
            let mut st = self.conn.prepare(
                "SELECT m.id FROM episodes e JOIN media m ON m.episode_id=e.id
                 WHERE m.missing=1 AND m.source='local' AND (?1 IS NULL OR e.season_id IN (SELECT id FROM seasons WHERE work_id=?1))",
            )?;
            let rows = st.query_map([work_id], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        self.clean_media(&ids)
    }

    /// The same for these file records only, all of them known to be gone.
    pub fn clean_media(&self, ids: &[i64]) -> Result<(usize, usize)> {
        let tx = self.conn.unchecked_transaction()?;
        let (mut media, mut removed) = (0, 0);
        for id in ids {
            let Some(e) = tx.query_row("SELECT episode_id FROM media WHERE id=?1", [id], |r| r.get::<_, Option<i64>>(0)).optional()?.flatten() else { continue };
            let touched: i64 = tx.query_row(
                "SELECT (SELECT watched FROM episodes WHERE id=?1)
                      + (SELECT COUNT(*) FROM progress p JOIN media m ON m.id=p.media_id WHERE m.episode_id=?1)
                      + (SELECT COUNT(*) FROM comments WHERE (target_type='episode' AND target_id=?1) OR (target_type='media' AND target_id IN (SELECT id FROM media WHERE episode_id=?1)))
                      + (SELECT COUNT(*) FROM ratings WHERE (target_type='episode' AND target_id=?1) OR (target_type='media' AND target_id IN (SELECT id FROM media WHERE episode_id=?1)))",
                [e],
                |r| r.get(0),
            )?;
            if touched > 0 {
                continue;
            }
            media += tx.execute("DELETE FROM media WHERE id=?1 AND missing=1 AND source='local'", [id])?;
            let left: i64 = tx.query_row("SELECT COUNT(*) FROM media WHERE episode_id=?1", [e], |r| r.get(0))?;
            if left == 0 {
                tx.execute("DELETE FROM episodes WHERE id=?1", [e])?;
                removed += 1;
            }
        }
        tx.commit()?;
        Ok((media, removed))
    }

    pub fn get_progress(&self, media_id: i64) -> Result<Option<Progress>> {
        Ok(self
            .conn
            .query_row(
                "SELECT media_id, position, duration, finished, play_count, updated_at FROM progress WHERE media_id=?1",
                [media_id],
                row_progress,
            )
            .optional()?)
    }

    /// Save playback position. Returns the stored progress.
    pub fn save_progress(&self, media_id: i64, position: f64, duration: Option<f64>) -> Result<Progress> {
        let position = position.max(0.0);
        let prev = self.get_progress(media_id)?;
        let finished_now = self.rules.is_finished(position, duration);
        let was_finished = prev.as_ref().map(|p| p.finished).unwrap_or(false);
        // Watched stays watched (a rewatch keeps its own resume position); unwatch via set_watched(false).
        let finished = finished_now || was_finished;
        let play_count_inc = if finished_now && !was_finished { 1 } else { 0 };
        self.conn.execute(
            "INSERT INTO progress (media_id, position, duration, finished, play_count, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(media_id) DO UPDATE SET position=?2, duration=COALESCE(?3, duration), finished=?4, play_count=play_count+?5, updated_at=?6",
            params![media_id, position, duration, finished, play_count_inc, now()],
        )?;
        if finished_now {
            self.conn.execute(
                "UPDATE episodes SET is_new=0 WHERE id=(SELECT episode_id FROM media WHERE id=?1)",
                [media_id],
            )?;
        }
        if let Some(d) = duration {
            self.conn.execute("UPDATE media SET duration=?2 WHERE id=?1", params![media_id, d])?;
        }
        if prev.is_none() || finished_now != was_finished {
            if let Some(w) = self.work_of_media(media_id)? {
                self.refresh_auto_status(w)?;
            }
        }
        Ok(self.get_progress(media_id)?.unwrap())
    }

    /// Save the place in a comic, novel or illustration. `position` counts pages or paragraphs from 0; the
    /// Reader decides what "finished" is (the last page was on screen), not a percentage.
    pub fn save_reading(&self, media_id: i64, position: f64, total: f64, finished: bool) -> Result<Progress> {
        let prev = self.get_progress(media_id)?;
        let was = prev.as_ref().is_some_and(|p| p.finished);
        self.conn.execute(
            "INSERT INTO progress (media_id, position, duration, finished, play_count, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(media_id) DO UPDATE SET position=?2, duration=?3, finished=?4, play_count=play_count+?5, updated_at=?6",
            params![media_id, position.max(0.0), total, finished || was, (finished && !was) as i64, now()],
        )?;
        self.conn.execute("UPDATE media SET duration=?2 WHERE id=?1 AND duration IS NOT ?2", params![media_id, total])?;
        if prev.is_none() || (finished && !was) {
            self.conn.execute("UPDATE episodes SET is_new=0 WHERE id=(SELECT episode_id FROM media WHERE id=?1)", [media_id])?;
        }
        if prev.is_none() || (finished && !was) {
            if let Some(w) = self.work_of_media(media_id)? {
                self.refresh_auto_status(w)?;
            }
        }
        Ok(self.get_progress(media_id)?.unwrap_or_default())
    }

    fn work_of_media(&self, media_id: i64) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row(
                "SELECT s.work_id FROM media m JOIN episodes e ON e.id=m.episode_id JOIN seasons s ON s.id=e.season_id WHERE m.id=?1",
                [media_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Automatic watch status (when `rules.auto_status` is on). On hold and dropped are only ever set by
    /// the user and never changed here. Otherwise:
    /// - none / 待整理 / plan → watching once any episode (not OP/ED/PV) has been played;
    /// - → completed once every regular episode and movie in the library is watched (specials don't
    ///   count), unless the work still has an active "track new episodes" source;
    /// - completed → watching again when a new, unwatched regular episode arrives.
    /// Returns the new status when it changed.
    pub fn refresh_auto_status(&self, work_id: i64) -> Result<Option<String>> {
        if !self.rules.auto_status {
            return Ok(None);
        }
        // Looking at a picture says nothing about whether it has been sorted, so illustrations keep their status.
        let Some(status) = self.conn.query_row("SELECT watch_status FROM works WHERE id=?1 AND kind<>'illustration'", [work_id], |r| r.get::<_, String>(0)).optional()? else {
            return Ok(None);
        };
        if status == "on_hold" || status == "dropped" {
            return Ok(None);
        }
        let (total, done, new_unwatched): (i64, i64, i64) = self.conn.query_row(
            &format!(
                "SELECT COUNT(*), COALESCE(SUM({WATCHED}), 0), COALESCE(SUM(e.is_new=1 AND NOT {WATCHED}), 0)
                 FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=?1 AND e.kind IN {COUNTED_KINDS}"
            ),
            [work_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let started: bool = self.conn.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=?1 AND e.kind NOT IN {IGNORED_KINDS}
                   AND (e.watched=1 OR EXISTS (SELECT 1 FROM media m JOIN progress p ON p.media_id=m.id WHERE m.episode_id=e.id)))"
            ),
            [work_id],
            |r| r.get(0),
        )?;
        let tracked: bool = self.conn.query_row("SELECT EXISTS (SELECT 1 FROM subscriptions WHERE work_id=?1 AND enabled=1)", [work_id], |r| r.get(0))?;
        let all_done = total > 0 && done == total && !tracked;
        let next = match status.as_str() {
            "none" | "inbox" | "plan" if all_done => "completed",
            "none" | "inbox" | "plan" if started => "watching",
            "watching" if all_done => "completed",
            "completed" if new_unwatched > 0 => "watching",
            _ => return Ok(None),
        };
        self.conn.execute("UPDATE works SET watch_status=?2 WHERE id=?1", params![work_id, next])?;
        Ok(Some(next.to_string()))
    }

    /// Mark an episode / season / work as watched or unwatched.
    pub fn set_watched(&self, target_type: &str, target_id: i64, watched: bool) -> Result<()> {
        let eps = episodes_of(target_type)?;
        let media_ids = match target_type {
            "media" => vec![target_id],
            _ => self.ids(&format!("SELECT m.id FROM media m JOIN episodes e ON e.id=m.episode_id WHERE {eps}"), [target_id])?,
        };
        let works = self.ids(&format!("SELECT DISTINCT s.work_id FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE {eps}"), [target_id])?;
        // Without a source there is no progress to keep it in, so the episode itself remembers.
        self.conn.execute(
            &format!("UPDATE episodes AS e SET watched=?2 WHERE {eps} AND watched<>?2 AND (?2=0 OR NOT EXISTS (SELECT 1 FROM media m WHERE m.episode_id=e.id))"),
            params![target_id, watched],
        )?;
        let t = now();
        for m in media_ids {
            if watched {
                self.conn.execute(
                    "INSERT INTO progress (media_id, position, finished, play_count, updated_at) VALUES (?1, 0, 1, 1, ?2)
                     ON CONFLICT(media_id) DO UPDATE SET finished=1, position=0, updated_at=?2",
                    params![m, t],
                )?;
            } else {
                self.conn.execute("DELETE FROM progress WHERE media_id=?1", [m])?;
            }
        }
        for w in works {
            self.refresh_auto_status(w)?;
        }
        Ok(())
    }

    pub fn continue_watching(&self, limit: i64) -> Result<Vec<ContinueItem>> {
        // Latest progress per work (or per loose media), unfinished first, then "next episode" for finished ones.
        let mut st = self.conn.prepare(
            "SELECT p.media_id, p.position, p.duration, p.finished, p.updated_at, s.work_id, m.missing
             FROM progress p JOIN media m ON m.id=p.media_id
             LEFT JOIN episodes e ON e.id=m.episode_id LEFT JOIN seasons s ON s.id=e.season_id
             WHERE m.format<>'image' AND (m.hidden=0 OR m.episode_id IS NOT NULL)
             ORDER BY p.updated_at DESC LIMIT 400",
        )?;
        let rows: Vec<(i64, f64, Option<f64>, bool, i64, Option<i64>, bool)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut seen_works = std::collections::HashSet::new();
        let mut out = vec![];
        for (media_id, position, duration, finished, updated_at, work_id, missing) in rows {
            if out.len() as i64 >= limit {
                break;
            }
            let target_media = match work_id {
                Some(w) => {
                    if !seen_works.insert(w) {
                        continue;
                    }
                    if finished || missing {
                        match self.next_up(w)? {
                            Some(n) => n,
                            None => continue,
                        }
                    } else {
                        media_id
                    }
                }
                None => {
                    if finished || missing {
                        continue;
                    }
                    media_id
                }
            };
            let ctx = self.play_context(target_media)?;
            let (pos, dur, fin) = if target_media == media_id {
                (position, duration, finished)
            } else {
                let p = ctx.progress.clone();
                (p.as_ref().map(|p| p.position).unwrap_or(0.0), ctx.media.duration, false)
            };
            out.push(ContinueItem {
                media_id: target_media,
                work_id,
                format: ctx.media.format.clone(),
                title: ctx.display_title.clone(),
                subtitle: ctx.display_subtitle.clone(),
                cover: ctx.work.as_ref().map(|w| w.cover.clone()).unwrap_or_default(),
                position: pos,
                duration: dur,
                finished: fin,
                updated_at,
            });
        }
        Ok(out)
    }

    pub fn play_context(&self, media_id: i64) -> Result<PlayContext> {
        let media = self.get_media(media_id)?;
        let progress = self.get_progress(media_id)?;
        let episode = media.episode_id.map(|e| self.get_episode(e)).transpose()?;
        let season = episode.as_ref().map(|e| self.get_season(e.season_id)).transpose()?;
        let work = match &season {
            Some(s) => self.summaries(&[s.work_id])?.pop(),
            None => None,
        };
        let (mut prev, mut next) = (None, None);
        if let (Some(ep), Some(s)) = (&episode, &season) {
            // Ordered list of playable episodes across the work's seasons (main/movie first per season order).
            let seasons = self.season_views(s.work_id)?;
            let flat: Vec<&EpisodeView> = seasons.iter().flat_map(|sv| sv.episodes.iter()).filter(|e| is_main(&e.episode) == is_main(ep)).collect();
            if let Some(i) = flat.iter().position(|e| e.episode.id == ep.id) {
                prev = flat[..i].iter().rev().find_map(|e| playable(e)).map(|m| m.id);
                next = flat[i + 1..].iter().find_map(|e| playable(e)).map(|m| m.id);
            }
        }
        let (display_title, display_subtitle) = match (&work, &episode) {
            (Some(w), Some(e)) => {
                let mut sub = episode_label(season.as_ref(), e);
                if !e.title.is_empty() {
                    sub = if sub.is_empty() { e.title.clone() } else { format!("{sub} · {}", e.title) };
                }
                (w.title.clone(), sub)
            }
            _ => (if media.title.is_empty() { file_name(&media.uri) } else { media.title.clone() }, String::new()),
        };
        let (target_type, target_id) = match &episode {
            Some(e) => ("episode".to_string(), e.id),
            None => ("media".to_string(), media.id),
        };
        let marks = self.timeline_marks(media_id)?;
        let score = self.get_rating(&target_type, target_id)?;
        let resume_at = if media.is_reading() { resume_reading(progress.as_ref()) } else { self.rules.resume_position(progress.as_ref(), media.duration) };
        Ok(PlayContext { media, progress, resume_at, episode, season, work, prev_media_id: prev, next_media_id: next, display_title, display_subtitle, marks, score, target_type, target_id })
    }

    // ───────────────────────── tags ─────────────────────────

    pub fn list_tags(&self) -> Result<Vec<Tag>> {
        let mut st = self.conn.prepare(
            "SELECT t.id, t.name, t.color, t.grp, (SELECT COUNT(*) FROM work_tags wt WHERE wt.tag_id=t.id) FROM tags t ORDER BY t.grp, t.name COLLATE NOCASE",
        )?;
        let rows = st.query_map([], |r| Ok(Tag { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, group: r.get(3)?, count: r.get(4)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_tag(&self, name: &str, color: &str, group: &str) -> Result<Tag> {
        let name = name.trim().trim_start_matches('#').trim();
        if name.is_empty() {
            bail!("tag 名稱不可空白");
        }
        self.conn.execute("INSERT OR IGNORE INTO tags (name, color, grp) VALUES (?1, ?2, ?3)", params![name, color, group])?;
        let id: i64 = self.conn.query_row("SELECT id FROM tags WHERE name=?1", [name], |r| r.get(0))?;
        self.get_tag(id)
    }

    pub fn get_tag(&self, id: i64) -> Result<Tag> {
        self.list_tags()?.into_iter().find(|t| t.id == id).ok_or_else(|| anyhow!("找不到 tag #{id}"))
    }

    pub fn update_tag(&self, id: i64, name: Option<&str>, color: Option<&str>, group: Option<&str>) -> Result<Tag> {
        if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
            if let Some(other) = self.conn.query_row("SELECT id FROM tags WHERE name=?1 AND id<>?2", params![n, id], |r| r.get::<_, i64>(0)).optional()? {
                // Renaming onto an existing tag merges them.
                self.merge_tags(other, id)?;
                return self.get_tag(other);
            }
            self.conn.execute("UPDATE tags SET name=?2 WHERE id=?1", params![id, n])?;
        }
        if let Some(c) = color {
            self.conn.execute("UPDATE tags SET color=?2 WHERE id=?1", params![id, c])?;
        }
        if let Some(g) = group {
            self.conn.execute("UPDATE tags SET grp=?2 WHERE id=?1", params![id, g])?;
        }
        self.get_tag(id)
    }

    pub fn delete_tag(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM tags WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn merge_tags(&self, into: i64, from: i64) -> Result<()> {
        if into == from {
            return Ok(());
        }
        self.conn.execute("INSERT OR IGNORE INTO work_tags (work_id, tag_id) SELECT work_id, ?1 FROM work_tags WHERE tag_id=?2", params![into, from])?;
        self.conn.execute("DELETE FROM tags WHERE id=?1", [from])?;
        Ok(())
    }

    pub fn work_tags(&self, work_id: i64) -> Result<Vec<TagRef>> {
        let mut st = self.conn.prepare(
            "SELECT t.id, t.name, t.color FROM work_tags wt JOIN tags t ON t.id=wt.tag_id WHERE wt.work_id=?1 ORDER BY t.name COLLATE NOCASE",
        )?;
        let rows = st.query_map([work_id], |r| Ok(TagRef { id: r.get(0)?, name: r.get(1)?, color: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_work_tag(&self, work_id: i64, name: &str) -> Result<Vec<TagRef>> {
        let tag = self.create_tag(name, "", "")?;
        self.conn.execute("INSERT OR IGNORE INTO work_tags (work_id, tag_id) VALUES (?1, ?2)", params![work_id, tag.id])?;
        self.work_tags(work_id)
    }

    pub fn remove_work_tag(&self, work_id: i64, tag_id: i64) -> Result<Vec<TagRef>> {
        self.conn.execute("DELETE FROM work_tags WHERE work_id=?1 AND tag_id=?2", params![work_id, tag_id])?;
        self.work_tags(work_id)
    }

    // ───────────────────────── ratings ─────────────────────────

    pub fn set_rating(&self, target_type: &str, target_id: i64, score: Option<f64>) -> Result<Option<f64>> {
        check_target(target_type)?;
        match score {
            Some(s) => {
                let v = score_to_db(s)?;
                self.conn.execute(
                    "INSERT INTO ratings (target_type, target_id, score, updated_at) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(target_type, target_id) DO UPDATE SET score=?3, updated_at=?4",
                    params![target_type, target_id, v, now()],
                )?;
            }
            None => {
                self.conn.execute("DELETE FROM ratings WHERE target_type=?1 AND target_id=?2", params![target_type, target_id])?;
            }
        }
        self.get_rating(target_type, target_id)
    }

    pub fn get_rating(&self, target_type: &str, target_id: i64) -> Result<Option<f64>> {
        Ok(score_from_db(
            self.conn
                .query_row("SELECT score FROM ratings WHERE target_type=?1 AND target_id=?2", params![target_type, target_id], |r| r.get(0))
                .optional()?,
        ))
    }

    // ───────────────────────── comments ─────────────────────────

    pub fn add_comment(&self, target_type: &str, target_id: i64, body: &str, parent_id: Option<i64>) -> Result<Comment> {
        check_target(target_type)?;
        let body = body.trim();
        if body.is_empty() {
            bail!("留言不可空白");
        }
        let t = now();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO comments (target_type, target_id, parent_id, body, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![target_type, target_id, parent_id, body, t],
        )?;
        let id = tx.last_insert_rowid();
        for a in anchors::extract(body) {
            tx.execute("INSERT INTO comment_anchors (comment_id, start_ms, end_ms, unit) VALUES (?1, ?2, ?3, ?4)", params![id, a.start_ms, a.end_ms, a.unit])?;
        }
        tx.commit()?;
        self.get_comment(id)
    }

    pub fn update_comment(&self, id: i64, body: &str) -> Result<Comment> {
        let body = body.trim();
        if body.is_empty() {
            bail!("留言不可空白");
        }
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("UPDATE comments SET body=?2, updated_at=?3 WHERE id=?1", params![id, body, now()])?;
        self.refresh_anchors(id)?;
        tx.commit()?;
        self.get_comment(id)
    }

    pub(crate) fn refresh_anchors(&self, id: i64) -> Result<()> {
        let body: String = self.conn.query_row("SELECT body FROM comments WHERE id=?1", [id], |r| r.get(0))?;
        self.conn.execute("DELETE FROM comment_anchors WHERE comment_id=?1", [id])?;
        for a in anchors::extract(&body) {
            self.conn.execute("INSERT INTO comment_anchors (comment_id, start_ms, end_ms, unit) VALUES (?1, ?2, ?3, ?4)", params![id, a.start_ms, a.end_ms, a.unit])?;
        }
        Ok(())
    }

    pub fn delete_comment(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM comments WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn get_comment(&self, id: i64) -> Result<Comment> {
        let mut c = self
            .conn
            .query_row(
                "SELECT id, target_type, target_id, parent_id, body, created_at, updated_at FROM comments WHERE id=?1",
                [id],
                |r| {
                    Ok(Comment {
                        id: r.get(0)?,
                        target_type: r.get(1)?,
                        target_id: r.get(2)?,
                        parent_id: r.get(3)?,
                        body: r.get(4)?,
                        created_at: r.get(5)?,
                        updated_at: r.get(6)?,
                        anchors: vec![],
                        target_label: String::new(),
                    })
                },
            )
            .optional()?
            .ok_or_else(|| anyhow!("找不到留言 #{id}"))?;
        c.anchors = anchors::extract(&c.body);
        c.target_label = self.target_label(&c.target_type, c.target_id).unwrap_or_default();
        Ok(c)
    }

    /// Comments on a target. With `include_children`, a work also returns its seasons' and episodes' comments
    /// (and a season its episodes'), each labelled.
    pub fn list_comments(&self, target_type: &str, target_id: i64, include_children: bool) -> Result<Vec<Comment>> {
        let mut targets: Vec<(String, i64)> = vec![(target_type.to_string(), target_id)];
        if include_children {
            match target_type {
                "work" => {
                    for s in self.ids("SELECT id FROM seasons WHERE work_id=?1", [target_id])? {
                        targets.push(("season".into(), s));
                    }
                    for e in self.ids("SELECT e.id FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=?1", [target_id])? {
                        targets.push(("episode".into(), e));
                    }
                }
                "season" => {
                    for e in self.ids("SELECT id FROM episodes WHERE season_id=?1", [target_id])? {
                        targets.push(("episode".into(), e));
                    }
                }
                "episode" => {
                    for m in self.ids("SELECT id FROM media WHERE episode_id=?1", [target_id])? {
                        targets.push(("media".into(), m));
                    }
                }
                _ => {}
            }
        }
        let mut ids = vec![];
        for (tt, tid) in &targets {
            ids.extend(self.ids("SELECT id FROM comments WHERE target_type=?1 AND target_id=?2", params![tt, tid])?);
        }
        let mut out: Vec<Comment> = ids.into_iter().map(|i| self.get_comment(i)).collect::<Result<_>>()?;
        out.sort_by_key(|c| std::cmp::Reverse(c.created_at));
        Ok(out)
    }

    pub fn comment_count(&self, target_type: &str, target_id: i64) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM comments WHERE target_type=?1 AND target_id=?2",
            params![target_type, target_id],
            |r| r.get(0),
        )?)
    }

    fn comment_count_tree(&self, target_type: &str, target_id: i64) -> Result<i64> {
        Ok(self.list_comments(target_type, target_id, true)?.len() as i64)
    }

    /// Timestamp marks to show on the seek bar for a media: anchors in comments on the media or its episode.
    pub fn timeline_marks(&self, media_id: i64) -> Result<Vec<TimelineMark>> {
        let media = self.get_media(media_id)?;
        let mut st = self.conn.prepare(
            "SELECT c.id, a.start_ms, a.end_ms, c.body FROM comment_anchors a JOIN comments c ON c.id=a.comment_id
             WHERE a.unit=?3 AND ((c.target_type='media' AND c.target_id=?1) OR (c.target_type='episode' AND c.target_id=?2))
             ORDER BY a.start_ms",
        )?;
        let unit = match media.format.as_str() {
            "" => "ms",
            "text" => "s",
            _ => "p",
        };
        let rows = st.query_map(params![media_id, media.episode_id.unwrap_or(-1), unit], |r| {
            let body: String = r.get(3)?;
            Ok(TimelineMark { comment_id: r.get(0)?, start_ms: r.get(1)?, end_ms: r.get(2)?, text: body.chars().take(140).collect() })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn target_label(&self, target_type: &str, target_id: i64) -> Result<String> {
        Ok(match target_type {
            "work" => self.get_work(target_id)?.title,
            "season" => {
                let s = self.get_season(target_id)?;
                match s.kind.as_str() {
                    _ if !s.title.is_empty() => s.title,
                    "volume" => "單行本".into(),
                    "chapter" => "單話".into(),
                    _ => format!("第 {} 季", s.number),
                }
            }
            "episode" => {
                let e = self.get_episode(target_id)?;
                let s = self.get_season(e.season_id).ok();
                let l = episode_label(s.as_ref(), &e);
                if l.is_empty() { e.title } else { l }
            }
            "media" => {
                let m = self.get_media(target_id)?;
                if m.title.is_empty() { file_name(&m.uri) } else { m.title }
            }
            "creator" => self.get_creator(target_id)?.name,
            "universe" => self.conn.query_row("SELECT name FROM universes WHERE id=?1", [target_id], |r| r.get(0))?,
            "tag" => self.get_tag(target_id)?.name,
            _ => String::new(),
        })
    }

    // ───────────────────────── creators ─────────────────────────

    pub fn list_creators(&self, query: Option<&str>) -> Result<Vec<Creator>> {
        let q = like(query.unwrap_or("").trim());
        let mut st = self.conn.prepare(
            "SELECT id, name, name_native, kind, note FROM creators WHERE name LIKE ?1 ESCAPE '\\' OR name_native LIKE ?1 ESCAPE '\\' ORDER BY name COLLATE NOCASE LIMIT 500",
        )?;
        let rows = st.query_map([q], row_creator)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_creator(&self, id: i64) -> Result<Creator> {
        self.conn
            .query_row("SELECT id, name, name_native, kind, note FROM creators WHERE id=?1", [id], row_creator)
            .optional()?
            .ok_or_else(|| anyhow!("找不到創作者 #{id}"))
    }

    pub fn find_or_create_creator(&self, name: &str, kind: &str) -> Result<Creator> {
        let name = name.trim();
        if name.is_empty() {
            bail!("名稱不可空白");
        }
        if let Some(id) = self
            .conn
            .query_row("SELECT id FROM creators WHERE name=?1 COLLATE NOCASE OR (name_native<>'' AND name_native=?1)", [name], |r| r.get::<_, i64>(0))
            .optional()?
        {
            return self.get_creator(id);
        }
        self.conn.execute("INSERT INTO creators (name, kind) VALUES (?1, ?2)", params![name, if kind.is_empty() { "person" } else { kind }])?;
        self.get_creator(self.conn.last_insert_rowid())
    }

    pub fn update_creator(&self, id: i64, name: Option<&str>, name_native: Option<&str>, kind: Option<&str>, note: Option<&str>) -> Result<Creator> {
        let mut c = self.get_creator(id)?;
        if let Some(v) = name.map(str::trim).filter(|v| !v.is_empty()) { c.name = v.into(); }
        if let Some(v) = name_native { c.name_native = v.trim().into(); }
        if let Some(v) = kind { c.kind = v.into(); }
        if let Some(v) = note { c.note = v.into(); }
        self.conn.execute(
            "UPDATE creators SET name=?2, name_native=?3, kind=?4, note=?5 WHERE id=?1",
            params![id, c.name, c.name_native, c.kind, c.note],
        )?;
        Ok(c)
    }

    pub fn delete_creator(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM creators WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn add_work_creator(&self, work_id: i64, name: &str, role: &str) -> Result<Vec<CreatorRole>> {
        let kind = if role == "studio" { "studio" } else { "person" };
        let c = self.find_or_create_creator(name, kind)?;
        self.conn.execute(
            "INSERT OR IGNORE INTO work_creators (work_id, creator_id, role) VALUES (?1, ?2, ?3)",
            params![work_id, c.id, if role.is_empty() { "original" } else { role }],
        )?;
        self.work_creators(work_id)
    }

    pub fn remove_work_creator(&self, work_id: i64, creator_id: i64, role: &str) -> Result<Vec<CreatorRole>> {
        self.conn.execute(
            "DELETE FROM work_creators WHERE work_id=?1 AND creator_id=?2 AND role=?3",
            params![work_id, creator_id, role],
        )?;
        self.work_creators(work_id)
    }

    pub fn work_creators(&self, work_id: i64) -> Result<Vec<CreatorRole>> {
        let mut st = self.conn.prepare(
            "SELECT c.id, c.name, c.name_native, c.kind, c.note, wc.role FROM work_creators wc JOIN creators c ON c.id=wc.creator_id
             WHERE wc.work_id=?1 ORDER BY CASE wc.role WHEN 'original' THEN 0 WHEN 'director' THEN 1 WHEN 'studio' THEN 2 ELSE 3 END, c.name",
        )?;
        let rows = st.query_map([work_id], |r| Ok(CreatorRole { creator: row_creator(r)?, role: r.get(5)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn creator_works(&self, creator_id: i64) -> Result<Vec<(String, WorkSummary)>> {
        let mut st = self.conn.prepare(
            "SELECT wc.role, wc.work_id FROM work_creators wc JOIN works w ON w.id=wc.work_id WHERE wc.creator_id=?1 ORDER BY w.year, w.title",
        )?;
        let rows: Vec<(String, i64)> = st.query_map([creator_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut out = vec![];
        for (role, wid) in rows {
            if let Some(s) = self.summaries(&[wid])?.pop() {
                out.push((role, s));
            }
        }
        Ok(out)
    }

    // ───────────────────────── relations & universes ─────────────────────────

    pub fn set_relation(&self, from: i64, to: i64, kind: &str) -> Result<()> {
        if from == to {
            bail!("作品不能關聯到自己");
        }
        if !RELATION_KINDS.iter().any(|(k, _)| *k == kind) {
            bail!("未知的關聯類型 {kind}");
        }
        let tx = self.conn.unchecked_transaction()?;
        // One relation per pair regardless of direction.
        tx.execute("DELETE FROM relations WHERE (from_work=?1 AND to_work=?2) OR (from_work=?2 AND to_work=?1)", params![from, to])?;
        tx.execute("INSERT INTO relations (from_work, to_work, kind) VALUES (?1, ?2, ?3)", params![from, to, kind])?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_relation(&self, a: i64, b: i64) -> Result<()> {
        self.conn.execute("DELETE FROM relations WHERE (from_work=?1 AND to_work=?2) OR (from_work=?2 AND to_work=?1)", params![a, b])?;
        Ok(())
    }

    pub fn related_works(&self, id: i64) -> Result<Vec<RelatedWork>> {
        let mut st = self.conn.prepare(
            "SELECT to_work, kind, 1 FROM relations WHERE from_work=?1 UNION ALL SELECT from_work, kind, 0 FROM relations WHERE to_work=?1",
        )?;
        let rows: Vec<(i64, String, bool)> = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut out = vec![];
        for (wid, kind, direct) in rows {
            if let Some(w) = self.summaries(&[wid])?.pop() {
                let relation = if direct { kind } else { inverse_relation(&kind).to_string() };
                out.push(RelatedWork { relation, direct, work: w });
            }
        }
        let order = |k: &str| RELATION_KINDS.iter().position(|(x, _)| *x == k).unwrap_or(99);
        out.sort_by(|a, b| order(&a.relation).cmp(&order(&b.relation)).then(a.work.year.cmp(&b.work.year)));
        Ok(out)
    }

    // ───────────────────────── 同人 (fan works) ─────────────────────────

    /// Mark a work as a fan work or not. Turning it off also drops its list of originals.
    pub fn set_doujin(&self, id: i64, on: bool) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("UPDATE works SET doujin=?2, updated_at=?3 WHERE id=?1", params![id, on, now()])?;
        if !on {
            tx.execute("DELETE FROM doujin_origins WHERE work_id=?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Add an original: a work, a universe, or just a name. Marks the work as a fan work.
    pub fn add_origin(&self, work_id: i64, origin: Option<i64>, universe: Option<i64>, name: &str) -> Result<Vec<DoujinOrigin>> {
        if origin == Some(work_id) {
            bail!("作品不能是自己的同人");
        }
        let name = match (origin, universe) {
            (Some(o), _) => self.get_work(o)?.title,
            (_, Some(u)) => self.conn.query_row("SELECT name FROM universes WHERE id=?1", [u], |r| r.get(0)).optional()?.ok_or_else(|| anyhow!("找不到世界觀 #{u}"))?,
            _ => name.trim().to_string(),
        };
        if name.is_empty() {
            bail!("原作名稱不可空白");
        }
        let tx = self.conn.unchecked_transaction()?;
        self.put_origin(work_id, origin, universe, &name)?;
        tx.commit()?;
        self.doujin_origins(work_id)
    }

    /// The writing part of `add_origin`, also used for many works in one transaction.
    pub(crate) fn put_origin(&self, work_id: i64, origin: Option<i64>, universe: Option<i64>, name: &str) -> Result<()> {
        let tx = &self.conn;
        if origin == Some(work_id) {
            return Ok(());
        }
        let name = match (origin, universe) {
            (Some(o), _) => self.get_work(o)?.title,
            _ => name.trim().to_string(),
        };
        let dup: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM doujin_origins WHERE work_id=?1 AND
               CASE WHEN ?2 IS NOT NULL THEN origin_work_id=?2 WHEN ?3 IS NOT NULL THEN universe_id=?3
                    ELSE origin_work_id IS NULL AND universe_id IS NULL AND name=?4 COLLATE NOCASE END)",
            params![work_id, origin, universe, name],
            |r| r.get(0),
        )?;
        if !dup {
            tx.execute(
                "INSERT INTO doujin_origins (work_id, origin_work_id, universe_id, name) VALUES (?1, ?2, ?3, ?4)",
                params![work_id, origin, if origin.is_some() { None } else { universe }, name],
            )?;
        }
        tx.execute("UPDATE works SET doujin=1, updated_at=?2 WHERE id=?1", params![work_id, now()])?;
        Ok(())
    }

    /// Point a stored original (usually only a name so far) at a work in the library.
    pub fn link_origin(&self, id: i64, origin: i64) -> Result<()> {
        let (work_id, name): (i64, String) = (
            self.conn.query_row("SELECT work_id FROM doujin_origins WHERE id=?1", [id], |r| r.get(0)).optional()?.ok_or_else(|| anyhow!("找不到這筆原作"))?,
            self.get_work(origin)?.title,
        );
        if work_id == origin {
            bail!("作品不能是自己的同人");
        }
        if self.conn.query_row("SELECT EXISTS (SELECT 1 FROM doujin_origins WHERE work_id=?1 AND origin_work_id=?2)", [work_id, origin], |r| r.get(0))? {
            return self.remove_origin(id); // already linked: the bare name is no longer needed
        }
        self.conn.execute("UPDATE doujin_origins SET origin_work_id=?2, universe_id=NULL, name=?3 WHERE id=?1", params![id, origin, name])?;
        Ok(())
    }

    pub fn remove_origin(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM doujin_origins WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn doujin_origins(&self, work_id: i64) -> Result<Vec<DoujinOrigin>> {
        let mut st = self.conn.prepare(
            "SELECT d.id, d.name, d.origin_work_id, u.id, u.name, u.note FROM doujin_origins d LEFT JOIN universes u ON u.id=d.universe_id WHERE d.work_id=?1 ORDER BY d.id",
        )?;
        let rows: Vec<(i64, String, Option<i64>, Option<Universe>)> = st
            .query_map([work_id], |r| {
                let u = match r.get::<_, Option<i64>>(3)? {
                    Some(id) => Some(Universe { id, name: r.get(4)?, note: r.get(5)? }),
                    None => None,
                };
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, u))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut out = vec![];
        for (id, name, origin, universe) in rows {
            let work = match origin {
                Some(o) => self.summaries(&[o])?.pop(),
                None => None,
            };
            let candidates = if work.is_none() && universe.is_none() {
                let ids = self.ids("SELECT DISTINCT work_id FROM work_keys WHERE key=?1 AND work_id<>?2 LIMIT 5", params![title_key(&name), work_id])?;
                self.summaries(&ids)?
            } else {
                vec![]
            };
            out.push(DoujinOrigin { id, name, work, universe, candidates });
        }
        Ok(out)
    }

    /// Fan works based on this work, or on the universe it belongs to.
    fn doujins_of(&self, work_id: i64, universe: Option<i64>) -> Result<Vec<WorkSummary>> {
        let ids = self.ids(
            "SELECT DISTINCT w.id FROM works w JOIN doujin_origins d ON d.work_id=w.id
             WHERE (d.origin_work_id=?1 OR d.universe_id=?2) AND w.id<>?1 ORDER BY w.year IS NULL, w.year, w.title",
            params![work_id, universe],
        )?;
        self.summaries(&ids)
    }

    pub fn list_universes(&self) -> Result<Vec<Universe>> {
        let mut st = self.conn.prepare("SELECT id, name, note FROM universes ORDER BY name")?;
        let rows = st.query_map([], |r| Ok(Universe { id: r.get(0)?, name: r.get(1)?, note: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_universe(&self, name: &str) -> Result<Universe> {
        let name = name.trim();
        if let Some(u) = self.list_universes()?.into_iter().find(|u| u.name.eq_ignore_ascii_case(name)) {
            return Ok(u);
        }
        self.conn.execute("INSERT INTO universes (name) VALUES (?1)", [name])?;
        Ok(Universe { id: self.conn.last_insert_rowid(), name: name.into(), note: String::new() })
    }

    pub fn rename_universe(&self, id: i64, name: &str) -> Result<()> {
        self.conn.execute("UPDATE universes SET name=?2 WHERE id=?1", params![id, name.trim()])?;
        Ok(())
    }

    pub fn delete_universe(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM universes WHERE id=?1", [id])?;
        Ok(())
    }

    // ───────────────────────── search & settings ─────────────────────────

    pub fn search(&self, q: &str) -> Result<SearchResults> {
        let works = self.list_works(&WorkFilter { query: Some(q.into()), limit: Some(20), sort: Some("title".into()), ..Default::default() })?;
        let creators = self.list_creators(Some(q))?.into_iter().take(10).collect();
        let ql = q.to_lowercase();
        let tags = self.list_tags()?.into_iter().filter(|t| t.name.to_lowercase().contains(&ql)).take(10).collect();
        Ok(SearchResults { works, creators, tags })
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<serde_json::Value>> {
        let v: Option<String> = self.conn.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional()?;
        Ok(v.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn set_setting(&self, key: &str, value: &serde_json::Value) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            params![key, value.to_string()],
        )?;
        Ok(())
    }

    pub fn all_settings(&self) -> Result<serde_json::Map<String, serde_json::Value>> {
        let mut st = self.conn.prepare("SELECT key, value FROM settings")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut m = serde_json::Map::new();
        for row in rows {
            let (k, v) = row?;
            m.insert(k, serde_json::from_str(&v).unwrap_or(serde_json::Value::Null));
        }
        Ok(m)
    }
}

fn check_target(t: &str) -> Result<()> {
    if TARGET_TYPES.contains(&t) { Ok(()) } else { Err(anyhow!("未知的對象類型 {t}")) }
}

/// LIKE pattern for "contains", to be used with ESCAPE '\'.
fn like(q: &str) -> String {
    format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

pub fn file_name(uri: &str) -> String {
    let s = uri.rsplit(['/', '\\']).next().unwrap_or(uri);
    match s.rfind('.') {
        Some(i) if i > 0 && s.len() - i <= 5 => s[..i].to_string(),
        _ => s.to_string(),
    }
}
