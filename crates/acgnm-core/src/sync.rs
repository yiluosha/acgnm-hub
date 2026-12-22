//! Multi-device sync: every change in the library is logged by SQLite triggers, so code that edits the
//! library needs no sync calls. `Store::sync_export` returns what changed since a cursor and
//! `Store::sync_apply` merges such a batch from another device.
//!
//! How it works
//! - Rows are identified across devices by a random `uid`, never by the local integer id. Link rows
//!   (tags on a work, ratings, progress…) are identified by the uids they connect.
//! - `sync_log` keeps one clock per row, plus one per field that changed after the row was created.
//!   The clock is "milliseconds since epoch, but never backwards", so later edits win even if two
//!   devices' clocks differ a little. Ties are broken by device id, so all devices agree.
//! - Conflicts are settled per field: changing the title on one device and the status on the other keeps
//!   both. The same field changed on both: the later change wins.
//! - Deleting leaves a tombstone. An edit made later than the deletion brings that row back.
//! - Paths of local files never leave the device. Another device sees `peer:<device>/<uid>` instead.
//!
//! One library file belongs to one device: don't copy `library.db` to a second one and sync the two.

use crate::db::now;
use crate::library::{file_name, Store};
use crate::model::{RELATION_KINDS, TARGET_TYPES, WATCH_STATUSES, WORK_KINDS};
use anyhow::{bail, Result};
use rusqlite::types::Value as Sql;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Bump when the trigger text below changes; triggers are recreated on the next start.
const TRIGGERS_VERSION: i64 = 3;
/// `sync_log.field` of a tombstone's mark that the user removed something with files, see `Store::mark_removed`.
const REMOVED: &str = "removed";
/// A device whose clock is further ahead than this is refused, or its edits would win for years.
const MAX_AHEAD_MS: i64 = 24 * 3600 * 1000;

// ───────────────────────── what is synced ─────────────────────────

/// `{r}` stands for the row (NEW, OLD or an alias) in the SQL snippets.
struct Table {
    name: &'static str,
    key: &'static str,
    /// False when the row disappears only because its parent did; the parent's tombstone covers it.
    own_delete: &'static str,
    /// Clock (ms) given to rows that existed before sync did.
    legacy_clock: &'static str,
    fields: &'static [Field],
}

struct Field {
    name: &'static str,
    /// Columns that belong together: they win or lose a conflict as one.
    cols: &'static [&'static str],
    get: &'static [&'static str],
    /// True while the field was never really set; an untouched default never beats a real value.
    is_default: Option<&'static str>,
}

const fn f(name: &'static str, cols: &'static [&'static str], get: &'static [&'static str]) -> Field {
    Field { name, cols, get, is_default: None }
}
const fn fd(name: &'static str, cols: &'static [&'static str], get: &'static [&'static str], is_default: &'static str) -> Field {
    Field { name, cols, get, is_default: Some(is_default) }
}

const TARGET_UID: &str = "(CASE {r}.target_type
    WHEN 'work' THEN (SELECT uid FROM works WHERE id={r}.target_id)
    WHEN 'season' THEN (SELECT uid FROM seasons WHERE id={r}.target_id)
    WHEN 'episode' THEN (SELECT uid FROM episodes WHERE id={r}.target_id)
    WHEN 'media' THEN (SELECT uid FROM media WHERE id={r}.target_id)
    WHEN 'creator' THEN (SELECT uid FROM creators WHERE id={r}.target_id)
    WHEN 'universe' THEN (SELECT uid FROM universes WHERE id={r}.target_id)
    WHEN 'tag' THEN (SELECT uid FROM tags WHERE id={r}.target_id) END)";

/// Parents before children: rows are merged in this order and deleted in reverse.
static TABLES: &[Table] = &[
    Table {
        name: "universes",
        key: "{r}.uid",
        own_delete: "1",
        legacy_clock: "1",
        fields: &[f("name", &["name"], &["{r}.name"]), fd("note", &["note"], &["{r}.note"], "{r}.note=''")],
    },
    Table {
        name: "creators",
        key: "{r}.uid",
        own_delete: "1",
        legacy_clock: "1",
        fields: &[
            f("name", &["name"], &["{r}.name"]),
            fd("name_native", &["name_native"], &["{r}.name_native"], "{r}.name_native=''"),
            fd("kind", &["kind"], &["{r}.kind"], "{r}.kind='person'"),
            fd("note", &["note"], &["{r}.note"], "{r}.note=''"),
        ],
    },
    Table {
        name: "tags",
        key: "{r}.uid",
        own_delete: "1",
        legacy_clock: "1",
        fields: &[
            f("name", &["name"], &["{r}.name"]),
            fd("color", &["color"], &["{r}.color"], "{r}.color=''"),
            fd("grp", &["grp"], &["{r}.grp"], "{r}.grp=''"),
        ],
    },
    Table {
        name: "works",
        key: "{r}.uid",
        own_delete: "1",
        legacy_clock: "{r}.updated_at*1000",
        fields: &[
            f("kind", &["kind"], &["{r}.kind"]),
            f("title", &["title"], &["{r}.title"]),
            f("title_native", &["title_native"], &["{r}.title_native"]),
            f("title_alt", &["title_alt"], &["{r}.title_alt"]),
            f("year", &["year"], &["{r}.year"]),
            f("synopsis", &["synopsis"], &["{r}.synopsis"]),
            f("cover", &["cover"], &["{r}.cover"]),
            f("watch_status", &["watch_status"], &["{r}.watch_status"]),
            f("favorite", &["favorite"], &["{r}.favorite"]),
            f("universe", &["universe_id"], &["(SELECT uid FROM universes WHERE id={r}.universe_id)"]),
            fd("doujin", &["doujin"], &["{r}.doujin"], "{r}.doujin=0"),
            fd("reader", &["reader"], &["{r}.reader"], "{r}.reader=''"),
            f("external_ids", &["external_ids"], &["{r}.external_ids"]),
            f("created_at", &["created_at"], &["{r}.created_at"]),
            f("updated_at", &["updated_at"], &["{r}.updated_at"]),
        ],
    },
    Table {
        name: "seasons",
        key: "{r}.uid",
        own_delete: "EXISTS (SELECT 1 FROM works WHERE id={r}.work_id)",
        legacy_clock: "1",
        fields: &[
            f("work", &["work_id"], &["(SELECT uid FROM works WHERE id={r}.work_id)"]),
            f("number", &["number"], &["{r}.number"]),
            f("title", &["title"], &["{r}.title"]),
            f("kind", &["kind"], &["{r}.kind"]),
            f("year", &["year"], &["{r}.year"]),
            f("sort_order", &["sort_order"], &["{r}.sort_order"]),
            f(
                "skip",
                &["skip_intro_start", "skip_intro_end", "skip_outro_start"],
                &["{r}.skip_intro_start", "{r}.skip_intro_end", "{r}.skip_outro_start"],
            ),
        ],
    },
    Table {
        name: "episodes",
        key: "{r}.uid",
        own_delete: "EXISTS (SELECT 1 FROM seasons WHERE id={r}.season_id)",
        legacy_clock: "{r}.created_at*1000",
        fields: &[
            f("season", &["season_id"], &["(SELECT uid FROM seasons WHERE id={r}.season_id)"]),
            f("number", &["number"], &["{r}.number"]),
            f("title", &["title"], &["{r}.title"]),
            f("kind", &["kind"], &["{r}.kind"]),
            f("is_new", &["is_new"], &["{r}.is_new"]),
            fd("watched", &["watched"], &["{r}.watched"], "{r}.watched=0"),
            f("created_at", &["created_at"], &["{r}.created_at"]),
        ],
    },
    Table {
        name: "media",
        key: "{r}.uid",
        own_delete: "1",
        legacy_clock: "{r}.added_at*1000",
        fields: &[
            f("episode", &["episode_id"], &["(SELECT uid FROM episodes WHERE id={r}.episode_id)"]),
            f("place", &["source", "uri"], &["{r}.source", "{r}.uri"]),
            f("title", &["title"], &["{r}.title"]),
            f("duration", &["duration"], &["{r}.duration"]),
            f("missing", &["missing"], &["{r}.missing"]),
            f("added_at", &["added_at"], &["{r}.added_at"]),
            fd("format", &["format"], &["{r}.format"], "{r}.format=''"),
            fd("lang", &["lang"], &["{r}.lang"], "{r}.lang=''"),
            fd("align", &["align"], &["{r}.align"], "{r}.align=''"),
            fd("hidden", &["hidden"], &["{r}.hidden"], "{r}.hidden=0"),
        ],
    },
    Table {
        name: "progress",
        key: "(SELECT uid FROM media WHERE id={r}.media_id)",
        own_delete: "1",
        legacy_clock: "{r}.updated_at*1000",
        fields: &[
            f("pos", &["position", "duration", "updated_at"], &["{r}.position", "{r}.duration", "{r}.updated_at"]),
            // Watching a bit on the tablet must not undo "watched" on the laptop.
            fd("done", &["finished", "play_count"], &["{r}.finished", "{r}.play_count"], "{r}.finished=0 AND {r}.play_count=0"),
        ],
    },
    Table {
        name: "relations",
        key: "(SELECT min(a.uid, b.uid) || '|' || max(a.uid, b.uid) FROM works a, works b WHERE a.id={r}.from_work AND b.id={r}.to_work)",
        own_delete: "1",
        legacy_clock: "1",
        fields: &[f("rel", &["from_work", "to_work", "kind"], &["(SELECT uid FROM works WHERE id={r}.from_work)", "{r}.kind"])],
    },
    Table {
        name: "doujin_origins",
        key: "{r}.uid",
        own_delete: "EXISTS (SELECT 1 FROM works WHERE id={r}.work_id)",
        legacy_clock: "1",
        fields: &[
            f("work", &["work_id"], &["(SELECT uid FROM works WHERE id={r}.work_id)"]),
            f("origin", &["origin_work_id"], &["(SELECT uid FROM works WHERE id={r}.origin_work_id)"]),
            f("universe", &["universe_id"], &["(SELECT uid FROM universes WHERE id={r}.universe_id)"]),
            f("name", &["name"], &["{r}.name"]),
        ],
    },
    Table {
        name: "work_creators",
        key: "(SELECT w.uid || '|' || c.uid || '|' || {r}.role FROM works w, creators c WHERE w.id={r}.work_id AND c.id={r}.creator_id)",
        own_delete: "1",
        legacy_clock: "1",
        fields: &[],
    },
    Table {
        name: "work_tags",
        key: "(SELECT w.uid || '|' || t.uid FROM works w, tags t WHERE w.id={r}.work_id AND t.id={r}.tag_id)",
        own_delete: "1",
        legacy_clock: "1",
        fields: &[],
    },
    Table {
        name: "ratings",
        key: "({r}.target_type || '|' || {target})",
        own_delete: "1",
        legacy_clock: "{r}.updated_at*1000",
        fields: &[f("score", &["score", "updated_at"], &["{r}.score", "{r}.updated_at"])],
    },
    Table {
        name: "comments",
        key: "{r}.uid",
        own_delete: "{target} IS NOT NULL AND ({r}.parent_id IS NULL OR EXISTS (SELECT 1 FROM comments WHERE id={r}.parent_id))",
        legacy_clock: "{r}.updated_at*1000",
        fields: &[
            f("target", &["target_type", "target_id"], &["{r}.target_type", "{target}"]),
            f("parent", &["parent_id"], &["(SELECT uid FROM comments WHERE id={r}.parent_id)"]),
            f("body", &["body", "updated_at"], &["{r}.body", "{r}.updated_at"]),
            f("created_at", &["created_at"], &["{r}.created_at"]),
        ],
    },
    Table {
        name: "bookmarks",
        key: "{r}.uid",
        own_delete: "EXISTS (SELECT 1 FROM media WHERE id={r}.media_id)",
        legacy_clock: "{r}.created_at*1000",
        fields: &[
            f("media", &["media_id"], &["(SELECT uid FROM media WHERE id={r}.media_id)"]),
            f("position", &["position"], &["{r}.position"]),
            f("label", &["label"], &["{r}.label"]),
            f("created_at", &["created_at"], &["{r}.created_at"]),
        ],
    },
];

const UID_TABLES: &[&str] = &["universes", "creators", "tags", "works", "seasons", "episodes", "media", "comments", "doujin_origins", "bookmarks"];

fn table(name: &str) -> Option<&'static Table> {
    TABLES.iter().find(|t| t.name == name)
}
fn has_uid(t: &str) -> bool {
    UID_TABLES.contains(&t)
}
fn on(snippet: &str, row: &str) -> String {
    snippet.replace("{target}", TARGET_UID).replace("{r}", row)
}

// ───────────────────────── change log triggers ─────────────────────────

/// Called on every open: on the first one after the upgrade it logs all existing rows, then (re)creates triggers.
pub(crate) fn prepare(conn: &Connection) -> Result<()> {
    let version: i64 = conn.query_row("SELECT triggers FROM sync_state", [], |r| r.get(0))?;
    if version == TRIGGERS_VERSION {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    if version == 0 {
        for t in TABLES {
            let key = on(t.key, "x");
            tx.execute_batch(&format!(
                "INSERT INTO sync_log (tbl, key, field, clock, device, seq)
                 SELECT '{0}', {key}, '', max(1, {1}), s.device, s.seq FROM {0} x, sync_state s WHERE {key} IS NOT NULL;",
                t.name,
                on(t.legacy_clock, "x"),
            ))?;
        }
        tx.execute_batch("UPDATE sync_state SET clock = (SELECT COALESCE(max(clock), 0) FROM sync_log)")?;
    }
    let old: Vec<String> = {
        let mut st = tx.prepare("SELECT name FROM sqlite_master WHERE type='trigger' AND name GLOB 'sync_*'")?;
        let rows = st.query_map([], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for n in old {
        tx.execute_batch(&format!("DROP TRIGGER {n};"))?;
    }
    tx.execute_batch(&trigger_sql())?;
    tx.execute("UPDATE sync_state SET triggers=?1", [TRIGGERS_VERSION])?;
    tx.commit()?;
    Ok(())
}

const TICK: &str = "UPDATE sync_state SET seq = seq + 1, clock = max(clock + 1, CAST(unixepoch('subsec') * 1000 AS INTEGER));";
const QUIET: &str = "(SELECT applying FROM sync_state) = 0";

fn trigger_sql() -> String {
    let mut out = String::new();
    // Ids are reused by SQLite, so comments and ratings must not outlive the thing they are about.
    for (t, ty) in [("seasons", "season"), ("episodes", "episode"), ("media", "media"), ("works", "work"), ("creators", "creator"), ("universes", "universe"), ("tags", "tag")] {
        out += &format!(
            "CREATE TRIGGER sync_clean_{t} AFTER DELETE ON {t} BEGIN
               DELETE FROM comments WHERE target_type='{ty}' AND target_id=OLD.id;
               DELETE FROM ratings WHERE target_type='{ty}' AND target_id=OLD.id;
             END;\n"
        );
    }
    for t in TABLES {
        let name = t.name;
        let new_key = if has_uid(name) { format!("(SELECT uid FROM {name} WHERE id = NEW.id)") } else { on(t.key, "NEW") };
        // New rows get their uid here; NEW.uid stays NULL, so the key is read back from the table.
        let fill = if has_uid(name) {
            format!("UPDATE {name} SET uid = lower(hex(randomblob(16))) WHERE id = NEW.id AND uid IS NULL;")
        } else {
            String::new()
        };
        out += &format!(
            "CREATE TRIGGER sync_ins_{name} AFTER INSERT ON {name} WHEN {QUIET} BEGIN
               {fill}
               {TICK}
               INSERT INTO sync_log (tbl, key, field, clock, device, seq)
                 SELECT '{name}', {new_key}, '', clock, device, seq FROM sync_state WHERE {new_key} IS NOT NULL
                 ON CONFLICT (tbl, key, field) DO UPDATE SET clock=excluded.clock, device=excluded.device, seq=excluded.seq,
                   floor = CASE WHEN sync_log.deleted THEN sync_log.clock ELSE sync_log.floor END, deleted=0;
             END;\n"
        );
        let old_key = on(t.key, "OLD");
        let own = on(t.own_delete, "OLD");
        out += &format!(
            "CREATE TRIGGER sync_del_{name} AFTER DELETE ON {name} WHEN {QUIET} AND {old_key} IS NOT NULL AND ({own}) BEGIN
               {TICK}
               DELETE FROM sync_log WHERE tbl='{name}' AND key={old_key} AND field<>'';
               INSERT INTO sync_log (tbl, key, field, clock, device, seq, deleted)
                 SELECT '{name}', {old_key}, '', clock, device, seq, 1 FROM sync_state WHERE 1
                 ON CONFLICT (tbl, key, field) DO UPDATE SET clock=excluded.clock, device=excluded.device, seq=excluded.seq, deleted=1;
             END;\n"
        );
        if t.fields.is_empty() {
            continue;
        }
        let changed = |f: &Field| f.cols.iter().map(|c| format!("OLD.{c} IS NOT NEW.{c}")).collect::<Vec<_>>().join(" OR ");
        let any = t.fields.iter().map(changed).collect::<Vec<_>>().join(" OR ");
        let row_key = on(t.key, "NEW");
        let mut body = String::new();
        for f in t.fields {
            body += &format!(
                "INSERT INTO sync_log (tbl, key, field, clock, device, seq)
                   SELECT '{name}', {row_key}, '{}', clock, device, seq FROM sync_state WHERE ({}) AND {row_key} IS NOT NULL
                   ON CONFLICT (tbl, key, field) DO UPDATE SET clock=excluded.clock, device=excluded.device, seq=excluded.seq;\n",
                f.name,
                changed(f)
            );
        }
        out += &format!("CREATE TRIGGER sync_upd_{name} AFTER UPDATE ON {name} WHEN {QUIET} AND ({any}) BEGIN {TICK} {body} END;\n");
    }
    out
}

// ───────────────────────── wire format ─────────────────────────

type Clock = (i64, String);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SyncRow {
    pub t: String,
    pub k: String,
    /// Clock of the row itself: creation, or deletion if `del`.
    pub c: Clock,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub del: bool,
    /// With `del`: removed by the user, not by tidying up. Files below it are not to be filed again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub floor: i64,
    /// Every field with its own clock.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub f: BTreeMap<String, (Vec<Value>, i64, String)>,
}
fn is_zero(v: &i64) -> bool {
    *v == 0
}

impl SyncRow {
    fn newest(&self) -> Clock {
        self.f.values().map(|(_, c, d)| (*c, d.clone())).chain([self.c.clone()]).max().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncBatch {
    pub device: String,
    /// Pass this as `since` next time.
    pub cursor: i64,
    /// (table, merged-away uid, kept uid), see `Store::unify`.
    #[serde(default)]
    pub aliases: Vec<(String, String, String)>,
    pub rows: Vec<SyncRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub created: usize,
    pub updated: usize,
    pub deleted: usize,
    /// Rows whose parent is gone here.
    pub skipped: usize,
    /// Something deleted here came back: pull again from 0 to also get what hangs below it.
    pub needs_full: bool,
}

#[derive(Default)]
struct Log {
    clock: Clock,
    deleted: bool,
    floor: i64,
    own: BTreeMap<String, Clock>,
}

impl Log {
    /// Clock of one field: its own, or the row's creation, or "no opinion" for an untouched default.
    fn of(&self, field: &str, is_default: bool) -> Clock {
        match self.own.get(field) {
            Some(c) => c.clone(),
            None if is_default => (self.floor, String::new()),
            None => self.clock.clone(),
        }
    }
}

fn to_json(v: Sql) -> Value {
    match v {
        Sql::Null | Sql::Blob(_) => Value::Null,
        Sql::Integer(i) => json!(i),
        Sql::Real(r) => json!(r),
        Sql::Text(s) => Value::String(s),
    }
}
fn to_sql(v: &Value) -> Sql {
    match v {
        Value::Bool(b) => Sql::Integer(*b as i64),
        Value::Number(n) => n.as_i64().map(Sql::Integer).or_else(|| n.as_f64().map(Sql::Real)).unwrap_or(Sql::Null),
        Value::String(s) => Sql::Text(s.clone()),
        _ => Sql::Null,
    }
}

type Assign = Vec<(&'static str, Sql)>;

impl Store {
    pub fn sync_device(&self) -> Result<String> {
        Ok(self.conn.query_row("SELECT device FROM sync_state", [], |r| r.get(0))?)
    }

    /// Goes up with every change to the library, whoever made it. Cheap way to ask "anything new?".
    pub fn sync_seq(&self) -> Result<i64> {
        Ok(self.conn.query_row("SELECT seq FROM sync_state", [], |r| r.get(0))?)
    }

    /// Everything that changed after `since` (0 = the whole library).
    pub fn sync_export(&self, since: i64) -> Result<SyncBatch> {
        let tx = self.conn.unchecked_transaction()?; // one consistent snapshot
        let mut batch = SyncBatch { device: self.sync_device()?, cursor: self.sync_seq()?, ..Default::default() };
        batch.aliases = {
            let mut st = tx.prepare("SELECT tbl, uid, into_uid FROM sync_alias")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let keys: Vec<(String, String)> = {
            let mut st = tx.prepare("SELECT DISTINCT tbl, key FROM sync_log WHERE seq > ?1")?;
            let rows = st.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (t, key) in keys {
            let Some(mut row) = table(&t).map(|t| self.sync_row(t, &key)).transpose()?.flatten() else { continue };
            if t == "media" {
                self.hide_path(&mut row, &batch.device);
            }
            batch.rows.push(row);
        }
        Ok(batch)
    }

    /// One row with its clocks, or its tombstone. None if it vanished together with its parent.
    fn sync_row(&self, t: &Table, key: &str) -> Result<Option<SyncRow>> {
        let log = self.sync_log(t.name, key)?.unwrap_or_default();
        let mut row = SyncRow { t: t.name.into(), k: key.into(), c: log.clock.clone(), del: log.deleted, removed: log.deleted && log.own.contains_key(REMOVED), floor: log.floor, f: BTreeMap::new() };
        if !log.deleted {
            let Some(values) = self.sync_read(t, key)? else { return Ok(None) };
            for (f, (vals, is_default)) in t.fields.iter().zip(values) {
                let (c, d) = log.of(f.name, is_default);
                row.f.insert(f.name.into(), (vals, c, d));
            }
        }
        Ok(Some(row))
    }

    /// Merge another device's changes. All or nothing.
    pub fn sync_apply(&self, batch: &SyncBatch) -> Result<SyncReport> {
        let newest = batch.rows.iter().map(|r| r.newest().0).max().unwrap_or(0);
        if newest > now() * 1000 + MAX_AHEAD_MS {
            bail!("另一台裝置的時間比這台快超過一天，請先校正兩台裝置的時間再同步");
        }
        let covers = self.cover_files()?;
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("UPDATE sync_state SET applying=1, clock=max(clock, ?1)", [newest])?;
        let me = self.sync_device()?;
        let mut rep = SyncReport::default();
        for (t, drop, keep) in &batch.aliases {
            let (drop, keep) = (self.canonical(drop)?, self.canonical(keep)?);
            // Aliases always point to the smaller uid, so they can't form a loop.
            if has_uid(t) && keep < drop {
                self.merge_uid(t, &keep, &drop, &me)?;
            }
        }
        for t in TABLES {
            for r in batch.rows.iter().filter(|r| r.t == t.name && !r.del) {
                self.sync_upsert(t, r, &me, &mut rep)?;
            }
        }
        for t in TABLES.iter().rev() {
            for r in batch.rows.iter().filter(|r| r.t == t.name && r.del) {
                self.sync_delete(t, r, &mut rep)?;
            }
        }
        tx.execute("UPDATE sync_state SET applying=0", [])?;
        tx.commit()?;
        for c in covers.difference(&self.cover_files()?) {
            self.drop_cover(c);
        }
        Ok(rep)
    }

    // ── log ──

    fn sync_log(&self, t: &str, key: &str) -> Result<Option<Log>> {
        let mut st = self.conn.prepare_cached("SELECT field, clock, device, deleted, floor FROM sync_log WHERE tbl=?1 AND key=?2")?;
        let mut rows = st.query([t, key])?;
        let mut log: Option<Log> = None;
        while let Some(r) = rows.next()? {
            let l = log.get_or_insert_with(Log::default);
            let field: String = r.get(0)?;
            let clock: Clock = (r.get(1)?, r.get(2)?);
            if field.is_empty() {
                l.clock = clock;
                l.deleted = r.get(3)?;
                l.floor = r.get(4)?;
            } else {
                l.own.insert(field, clock);
            }
        }
        Ok(log)
    }

    fn bump_seq(&self) -> Result<i64> {
        self.conn.execute("UPDATE sync_state SET seq=seq+1", [])?;
        self.sync_seq()
    }

    fn write_log(&self, t: &str, key: &str, field: &str, c: &Clock, seq: i64, deleted: bool, floor: i64) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO sync_log (tbl, key, field, clock, device, seq, deleted, floor) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT (tbl, key, field) DO UPDATE SET clock=?4, device=?5, seq=?6, deleted=?7, floor=?8",
            )?
            .execute(params![t, key, field, c.0, c.1, seq, deleted, floor])?;
        Ok(())
    }

    // ── rows ──

    fn id_of(&self, t: &str, uid: &str) -> Result<Option<i64>> {
        debug_assert!(has_uid(t));
        Ok(self.conn.prepare_cached(&format!("SELECT id FROM {t} WHERE uid=?1"))?.query_row([uid], |r| r.get(0)).optional()?)
    }

    fn target_id(&self, ty: &str, uid: &str) -> Result<Option<i64>> {
        if !TARGET_TYPES.contains(&ty) {
            return Ok(None);
        }
        let t = if ty == "media" { "media".to_string() } else { format!("{ty}s") };
        self.id_of(&t, uid)
    }

    /// Columns that identify the row with this key here, or None if what it points at isn't here.
    fn key_cols(&self, t: &str, key: &str) -> Result<Option<Assign>> {
        let parts: Vec<&str> = key.splitn(3, '|').collect();
        let int = |c: &'static str, v: Option<i64>| v.map(|v| (c, Sql::Integer(v)));
        let cols: Option<Assign> = match (t, parts.as_slice()) {
            ("progress", [m]) => int("media_id", self.id_of("media", m)?).map(|a| vec![a]),
            ("work_tags", [w, x]) => int("work_id", self.id_of("works", w)?).zip(int("tag_id", self.id_of("tags", x)?)).map(|(a, b)| vec![a, b]),
            ("work_creators", [w, c, role]) => int("work_id", self.id_of("works", w)?)
                .zip(int("creator_id", self.id_of("creators", c)?))
                .map(|(a, b)| vec![a, b, ("role", Sql::Text(role.to_string()))]),
            ("ratings", [ty, uid]) => int("target_id", self.target_id(ty, uid)?).map(|a| vec![("target_type", Sql::Text(ty.to_string())), a]),
            (_, [uid]) if has_uid(t) => Some(vec![("uid", Sql::Text(uid.to_string()))]),
            _ => None,
        };
        Ok(cols)
    }

    /// WHERE clause + arguments for the row with this key.
    fn locate(&self, t: &str, key: &str) -> Result<Option<(String, Vec<Sql>)>> {
        if t == "relations" {
            let Some((a, b)) = key.split_once('|') else { return Ok(None) };
            return Ok(self.id_of("works", a)?.zip(self.id_of("works", b)?).map(|(a, b)| {
                ("(x.from_work=?1 AND x.to_work=?2) OR (x.from_work=?2 AND x.to_work=?1)".to_string(), vec![Sql::Integer(a), Sql::Integer(b)])
            }));
        }
        Ok(self.key_cols(t, key)?.map(|cols| {
            let wh = cols.iter().enumerate().map(|(i, (c, _))| format!("x.{c}=?{}", i + 1)).collect::<Vec<_>>().join(" AND ");
            (wh, cols.into_iter().map(|(_, v)| v).collect())
        }))
    }

    /// Each field's values and whether it is still an untouched default.
    fn sync_read(&self, t: &Table, key: &str) -> Result<Option<Vec<(Vec<Value>, bool)>>> {
        let Some((wh, args)) = self.locate(t.name, key)? else { return Ok(None) };
        let mut exprs: Vec<String> = vec!["1".into()];
        for f in t.fields {
            exprs.push(f.is_default.map(|d| on(d, "x")).unwrap_or("0".into()));
            exprs.extend(f.get.iter().map(|g| on(g, "x")));
        }
        let sql = format!("SELECT {} FROM {} x WHERE {wh}", exprs.join(", "), t.name);
        let mut st = self.conn.prepare_cached(&sql)?;
        Ok(st
            .query_row(rusqlite::params_from_iter(args), |r| {
                let mut i = 1;
                let mut out = vec![];
                for f in t.fields {
                    let is_default: bool = r.get(i)?;
                    i += 1;
                    let mut vals = vec![];
                    for _ in f.get {
                        vals.push(to_json(r.get(i)?));
                        i += 1;
                    }
                    out.push((vals, is_default));
                }
                Ok(out)
            })
            .optional()?)
    }

    /// Column values for one field, None if invalid or if what it refers to isn't here.
    fn field_cols(&self, t: &str, key: &str, f: &Field, v: &[Value], me: &str) -> Result<Option<Assign>> {
        if v.len() != f.get.len() {
            return Ok(None);
        }
        let s = |i: usize| v[i].as_str().unwrap_or("");
        let optional_ref = |col: &'static str, table: &str| -> Result<Option<Assign>> {
            let id = match v[0].as_str() {
                Some(u) => self.id_of(table, &self.canonical(u)?)?,
                None => None,
            };
            Ok(Some(vec![(col, id.map(Sql::Integer).unwrap_or(Sql::Null))]))
        };
        let required = |col: &'static str, id: Option<i64>| id.map(|id| vec![(col, Sql::Integer(id))]);
        match (t, f.name) {
            ("works", "universe") | ("doujin_origins", "universe") => optional_ref("universe_id", "universes"),
            ("media", "episode") => optional_ref("episode_id", "episodes"),
            ("doujin_origins", "origin") => optional_ref("origin_work_id", "works"),
            ("seasons", "work") | ("doujin_origins", "work") => Ok(required("work_id", self.id_of("works", s(0))?)),
            ("bookmarks", "media") => Ok(required("media_id", self.id_of("media", &self.canonical(s(0))?)?)),
            ("episodes", "season") => Ok(required("season_id", self.id_of("seasons", s(0))?)),
            ("comments", "parent") => match v[0].as_str() {
                None => Ok(Some(vec![("parent_id", Sql::Null)])),
                Some(u) => Ok(required("parent_id", self.id_of("comments", u)?)),
            },
            ("comments", "target") => {
                let id = self.target_id(s(0), &self.canonical(s(1))?)?;
                Ok(id.map(|id| vec![("target_type", Sql::Text(s(0).into())), ("target_id", Sql::Integer(id))]))
            }
            ("media", "place") => {
                let (source, uri) = match s(0) {
                    // A file on another device. Its real path is neither sent nor accepted.
                    "local" => {
                        let origin = s(1);
                        if origin == me || origin.is_empty() || !origin.bytes().all(|b| b.is_ascii_hexdigit()) {
                            return Ok(None);
                        }
                        ("peer".to_string(), format!("peer:{origin}/{key}"))
                    }
                    src if !src.is_empty() && src != "peer" && (s(1).starts_with("https://") || s(1).starts_with("http://")) => (src.to_string(), s(1).to_string()),
                    _ => return Ok(None),
                };
                Ok(Some(vec![("source", Sql::Text(source)), ("uri", Sql::Text(uri))]))
            }
            _ => {
                let ok = match (t, f.name) {
                    ("works", "kind") => WORK_KINDS.contains(&s(0)),
                    ("media", "format") => ["", "pages", "text", "image"].contains(&s(0)),
                    ("works", "watch_status") => WATCH_STATUSES.contains(&s(0)),
                    ("works", "title") | ("tags", "name") | ("creators", "name") => !s(0).trim().is_empty(),
                    ("ratings", "score") => v[0].as_i64().is_some_and(|n| (0..=100).contains(&n)),
                    _ => true,
                };
                Ok(ok.then(|| f.cols.iter().zip(v).map(|(c, v)| (*c, to_sql(v))).collect()))
            }
        }
    }

    fn hide_path(&self, row: &mut SyncRow, me: &str) {
        let Some((place, _, _)) = row.f.get("place") else { return };
        let (source, uri) = (place[0].as_str().unwrap_or("").to_string(), place[1].as_str().unwrap_or("").to_string());
        let origin = match source.as_str() {
            "local" => me.to_string(),
            "peer" => uri.trim_start_matches("peer:").split('/').next().unwrap_or("").to_string(),
            _ => return,
        };
        if let Some((title, _, _)) = row.f.get_mut("title") {
            if source == "local" && title[0].as_str() == Some("") {
                title[0] = json!(file_name(&uri));
            }
        }
        if let Some((place, _, _)) = row.f.get_mut("place") {
            *place = vec![json!("local"), json!(origin)];
        }
    }

    // ── merge ──

    fn sync_upsert(&self, t: &Table, r: &SyncRow, me: &str, rep: &mut SyncReport) -> Result<()> {
        let mut key = self.canonical(&r.k)?;
        if has_uid(t.name) {
            key = self.unify(t.name, &key, r, me)?;
        }
        let log = self.sync_log(t.name, &key)?;
        if let Some(l) = log.as_ref().filter(|l| l.deleted) {
            if r.newest() <= l.clock {
                return Ok(());
            }
        }
        match self.sync_read(t, &key)? {
            Some(local) => {
                let log = log.unwrap_or_default();
                let mut set: Assign = vec![];
                let mut won: Vec<(&str, Clock)> = vec![];
                for (f, (vals, is_default)) in t.fields.iter().zip(&local) {
                    let Some((rv, rc, rd)) = r.f.get(f.name) else { continue };
                    let remote: Clock = (*rc, rd.clone());
                    let mine = log.of(f.name, *is_default);
                    // A reference is emptied here while its target is missing; same clock, so take it back.
                    let lost = remote == mine && vals == &[Value::Null] && rv != vals;
                    if remote <= mine && !lost {
                        continue;
                    }
                    let Some(cols) = self.field_cols(t.name, &key, f, rv, me)? else { continue };
                    if rv != vals {
                        set.extend(cols);
                    }
                    won.push((f.name, remote));
                }
                let floor = log.floor.max(r.floor);
                if won.is_empty() && floor == log.floor {
                    return Ok(());
                }
                let seq = self.bump_seq()?;
                for (name, c) in &won {
                    self.write_log(t.name, &key, name, c, seq, false, 0)?;
                }
                if floor != log.floor {
                    self.write_log(t.name, &key, "", &log.clock, seq, false, floor)?;
                }
                if !set.is_empty() {
                    self.sync_update(t, &key, &set, r)?;
                    rep.updated += 1;
                }
            }
            None => {
                let revived = log.is_some();
                let Some(mut cols) = (if t.name == "relations" { self.locate(t.name, &key)?.map(|_| vec![]) } else { self.key_cols(t.name, &key)? }) else {
                    rep.skipped += 1;
                    return Ok(());
                };
                for f in t.fields {
                    let got = match r.f.get(f.name) {
                        Some((v, _, _)) => self.field_cols(t.name, &key, f, v, me)?,
                        // A device with an older version doesn't know the field yet: the column's default will do.
                        None if f.is_default.is_some() => continue,
                        None => None,
                    };
                    match got {
                        Some(c) => cols.extend(c),
                        None => {
                            // Not usable without its parent, its title, its place…
                            rep.skipped += 1;
                            return Ok(());
                        }
                    }
                }
                if t.name == "relations" {
                    cols = match self.relation_cols(&key, r)? {
                        Some(c) => c,
                        None => return Ok(()),
                    };
                }
                let names = cols.iter().map(|(c, _)| *c).collect::<Vec<_>>().join(", ");
                let marks = (1..=cols.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
                self.conn
                    .prepare_cached(&format!("INSERT INTO {} ({names}) VALUES ({marks})", t.name))?
                    .execute(rusqlite::params_from_iter(cols.into_iter().map(|(_, v)| v)))?;
                let seq = self.bump_seq()?;
                self.conn.execute("DELETE FROM sync_log WHERE tbl=?1 AND key=?2", [t.name, &key])?;
                let floor = r.floor.max(log.filter(|l| l.deleted).map(|l| l.clock.0).unwrap_or(0));
                self.write_log(t.name, &key, "", &r.c, seq, false, floor)?;
                for (name, (_, c, d)) in &r.f {
                    // Fields that share the row's clock need no entry; untouched defaults (older) don't either.
                    if (*c, d) > (r.c.0, &r.c.1) {
                        self.write_log(t.name, &key, name, &(*c, d.clone()), seq, false, 0)?;
                    }
                }
                self.after_change(t.name, &key)?;
                rep.created += 1;
                rep.needs_full |= revived && has_uid(t.name);
            }
        }
        Ok(())
    }

    fn relation_cols(&self, key: &str, r: &SyncRow) -> Result<Option<Assign>> {
        let Some((v, _, _)) = r.f.get("rel") else { return Ok(None) };
        let (from, kind) = (self.canonical(v[0].as_str().unwrap_or(""))?, v.get(1).and_then(Value::as_str).unwrap_or(""));
        let Some((a, b)) = key.split_once('|') else { return Ok(None) };
        let to = if from == a { b } else { a };
        if !RELATION_KINDS.iter().any(|(k, _)| *k == kind) || (from != a && from != b) {
            return Ok(None);
        }
        Ok(self
            .id_of("works", &from)?
            .zip(self.id_of("works", to)?)
            .map(|(f, t)| vec![("from_work", Sql::Integer(f)), ("to_work", Sql::Integer(t)), ("kind", Sql::Text(kind.into()))]))
    }

    fn sync_update(&self, t: &Table, key: &str, set: &Assign, r: &SyncRow) -> Result<()> {
        let Some((wh, mut args)) = self.locate(t.name, key)? else { return Ok(()) };
        if t.name == "relations" {
            if let Some(cols) = self.relation_cols(key, r)? {
                self.conn.execute(&format!("DELETE FROM relations AS x WHERE {wh}"), rusqlite::params_from_iter(args))?;
                self.conn.execute("INSERT INTO relations (from_work, to_work, kind) VALUES (?1, ?2, ?3)", rusqlite::params_from_iter(cols.into_iter().map(|(_, v)| v)))?;
            }
            return Ok(());
        }
        let n = args.len();
        let sets = set.iter().enumerate().map(|(i, (c, _))| format!("{c}=?{}", n + i + 1)).collect::<Vec<_>>().join(", ");
        args.extend(set.iter().map(|(_, v)| v.clone()));
        self.conn.prepare_cached(&format!("UPDATE {} AS x SET {sets} WHERE {wh}", t.name))?.execute(rusqlite::params_from_iter(args))?;
        self.after_change(t.name, key)
    }

    /// Things derived from synced columns.
    fn after_change(&self, t: &str, key: &str) -> Result<()> {
        match t {
            "works" => {
                if let Some(id) = self.id_of("works", key)? {
                    self.refresh_work_keys(id)?;
                }
            }
            "comments" => {
                if let Some(id) = self.id_of("comments", key)? {
                    self.refresh_anchors(id)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn sync_delete(&self, t: &Table, r: &SyncRow, rep: &mut SyncReport) -> Result<()> {
        let key = self.canonical(&r.k)?;
        if key != r.k && has_uid(t.name) {
            return Ok(()); // the duplicate was deleted; the one it was merged into lives on
        }
        let log = self.sync_log(t.name, &key)?;
        if log.as_ref().is_some_and(|l| l.deleted && l.clock >= r.c) {
            return Ok(());
        }
        if let (Some(local), Some(l)) = (self.sync_read(t, &key)?, &log) {
            let newest = t.fields.iter().zip(&local).map(|(f, (_, d))| l.of(f.name, *d)).chain([l.clock.clone()]).max().unwrap_or_default();
            if newest > r.c {
                // Changed after the deletion: it stays, minus anything older than the deletion that has a default.
                if l.floor < r.c.0 {
                    let seq = self.bump_seq()?;
                    if t.name == "progress" && !local[1].1 && l.of("done", false) < r.c {
                        let id = self.id_of("media", &key)?;
                        self.conn.execute("UPDATE progress SET finished=0, play_count=0 WHERE media_id=?1", [id])?;
                        self.conn.execute("DELETE FROM sync_log WHERE tbl='progress' AND key=?1 AND field='done'", [&key])?;
                    }
                    self.write_log(t.name, &key, "", &l.clock, seq, false, r.c.0)?;
                }
                return Ok(());
            }
            if let Some((wh, args)) = self.locate(t.name, &key)? {
                if r.removed {
                    self.hide_files(t.name, &key, &r.c)?;
                }
                self.conn.execute(&format!("DELETE FROM {} AS x WHERE {wh}", t.name), rusqlite::params_from_iter(args))?;
                rep.deleted += 1;
            }
        }
        let seq = self.bump_seq()?;
        self.conn.execute("DELETE FROM sync_log WHERE tbl=?1 AND key=?2", [t.name, &key])?;
        self.write_log(t.name, &key, "", &r.c, seq, true, 0)?;
        if r.removed {
            self.write_log(t.name, &key, REMOVED, &r.c, seq, true, 0)?;
        }
        Ok(())
    }

    /// Mark the tombstone of something the user just deleted together with its files. Merging, moving files and
    /// forgetting missing ones leave tombstones too, but those must not hide a file another device still has.
    pub(crate) fn mark_removed(&self, t: &str, uid: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_log (tbl, key, field, clock, device, seq, deleted)
             SELECT tbl, key, ?3, clock, device, seq, 1 FROM sync_log WHERE tbl=?1 AND key=?2 AND field='' AND deleted=1",
            [t, uid, REMOVED],
        )?;
        Ok(())
    }

    /// Files this device has below something the user removed elsewhere, which that device may not know about: like
    /// after deleting it here, a scan must not bring them back. With the deletion's clock, so all agree.
    fn hide_files(&self, t: &str, uid: &str, c: &Clock) -> Result<()> {
        let below = match t {
            "works" => "e.season_id IN (SELECT s.id FROM seasons s JOIN works w ON w.id=s.work_id WHERE w.uid=?1)",
            "seasons" => "e.season_id=(SELECT id FROM seasons WHERE uid=?1)",
            "episodes" => "e.uid=?1",
            _ => return Ok(()),
        };
        let media: Vec<String> = {
            let mut st = self.conn.prepare(&format!("SELECT uid FROM media WHERE hidden=0 AND episode_id IN (SELECT e.id FROM episodes e WHERE {below})"))?;
            let rows = st.query_map([uid], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for m in media {
            if self.sync_log("media", &m)?.unwrap_or_default().of("hidden", true) < *c {
                self.conn.execute("UPDATE media SET hidden=1 WHERE uid=?1", [&m])?;
                let seq = self.bump_seq()?;
                self.write_log("media", &m, "hidden", c, seq, false, 0)?;
            }
        }
        Ok(())
    }

    // ── the same thing created on two devices ──

    /// Replace merged-away uids in a key by the ones they were merged into.
    fn canonical(&self, key: &str) -> Result<String> {
        let mut out: Vec<String> = vec![];
        for part in key.split('|') {
            let mut cur = part.to_string();
            for _ in 0..8 {
                let mut st = self.conn.prepare_cached("SELECT into_uid FROM sync_alias WHERE uid=?1")?;
                match st.query_row([&cur], |r| r.get::<_, String>(0)).optional()? {
                    Some(n) => cur = n,
                    None => break,
                }
            }
            out.push(cur);
        }
        // Relation keys are sorted pairs; all others keep their order (ratings start with a word, links with the work).
        Ok(out.join("|"))
    }

    /// Tags, creators and universes are "the same" by name, online media by address. If this device already
    /// has one under another uid, the smaller uid is kept, so every device ends up with the same choice.
    fn unify(&self, t: &str, uid: &str, r: &SyncRow, me: &str) -> Result<String> {
        if let (Some(l), Some((_, c, d))) = (self.sync_log(t, uid)?, r.f.get("name")) {
            let outdated = if l.deleted { l.clock >= r.newest() } else { l.of("name", false) >= (*c, d.clone()) };
            if outdated {
                return Ok(uid.into()); // renamed or deleted here since: the incoming name is outdated
            }
        }
        let (sql, val) = match t {
            "tags" | "creators" | "universes" => {
                let name = r.f.get("name").and_then(|(v, _, _)| v[0].as_str()).unwrap_or("");
                (format!("SELECT uid FROM {t} WHERE name=?1 COLLATE NOCASE AND uid<>?2 ORDER BY uid LIMIT 1"), name.to_string())
            }
            "media" => {
                let v = r.f.get("place").map(|(v, _, _)| v.clone()).unwrap_or_default();
                if v.first().and_then(Value::as_str) == Some("local") {
                    return Ok(uid.into());
                }
                ("SELECT uid FROM media WHERE uri=?1 AND uid<>?2".to_string(), v.get(1).and_then(Value::as_str).unwrap_or("").to_string())
            }
            _ => return Ok(uid.into()),
        };
        let Some(other) = self.conn.query_row(&sql, [&val, uid], |r| r.get::<_, String>(0)).optional()? else { return Ok(uid.into()) };
        let (keep, drop) = if uid < other.as_str() { (uid.to_string(), other) } else { (other, uid.to_string()) };
        self.merge_uid(t, &keep, &drop, me)?;
        Ok(keep)
    }

    /// Two uids turned out to be one thing. What belongs to `drop` is taken out and merged back under `keep`
    /// by the same rules as changes from another device, so the result doesn't depend on who merges.
    fn merge_uid(&self, t: &str, keep: &str, drop: &str, me: &str) -> Result<()> {
        let Some(table_) = table(t) else { return Ok(()) };
        let c = &self.conn;
        let mut rep = SyncReport::default();

        // Link rows (tags on works, ratings, progress…) that mention `drop`.
        let linked: Vec<(String, String)> = {
            let mut st = c.prepare("SELECT tbl, key FROM sync_log WHERE tbl<>?1 AND field='' AND key LIKE '%' || ?2 || '%'")?;
            let rows = st.query_map([t, drop], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut links: Vec<(&Table, SyncRow)> = vec![];
        for (lt, key) in linked {
            let Some(lt) = table(&lt) else { continue };
            if let Some(mut row) = self.sync_row(lt, &key)? {
                row.k = key.replace(drop, keep);
                links.push((lt, row));
            }
            if let Some((wh, args)) = self.locate(lt.name, &key)? {
                c.execute(&format!("DELETE FROM {} AS x WHERE {wh}", lt.name), rusqlite::params_from_iter(args))?;
            }
            c.execute("DELETE FROM sync_log WHERE tbl=?1 AND key=?2", [lt.name, &key])?;
        }

        // The row itself.
        let own = self.sync_row(table_, drop)?.filter(|r| !r.del);
        match (self.id_of(t, keep)?, self.id_of(t, drop)?) {
            (Some(k), Some(d)) => {
                let ty = if t == "media" { "media" } else { t.trim_end_matches('s') };
                if t == "universes" {
                    c.execute("UPDATE works SET universe_id=?1 WHERE universe_id=?2", [k, d])?;
                    c.execute("UPDATE doujin_origins SET universe_id=?1 WHERE universe_id=?2", [k, d])?;
                }
                c.execute("UPDATE comments SET target_id=?1 WHERE target_type=?2 AND target_id=?3", params![k, ty, d])?;
                if t == "media" {
                    c.execute("UPDATE bookmarks SET media_id=?1 WHERE media_id=?2", [k, d])?;
                }
                c.execute(&format!("DELETE FROM {t} WHERE id=?1"), [d])?;
                c.execute("DELETE FROM sync_log WHERE tbl=?1 AND key=?2", [t, drop])?;
                c.execute("INSERT INTO sync_alias (uid, into_uid, tbl) VALUES (?1, ?2, ?3) ON CONFLICT (uid) DO UPDATE SET into_uid=?2", [drop, keep, t])?;
                if let Some(mut own) = own {
                    own.k = keep.into();
                    self.sync_upsert(table_, &own, me, &mut rep)?;
                }
            }
            (None, Some(d)) => {
                let tomb = self.sync_log(t, keep)?.filter(|l| l.deleted).map(|l| l.clock);
                c.execute(&format!("UPDATE {t} SET uid=?1 WHERE id=?2"), params![keep, d])?;
                c.execute("DELETE FROM sync_log WHERE tbl=?1 AND key=?2", [t, keep])?;
                let seq = self.bump_seq()?;
                c.execute("UPDATE sync_log SET key=?1, seq=?4 WHERE tbl=?2 AND key=?3", params![keep, t, drop, seq])?;
                if let Some(tomb) = tomb {
                    if own.is_some_and(|o| o.newest() > tomb) {
                        c.execute("UPDATE sync_log SET floor=max(floor, ?1) WHERE tbl=?2 AND key=?3 AND field=''", params![tomb.0, t, keep])?;
                    } else {
                        c.execute(&format!("DELETE FROM {t} WHERE id=?1"), [d])?;
                        c.execute("DELETE FROM sync_log WHERE tbl=?1 AND key=?2", [t, keep])?;
                        self.write_log(t, keep, "", &tomb, seq, true, 0)?;
                    }
                }
            }
            _ => {
                c.execute("DELETE FROM sync_log WHERE tbl=?1 AND key=?2", [t, drop])?;
            }
        }
        c.execute("INSERT INTO sync_alias (uid, into_uid, tbl) VALUES (?1, ?2, ?3) ON CONFLICT (uid) DO UPDATE SET into_uid=?2", [drop, keep, t])?;
        for (lt, row) in links {
            if row.del {
                self.sync_delete(lt, &row, &mut rep)?;
            } else {
                self.sync_upsert(lt, &row, me, &mut rep)?;
            }
        }
        self.bump_seq()?;
        Ok(())
    }
}
