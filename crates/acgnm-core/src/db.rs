use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;

/// Each entry is applied once, in order. Never edit an applied migration; append a new one.
const MIGRATIONS: &[&str] = &[
    // 1: initial schema
    r#"
    CREATE TABLE universes (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        note TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE works (
        id INTEGER PRIMARY KEY,
        kind TEXT NOT NULL DEFAULT 'anime',
        title TEXT NOT NULL,
        title_native TEXT NOT NULL DEFAULT '',
        title_alt TEXT NOT NULL DEFAULT '',
        year INTEGER,
        synopsis TEXT NOT NULL DEFAULT '',
        cover TEXT NOT NULL DEFAULT '',
        watch_status TEXT NOT NULL DEFAULT 'none',
        favorite INTEGER NOT NULL DEFAULT 0,
        universe_id INTEGER REFERENCES universes(id) ON DELETE SET NULL,
        external_ids TEXT NOT NULL DEFAULT '{}',
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    CREATE INDEX works_kind ON works(kind);
    CREATE TABLE work_keys (
        work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
        key TEXT NOT NULL,
        PRIMARY KEY (work_id, key)
    );
    CREATE INDEX work_keys_key ON work_keys(key);
    CREATE TABLE seasons (
        id INTEGER PRIMARY KEY,
        work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
        number INTEGER NOT NULL DEFAULT 1,
        title TEXT NOT NULL DEFAULT '',
        kind TEXT NOT NULL DEFAULT 'tv',
        year INTEGER,
        sort_order INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX seasons_work ON seasons(work_id);
    CREATE TABLE episodes (
        id INTEGER PRIMARY KEY,
        season_id INTEGER NOT NULL REFERENCES seasons(id) ON DELETE CASCADE,
        number REAL,
        title TEXT NOT NULL DEFAULT '',
        kind TEXT NOT NULL DEFAULT 'main',
        is_new INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    );
    CREATE INDEX episodes_season ON episodes(season_id, number);
    CREATE TABLE media (
        id INTEGER PRIMARY KEY,
        episode_id INTEGER REFERENCES episodes(id) ON DELETE SET NULL,
        source TEXT NOT NULL DEFAULT 'local',
        uri TEXT NOT NULL UNIQUE,
        title TEXT NOT NULL DEFAULT '',
        duration REAL,
        size INTEGER,
        mtime INTEGER,
        missing INTEGER NOT NULL DEFAULT 0,
        added_at INTEGER NOT NULL
    );
    CREATE INDEX media_episode ON media(episode_id);
    CREATE TABLE progress (
        media_id INTEGER PRIMARY KEY REFERENCES media(id) ON DELETE CASCADE,
        position REAL NOT NULL DEFAULT 0,
        duration REAL,
        finished INTEGER NOT NULL DEFAULT 0,
        play_count INTEGER NOT NULL DEFAULT 0,
        updated_at INTEGER NOT NULL
    );
    CREATE INDEX progress_updated ON progress(updated_at);
    CREATE TABLE relations (
        from_work INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
        to_work INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        PRIMARY KEY (from_work, to_work)
    );
    CREATE INDEX relations_to ON relations(to_work);
    CREATE TABLE creators (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        name_native TEXT NOT NULL DEFAULT '',
        kind TEXT NOT NULL DEFAULT 'person',
        note TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE work_creators (
        work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
        creator_id INTEGER NOT NULL REFERENCES creators(id) ON DELETE CASCADE,
        role TEXT NOT NULL DEFAULT 'original',
        PRIMARY KEY (work_id, creator_id, role)
    );
    CREATE INDEX work_creators_creator ON work_creators(creator_id);
    CREATE TABLE tags (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE COLLATE NOCASE,
        color TEXT NOT NULL DEFAULT '',
        grp TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE work_tags (
        work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
        tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
        PRIMARY KEY (work_id, tag_id)
    );
    CREATE INDEX work_tags_tag ON work_tags(tag_id);
    CREATE TABLE ratings (
        target_type TEXT NOT NULL,
        target_id INTEGER NOT NULL,
        score INTEGER NOT NULL CHECK (score BETWEEN 0 AND 100),
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (target_type, target_id)
    );
    CREATE TABLE comments (
        id INTEGER PRIMARY KEY,
        target_type TEXT NOT NULL,
        target_id INTEGER NOT NULL,
        parent_id INTEGER REFERENCES comments(id) ON DELETE CASCADE,
        body TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    CREATE INDEX comments_target ON comments(target_type, target_id);
    CREATE TABLE comment_anchors (
        comment_id INTEGER NOT NULL REFERENCES comments(id) ON DELETE CASCADE,
        start_ms INTEGER NOT NULL,
        end_ms INTEGER
    );
    CREATE INDEX comment_anchors_c ON comment_anchors(comment_id);
    CREATE TABLE subscriptions (
        id INTEGER PRIMARY KEY,
        work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
        season_id INTEGER REFERENCES seasons(id) ON DELETE SET NULL,
        provider TEXT NOT NULL,
        url TEXT NOT NULL,
        include_pattern TEXT NOT NULL DEFAULT '',
        exclude_pattern TEXT NOT NULL DEFAULT '',
        action TEXT NOT NULL DEFAULT 'notify',
        target_dir TEXT NOT NULL DEFAULT '',
        enabled INTEGER NOT NULL DEFAULT 1,
        last_checked INTEGER,
        last_error TEXT NOT NULL DEFAULT '',
        created_at INTEGER NOT NULL
    );
    CREATE TABLE feed_items (
        id INTEGER PRIMARY KEY,
        subscription_id INTEGER NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
        guid TEXT NOT NULL,
        title TEXT NOT NULL,
        url TEXT NOT NULL,
        episode REAL,
        published INTEGER,
        status TEXT NOT NULL DEFAULT 'new',
        media_id INTEGER REFERENCES media(id) ON DELETE SET NULL,
        found_at INTEGER NOT NULL,
        UNIQUE (subscription_id, guid)
    );
    CREATE TABLE settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    "#,
    // 2: OP/ED skip markers per season (seconds), chapter-independent
    r#"
    ALTER TABLE seasons ADD COLUMN skip_intro_start REAL;
    ALTER TABLE seasons ADD COLUMN skip_intro_end REAL;
    ALTER TABLE seasons ADD COLUMN skip_outro_start REAL;
    "#,
    // 3: directory mtimes for incremental scans
    r#"
    CREATE TABLE scan_dirs (
        path TEXT PRIMARY KEY,
        mtime INTEGER NOT NULL
    );
    "#,
    // 4: scans no longer rely on folder timestamps (unreliable on Windows/network drives)
    "DROP TABLE IF EXISTS scan_dirs;",
    // 5: stable ids + change log for multi-device sync (see sync.rs), and paired LAN devices.
    // The change log is filled for existing rows, and its triggers are created, by `sync::prepare`.
    r#"
    ALTER TABLE works ADD COLUMN uid TEXT;
    ALTER TABLE seasons ADD COLUMN uid TEXT;
    ALTER TABLE episodes ADD COLUMN uid TEXT;
    ALTER TABLE media ADD COLUMN uid TEXT;
    ALTER TABLE universes ADD COLUMN uid TEXT;
    ALTER TABLE creators ADD COLUMN uid TEXT;
    ALTER TABLE tags ADD COLUMN uid TEXT;
    ALTER TABLE comments ADD COLUMN uid TEXT;
    UPDATE works SET uid = lower(hex(randomblob(16)));
    UPDATE seasons SET uid = lower(hex(randomblob(16)));
    UPDATE episodes SET uid = lower(hex(randomblob(16)));
    UPDATE media SET uid = lower(hex(randomblob(16)));
    UPDATE universes SET uid = lower(hex(randomblob(16)));
    UPDATE creators SET uid = lower(hex(randomblob(16)));
    UPDATE tags SET uid = lower(hex(randomblob(16)));
    UPDATE comments SET uid = lower(hex(randomblob(16)));
    CREATE UNIQUE INDEX works_uid ON works(uid);
    CREATE UNIQUE INDEX seasons_uid ON seasons(uid);
    CREATE UNIQUE INDEX episodes_uid ON episodes(uid);
    CREATE UNIQUE INDEX media_uid ON media(uid);
    CREATE UNIQUE INDEX universes_uid ON universes(uid);
    CREATE UNIQUE INDEX creators_uid ON creators(uid);
    CREATE UNIQUE INDEX tags_uid ON tags(uid);
    CREATE UNIQUE INDEX comments_uid ON comments(uid);

    -- 同人: a property of the work itself, plus any number of originals. An original is a work in the
    -- library, a whole universe, or just a name until it is added. Kept apart from official adaptations.
    ALTER TABLE works ADD COLUMN doujin INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX works_doujin ON works(doujin);
    CREATE TABLE doujin_origins (
        id INTEGER PRIMARY KEY,
        uid TEXT UNIQUE,
        work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
        origin_work_id INTEGER REFERENCES works(id) ON DELETE SET NULL,
        universe_id INTEGER REFERENCES universes(id) ON DELETE SET NULL,
        name TEXT NOT NULL
    );
    CREATE INDEX doujin_origins_work ON doujin_origins(work_id);
    CREATE INDEX doujin_origins_origin ON doujin_origins(origin_work_id);
    CREATE INDEX doujin_origins_universe ON doujin_origins(universe_id);

    CREATE TABLE sync_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        device TEXT NOT NULL,              -- this library's own id
        clock INTEGER NOT NULL DEFAULT 0,  -- hybrid clock: ms since epoch, never goes backwards
        seq INTEGER NOT NULL DEFAULT 1,    -- local counter, bumped by every change (own or received)
        applying INTEGER NOT NULL DEFAULT 0, -- 1 while remote changes are being merged: triggers stay quiet
        triggers INTEGER NOT NULL DEFAULT 0  -- version of the generated triggers
    );
    INSERT INTO sync_state (id, device) VALUES (1, lower(hex(randomblob(8))));
    CREATE TABLE sync_log (
        tbl TEXT NOT NULL,
        key TEXT NOT NULL,
        field TEXT NOT NULL,               -- '' = the row itself; otherwise a field changed after creation
        clock INTEGER NOT NULL,
        device TEXT NOT NULL,
        seq INTEGER NOT NULL,
        deleted INTEGER NOT NULL DEFAULT 0,
        floor INTEGER NOT NULL DEFAULT 0,  -- clock of the last deletion, if the row was created again
        PRIMARY KEY (tbl, key, field)
    ) WITHOUT ROWID;
    CREATE INDEX sync_log_seq ON sync_log(seq);
    CREATE TABLE sync_alias (              -- same tag/creator/url created on two devices: old id -> kept id
        uid TEXT PRIMARY KEY,
        tbl TEXT NOT NULL,
        into_uid TEXT NOT NULL
    ) WITHOUT ROWID;

    CREATE TABLE share_devices (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        created_at INTEGER NOT NULL,
        last_seen INTEGER
    );
    "#,
    // 6: Reader (comics, novels, illustrations). `format` says how a media is opened: '' = video,
    // pages = comic archive or folder of images, text = novel, image = illustration (one or more pictures).
    // For these, progress.position counts pages or paragraphs instead of seconds.
    r#"
    ALTER TABLE media ADD COLUMN format TEXT NOT NULL DEFAULT '';
    ALTER TABLE media ADD COLUMN lang TEXT NOT NULL DEFAULT '';
    -- Hand-made paragraph pairs of two language versions, see read/align.rs. Kept on the translation.
    ALTER TABLE media ADD COLUMN align TEXT NOT NULL DEFAULT '';
    -- Removed from the library by the user: the scanner must not bring it back.
    ALTER TABLE media ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
    -- Reading direction, page layout… of this work (JSON). Empty: the general settings.
    ALTER TABLE works ADD COLUMN reader TEXT NOT NULL DEFAULT '';
    ALTER TABLE comment_anchors ADD COLUMN unit TEXT NOT NULL DEFAULT 'ms';
    CREATE TABLE bookmarks (
        id INTEGER PRIMARY KEY,
        uid TEXT UNIQUE,
        media_id INTEGER NOT NULL REFERENCES media(id) ON DELETE CASCADE,
        position REAL NOT NULL,
        label TEXT NOT NULL DEFAULT '',
        created_at INTEGER NOT NULL
    );
    CREATE INDEX bookmarks_media ON bookmarks(media_id, position);
    "#,
    // 7: watched by hand while there was no source, so no media whose progress could say it
    "ALTER TABLE episodes ADD COLUMN watched INTEGER NOT NULL DEFAULT 0;",
    // 8: what the tracker needs to file an item later. Until now a failed check counted as the first one:
    // sources that have only ever failed get their first check back, so old items aren't taken for new ones.
    r#"
    ALTER TABLE feed_items ADD COLUMN season INTEGER;
    ALTER TABLE feed_items ADD COLUMN download_url TEXT;
    UPDATE subscriptions SET last_checked = NULL
     WHERE last_error <> '' AND NOT EXISTS (SELECT 1 FROM feed_items WHERE subscription_id = subscriptions.id);
    "#,
];

/// A library older than this is copied before it is upgraded, so the user can go back to the previous app.
const BACKUP_BEFORE: i64 = 7;
const BACKUP_NAME: &str = "library-backup-v";

/// The version of the library this build reads and writes.
pub const VERSION: i64 = MIGRATIONS.len() as i64;

pub fn open(path: &Path) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut conn = Connection::open(path)?;
    // The app and the command line can have the library open together. A transaction that reads first and
    // writes later would fail at once if the other one wrote in between; this way it waits for its turn.
    conn.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > 0 && version < BACKUP_BEFORE {
        let backup = path.with_file_name(format!("{BACKUP_NAME}{version}.db"));
        if !backup.exists() {
            conn.execute("VACUUM INTO ?1", [backup.to_string_lossy()])?;
        }
    }
    init(&conn)?;
    Ok(conn)
}

/// Whether a copy kept from before an upgrade names this cover. Going back to that copy must not lose pictures.
pub fn backup_has_cover(conn: &Connection, cover: &str) -> bool {
    let Some(dir) = conn.path().map(Path::new).and_then(Path::parent).filter(|d| !d.as_os_str().is_empty()) else { return false };
    let names = |path: &Path| -> rusqlite::Result<bool> {
        let old = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        old.query_row("SELECT EXISTS (SELECT 1 FROM works WHERE cover=?1 COLLATE NOCASE)", [cover], |r| r.get(0))
    };
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).any(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        name.starts_with(BACKUP_NAME) && name.ends_with(".db") && names(&p).unwrap_or(true)
    })
}

/// A second connection that can only read. Used by LAN sharing, so browsing from another device never
/// waits for a folder scan and can't write even by mistake. Also how the command line reads.
pub fn open_read_only(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA busy_timeout=3000; PRAGMA query_only=ON;")?;
    Ok(conn)
}

/// Close the database behind a connection others may still hold; their later calls fail instead of writing.
/// The write-ahead log goes back into the file first, so `library.db` alone is the whole library.
pub fn close(conn: &mut Connection) -> Result<()> {
    let file = std::mem::replace(conn, Connection::open_in_memory()?);
    let _ = file.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    file.close().map_err(|(_, e)| e.into())
}

/// A library as an older version of the app left it.
#[cfg(test)]
pub fn create_old(path: &Path, version: usize) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA foreign_keys=ON;")?;
    for m in &MIGRATIONS[..version] {
        conn.execute_batch(m)?;
    }
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))?;
    Ok(conn)
}

pub fn open_memory() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    init(&conn)?;
    Ok(conn)
}

fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=3000;",
    )?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (i, m) in MIGRATIONS.iter().enumerate() {
        let v = i as i64 + 1;
        if v > version {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(m)?;
            tx.execute_batch(&format!("PRAGMA user_version = {v}"))?;
            tx.commit()?;
        }
    }
    crate::sync::prepare(conn)?;
    // Up to 0.1.0 comments and ratings stayed on a loose file when it was filed, where nothing shows them.
    // After `prepare`, so the change is logged for sync. Finds nothing once done.
    conn.execute_batch(
        "INSERT OR IGNORE INTO ratings (target_type, target_id, score, updated_at)
           SELECT 'episode', m.episode_id, r.score, r.updated_at FROM ratings r JOIN media m ON r.target_type='media' AND m.id=r.target_id WHERE m.episode_id IS NOT NULL;
         DELETE FROM ratings WHERE target_type='media' AND target_id IN (SELECT id FROM media WHERE episode_id IS NOT NULL);
         UPDATE comments SET target_type='episode', target_id=(SELECT m.episode_id FROM media m WHERE m.id=comments.target_id)
           WHERE target_type='media' AND target_id IN (SELECT id FROM media WHERE episode_id IS NOT NULL);",
    )?;
    Ok(())
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    #[test]
    fn closed_library_is_one_complete_file() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.db");
        let mut s = Store::new(open(&db).unwrap());
        let mut reader = open_read_only(&db).unwrap();
        for i in 0..50 {
            s.create_work("anime", &format!("W{i}")).unwrap();
        }
        reader.query_row("SELECT COUNT(*) FROM works", [], |r| r.get::<_, i64>(0)).unwrap();
        assert!(dir.path().join("library.db-wal").exists());

        close(&mut reader).unwrap();
        close(&mut s.conn).unwrap();
        assert!(!dir.path().join("library.db-wal").exists());
        assert!(s.create_work("anime", "too late").is_err());

        let copy = dir.path().join("copy.db");
        std::fs::copy(&db, &copy).unwrap();
        let n: i64 = open(&copy).unwrap().query_row("SELECT COUNT(*) FROM works", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 50);
    }
}
