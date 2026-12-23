//! Reader: comics, novels and illustrations. Reads files (`pages`, `text`, `epub`, `html`), pairs language
//! versions (`align`) and files them into the library (`scan`). `Shelf` keeps what was opened last in memory
//! and answers the UI; it is used by the desktop app and by LAN sharing alike.

pub mod align;
pub mod epub;
pub mod html;
pub mod links;
pub mod names;
pub mod pages;
pub mod scan;
#[cfg(test)]
mod tests;
pub mod text;

use crate::api::{arg, opt, v};
use crate::db::now;
use crate::library::Store;
use crate::model::{Bookmark, Media, PlayContext};
use align::{Pins, Row};
use anyhow::{anyhow, bail, Result};
use pages::Pages;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use text::TextBook;

/// Pages wider than this are sent smaller to grids and page lists.
pub const THUMB_WIDTH: u32 = 480;

/// Changes when the file does. Names cached copies.
pub fn stamp(path: &Path) -> u64 {
    let m = std::fs::metadata(path).ok();
    let time = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    let mut h = 0xcbf29ce484222325u64;
    for b in path.to_string_lossy().bytes().chain(m.map(|m| m.len()).unwrap_or(0).to_le_bytes()).chain(time.to_le_bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    h
}

/// Which reading format a file or folder is, by its name; None for anything the Reader can't open.
pub fn format_of(path: &Path) -> Option<&'static str> {
    if path.is_dir() {
        return Some("pages");
    }
    let e = pages::ext(path);
    if pages::is_archive(&e) {
        Some("pages")
    } else if text::TEXT_EXTS.contains(&e.as_str()) {
        Some("text")
    } else if pages::is_image(&path.to_string_lossy()) {
        Some("image")
    } else {
        None
    }
}

pub enum Book {
    Pages(Pages),
    Text(TextBook),
}

type Pair = ((u64, u64, String), Arc<Vec<Row>>);

pub struct Shelf {
    cache: PathBuf,
    books: Mutex<Vec<(u64, Arc<Book>)>>,
    pairs: Mutex<Vec<Pair>>,
    /// One slow open at a time, so the page requests that arrive together don't all unpack the same file.
    opening: Mutex<()>,
    /// Thumbnails being made. Decoding is the heavy part, and a grid asks for sixty at once.
    busy: Mutex<usize>,
    free: Condvar,
}

const THUMBS_AT_ONCE: usize = 3;
/// Books kept in memory, and archives kept unpacked.
const OPEN_BOOKS: usize = 6;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Bytes, content type, and whether the answer can never change (its address names this very version).
pub type Picture = (Vec<u8>, &'static str);

impl Shelf {
    /// `cache`: a folder for thumbnails and unpacked archives. Safe to delete at any time.
    pub fn new(cache: PathBuf) -> Self {
        Shelf { cache, books: Default::default(), pairs: Default::default(), opening: Default::default(), busy: Default::default(), free: Default::default() }
    }

    fn cached(&self, key: u64) -> Option<Arc<Book>> {
        let mut b = lock(&self.books);
        let i = b.iter().position(|x| x.0 == key)?;
        let x = b.remove(i);
        if matches!(&*x.1, Book::Pages(p) if !p.still_there()) {
            return None;
        }
        let book = x.1.clone();
        b.push(x);
        Some(book)
    }

    pub fn book(&self, m: &Media) -> Result<Arc<Book>> {
        if m.source != "local" {
            bail!("這不是本機檔案");
        }
        let path = Path::new(&m.uri);
        if !path.exists() {
            bail!("找不到檔案：{}", crate::library::file_name(&m.uri));
        }
        let key = stamp(path);
        if let Some(b) = self.cached(key) {
            return Ok(b);
        }
        let _one = lock(&self.opening);
        if let Some(b) = self.cached(key) {
            return Ok(b);
        }
        let book = Arc::new(match m.format.as_str() {
            "text" => Book::Text(TextBook::open(path)?),
            "pages" | "image" => Book::Pages(Pages::open(path, &self.cache)?),
            _ => bail!("這不是漫畫、小說或插畫"),
        });
        let mut b = lock(&self.books);
        b.push((key, book.clone()));
        if b.len() > OPEN_BOOKS {
            b.remove(0);
        }
        Ok(book)
    }

    pub fn text(&self, m: &Media) -> Result<Arc<Book>> {
        let b = self.book(m)?;
        match *b {
            Book::Text(_) => Ok(b),
            _ => bail!("這不是小說"),
        }
    }

    /// A page of a comic, or picture `n` of a novel, as it is in the file.
    pub fn picture(&self, m: &Media, n: usize) -> Result<Picture> {
        match &*self.book(m)? {
            Book::Pages(p) => Ok((p.read(n)?, p.pages.get(n).map(|p| pages::mime(&p.name)).unwrap_or("application/octet-stream"))),
            Book::Text(t) => t.image(n),
        }
    }

    /// Small version of a page, kept on disk. For a novel, `n` = 0 is the cover.
    pub fn thumb(&self, m: &Media, n: usize) -> Result<Picture> {
        let path = Path::new(&m.uri);
        let dir = self.cache.join("thumbs");
        let file = dir.join(format!("{:016x}-{n}.jpg", stamp(path)));
        if let Ok(b) = std::fs::read(&file) {
            if !b.is_empty() {
                return Ok((b, "image/jpeg"));
            }
        }
        let mut n_busy = lock(&self.busy);
        while *n_busy >= THUMBS_AT_ONCE {
            n_busy = self.free.wait(n_busy).unwrap_or_else(|e| e.into_inner());
        }
        *n_busy += 1;
        drop(n_busy);
        struct Done<'a>(&'a Shelf);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                *lock(&self.0.busy) -= 1;
                self.0.free.notify_one();
            }
        }
        let _done = Done(self);
        let (bytes, mime) = match m.format.as_str() {
            // Opening the whole text for its cover would be slow in a grid.
            "text" if pages::ext(path) == "epub" => {
                let mut meta = epub::metadata(path)?;
                meta.path = path.to_path_buf();
                match meta.cover() {
                    Ok(c) => c,
                    Err(_) => match &*self.book(m)? {
                        Book::Text(t) => t.cover()?,
                        _ => bail!("沒有封面"),
                    },
                }
            }
            "text" => bail!("沒有封面"),
            // Same for one picture: no need to look for its siblings.
            "image" if n == 0 => (pages::read_capped(std::fs::File::open(path)?)?, pages::mime(&m.uri)),
            _ => self.picture(m, n)?,
        };
        match pages::thumbnail(&bytes, THUMB_WIDTH) {
            Some(t) => {
                let _ = std::fs::create_dir_all(&dir);
                // Written under another name first: two requests may make the same one at once.
                let tmp = dir.join(format!("{:016x}-{n}.{:?}.tmp", stamp(path), std::thread::current().id()));
                if std::fs::write(&tmp, &t).and_then(|_| std::fs::rename(&tmp, &file)).is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
                Ok((t, "image/jpeg"))
            }
            None => Ok((bytes, mime)),
        }
    }

    /// Everything the Reader needs to open something. `ctx` comes from the library, so the library isn't
    /// locked while a big file is read.
    pub fn open(&self, ctx: PlayContext, extra: Extra) -> Result<Value> {
        let m = ctx.media.clone();
        let mut out = json!({ "context": ctx, "prefs": extra.prefs, "bookmarks": extra.bookmarks, "versions": extra.versions, "links": extra.links });
        match &*self.book(&m)? {
            Book::Pages(p) => {
                out["pages"] = json!(p.pages);
                out["total"] = json!(p.len());
            }
            Book::Text(t) => {
                out["text"] = t.outline();
                out["total"] = json!(t.blocks.len());
            }
        }
        // Follows the file, so a page that was looked at before never shows the old file's picture.
        out["version"] = json!(format!("{:x}", stamp(Path::new(&m.uri)) & 0xffff_ffff));
        Ok(out)
    }

    fn rows(&self, a: &Media, ta: &TextBook, b: &Media, tb: &TextBook, pins: &str) -> Arc<Vec<Row>> {
        let key = (stamp(Path::new(&a.uri)), stamp(Path::new(&b.uri)), pins.to_string());
        if let Some(r) = lock(&self.pairs).iter().find(|p| p.0 == key) {
            return r.1.clone();
        }
        let pins: Pins = serde_json::from_str(pins).unwrap_or_default();
        let rows = Arc::new(align::align(&ta.blocks, &ta.chapters, &tb.blocks, &tb.chapters, &pins));
        let mut c = lock(&self.pairs);
        c.push((key, rows.clone()));
        if c.len() > 4 {
            c.remove(0);
        }
        rows
    }

    /// One chapter. With a second version, as rows of matching paragraphs. If that one can't be opened, the
    /// chapter alone, and why in `pairError`.
    pub fn chapter(&self, m: &Media, n: usize, pair: Option<(&Media, &str)>, split: bool) -> Result<Value> {
        let book = self.text(m)?;
        let Book::Text(t) = &*book else { bail!("這不是小說") };
        let c = t.chapters.get(n).ok_or_else(|| anyhow!("沒有這一章"))?;
        let range = c.start..c.start + c.len;
        let side = |t: &TextBook, r: std::ops::Range<usize>| -> Vec<Value> { r.map(|i| json!([i, t.blocks[i].json()])).collect() };
        let mut pair_error = None;
        let pair = pair.and_then(|(pm, pins)| self.text(pm).map_err(|e| pair_error = Some(e.to_string())).ok().map(|o| (pm, pins, o)));
        if let Some((pm, pins, other)) = pair {
            let Book::Text(o) = &*other else { bail!("這不是小說") };
            let rows = self.rows(m, t, pm, o, pins);
            // Rows that start in this chapter.
            let mut out = vec![];
            for (at, r) in placed(&rows) {
                if range.contains(&at) || (range.is_empty() && at == range.start) {
                    out.push(json!({ "a": side(t, r.a.clone()), "b": side(o, r.b.clone()) }));
                }
            }
            return Ok(json!({ "start": c.start, "len": c.len, "rows": out }));
        }
        if split && t.mixed {
            let rows: Vec<Value> = align::split_mixed(&t.blocks[range.clone()])
                .into_iter()
                .map(|(a, b)| {
                    let side = |v: Vec<usize>| v.into_iter().map(|i| json!([i + c.start, t.blocks[i + c.start].json()])).collect::<Vec<_>>();
                    json!({ "a": side(a), "b": side(b) })
                })
                .collect();
            return Ok(json!({ "start": c.start, "len": c.len, "rows": rows }));
        }
        let mut out = json!({ "start": c.start, "len": c.len, "blocks": side(t, range) });
        if let Some(e) = pair_error {
            out["pairError"] = json!(e);
        }
        Ok(out)
    }

    /// Search in the other version. `block` and `chapter` say where that is in `m`, `pair` which paragraph it is.
    pub fn search_pair(&self, m: &Media, q: &str, limit: usize, (pm, pins): (&Media, &str)) -> Result<Vec<Value>> {
        let (book, other) = (self.text(m)?, self.text(pm)?);
        let (Book::Text(t), Book::Text(o)) = (&*book, &*other) else { bail!("這不是小說") };
        let mut hits = o.search(q, limit);
        if hits.is_empty() {
            return Ok(hits);
        }
        let rows = self.rows(m, t, pm, o, pins);
        let mut at = vec![0; o.blocks.len()];
        for (n, r) in placed(&rows) {
            at[r.b.clone()].fill(n);
        }
        for h in &mut hits {
            let i = h["block"].as_u64().unwrap_or(0) as usize;
            h["pair"] = json!(i);
            h["block"] = json!(at[i]);
            h["chapter"] = json!(t.chapter_of(at[i]));
        }
        Ok(hits)
    }

    /// Bytes used by thumbnails and unpacked archives.
    pub fn cache_size(&self) -> u64 {
        walkdir::WalkDir::new(&self.cache).into_iter().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
    }
    pub fn clear_cache(&self) {
        lock(&self.books).clear();
        for d in ["thumbs", "unpacked"] {
            let _ = std::fs::remove_dir_all(self.cache.join(d));
        }
    }
}

/// Rows with the paragraph of the main version they stand at; translated lines without a partner go with what
/// precedes them.
fn placed(rows: &[Row]) -> impl Iterator<Item = (usize, &Row)> {
    let mut last = 0;
    rows.iter().map(move |r| {
        let at = if r.a.is_empty() { last } else { r.a.start };
        last = if r.a.is_empty() { last } else { r.a.end - 1 };
        (at, r)
    })
}

/// What the library adds to an opened book.
#[derive(Default)]
pub struct Extra {
    pub prefs: Value,
    pub bookmarks: Vec<Bookmark>,
    /// Other local language versions of the same volume.
    pub versions: Vec<Value>,
    /// Official pages saved for it.
    pub links: Vec<Value>,
}

/// Reader methods that need files. The library is locked only for the short moments it is asked something.
/// `None`: not one of them.
pub fn dispatch(shelf: &Shelf, store: WithStore, method: &str, a: &Value) -> Option<Result<Value>> {
    let media = |k: &str| -> Result<Media> {
        let id: i64 = arg(a, k)?;
        ask(store, |s| s.get_media(id))
    };
    // The other version named by `pairId`, with the pairs set by hand.
    let pair = |m: &Media| -> Result<Option<(Media, String)>> {
        if opt::<i64>(a, "pairId")?.is_none_or(|id| id == m.id) {
            return Ok(None);
        }
        let p = media("pairId")?;
        if p.episode_id != m.episode_id || p.episode_id.is_none() {
            bail!("兩個檔案不是同一卷");
        }
        let pins = ask(store, |s| s.pins_between(m, &p))?;
        Ok(Some((p, pins)))
    };
    let r = || -> Result<Value> {
        match method {
            "read.open" => {
                let id: i64 = arg(a, "mediaId")?;
                let (ctx, extra) = ask(store, |s| {
                    let c = s.play_context(id)?;
                    let e = s.reading_extra(&c)?;
                    Ok((c, e))
                })?;
                shelf.open(ctx, extra)
            }
            "read.chapter" => {
                let m = media("mediaId")?;
                let n: usize = arg(a, "chapter")?;
                match pair(&m)? {
                    Some((p, pins)) => shelf.chapter(&m, n, Some((&p, &pins)), false),
                    None => shelf.chapter(&m, n, None, opt::<bool>(a, "split")?.unwrap_or(false)),
                }
            }
            "read.search" => {
                let m = media("mediaId")?;
                let q: String = arg(a, "q")?;
                if let Some((p, pins)) = pair(&m)? {
                    return v(shelf.search_pair(&m, &q, 200, (&p, &pins))?);
                }
                match &*shelf.text(&m)? {
                    Book::Text(t) => v(t.search(&q, 200)),
                    _ => bail!("這不是小說"),
                }
            }
            _ => bail!("?"),
        }
    };
    matches!(method, "read.open" | "read.chapter" | "read.search").then(r)
}

/// Locks the library, runs the function once and lets go of it again.
pub type WithStore<'a> = &'a dyn Fn(&mut dyn FnMut(&Store));

pub(crate) fn ask<T>(with: WithStore, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
    let mut f = Some(f);
    let mut out = None;
    with(&mut |s| out = f.take().map(|f| f(s)));
    out.unwrap_or_else(|| Err(anyhow!("作品庫沒有回應")))
}

/// "/thumb/<uid>/<n>" and "/read/<id>/page/<n>" → (small, uid or id, n).
pub fn picture_path(path: &str) -> Option<(bool, &str, usize)> {
    let p: Vec<&str> = path.split('/').collect();
    match p.as_slice() {
        ["", "thumb", uid, n] => Some((true, uid, n.parse().ok()?)),
        ["", "read", id, "page", n] => Some((false, id, n.parse().ok()?)),
        _ => None,
    }
}

impl Store {
    pub fn media_by_uid(&self, uid: &str) -> Result<Media> {
        let id = self.conn.query_row("SELECT id FROM media WHERE uid=?1", [uid], |r| r.get(0)).optional()?.ok_or_else(|| anyhow!("找不到檔案"))?;
        self.get_media(id)
    }

    pub fn set_media_lang(&self, id: i64, lang: &str) -> Result<()> {
        self.conn.execute("UPDATE media SET lang=?2 WHERE id=?1", params![id, lang])?;
        Ok(())
    }

    fn pins(&self, media_id: i64) -> Result<Pins> {
        let s: String = self.conn.query_row("SELECT align FROM media WHERE id=?1", [media_id], |r| r.get(0))?;
        Ok(serde_json::from_str(&s).unwrap_or_default())
    }

    /// Pins between two versions, as (paragraph of `main`, paragraph of `pair`). They are stored once, on
    /// either of the two, and turned round when read from the other side.
    fn pins_between(&self, main: &Media, pair: &Media) -> Result<String> {
        let mut pins = self.pins(pair.id)?.of(&main.uid).to_vec();
        if pins.is_empty() {
            pins = self.pins(main.id)?.of(&pair.uid).iter().map(|&(a, b)| (b, a)).collect();
        }
        if pins.is_empty() {
            return Ok(String::new());
        }
        Ok(serde_json::to_string(&Pins { pins, ..Default::default() })?)
    }

    /// Replace the pins that `on` keeps for the version `with`; those for other versions stay.
    fn put_pins(&self, on: i64, with: &str, pins: Vec<(usize, usize)>) -> Result<()> {
        let mut p = self.pins(on)?;
        p.put(with, pins);
        let text = if p.pins.is_empty() { String::new() } else { serde_json::to_string(&p)? };
        self.conn.execute("UPDATE media SET align=?2 WHERE id=?1", params![on, text])?;
        Ok(())
    }

    fn reading_extra(&self, c: &PlayContext) -> Result<Extra> {
        let mut e = Extra { prefs: json!({}), bookmarks: self.bookmarks(c.media.id)?, ..Default::default() };
        if let Some(w) = &c.work {
            e.prefs = self.get_work(w.id)?.reader;
        }
        if let Some(ep) = &c.episode {
            for m in self.episode_media(ep.id)? {
                if m.source == "local" && m.format == "text" && !m.missing {
                    e.versions.push(json!({ "id": m.id, "lang": m.lang, "title": m.title, "pinned": !self.pins(m.id)?.pins.is_empty() }));
                } else if m.source == links::SOURCE {
                    e.links.push(json!({ "id": m.id, "url": m.uri, "site": links::site(&m.uri) }));
                }
            }
        }
        Ok(e)
    }

    pub fn set_reader_prefs(&self, work_id: i64, patch: &Value) -> Result<Value> {
        let mut cur = self.get_work(work_id)?.reader;
        if !cur.is_object() {
            cur = json!({});
        }
        for (k, v) in patch.as_object().ok_or_else(|| anyhow!("參數 prefs 錯誤"))? {
            let ok = match k.as_str() {
                "mode" => ["auto", "single", "double", "scroll"].contains(&v.as_str().unwrap_or("")),
                "dir" => ["rtl", "ltr"].contains(&v.as_str().unwrap_or("")),
                "coverAlone" | "vertical" => v.is_boolean(),
                "bilingual" => ["side", "stack", "tap", "a", "b"].contains(&v.as_str().unwrap_or("")),
                _ => false,
            };
            if v.is_null() {
                cur.as_object_mut().unwrap().remove(k);
            } else if ok {
                cur[k] = v.clone();
            } else {
                bail!("參數 {k} 錯誤");
            }
        }
        let text = if cur.as_object().is_some_and(|o| o.is_empty()) { String::new() } else { cur.to_string() };
        self.conn.execute("UPDATE works SET reader=?2 WHERE id=?1", params![work_id, text])?;
        Ok(cur)
    }

    pub fn bookmarks(&self, media_id: i64) -> Result<Vec<Bookmark>> {
        let mut st = self.conn.prepare("SELECT id, media_id, position, label, created_at FROM bookmarks WHERE media_id=?1 ORDER BY position, id")?;
        let rows = st.query_map([media_id], |r| Ok(Bookmark { id: r.get(0)?, media_id: r.get(1)?, position: r.get(2)?, label: r.get(3)?, created_at: r.get(4)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Add a bookmark, or take it away if there is one at this very place.
    pub fn toggle_bookmark(&self, media_id: i64, position: f64, label: &str) -> Result<Vec<Bookmark>> {
        if !position.is_finite() || position < 0.0 {
            bail!("參數 position 錯誤");
        }
        if self.conn.execute("DELETE FROM bookmarks WHERE media_id=?1 AND position=?2", params![media_id, position])? == 0 {
            let label: String = label.trim().chars().take(80).collect();
            self.conn.execute("INSERT INTO bookmarks (media_id, position, label, created_at) VALUES (?1, ?2, ?3, ?4)", params![media_id, position, label, now()])?;
        }
        self.bookmarks(media_id)
    }

    /// Say that paragraph `a` of `main` is paragraph `b` of `translation`; everything between such pairs is
    /// matched again automatically.
    pub fn add_pin(&self, main: i64, translation: i64, a: usize, b: usize) -> Result<()> {
        let (m, t) = (self.get_media(main)?, self.get_media(translation)?);
        if m.id == t.id || m.episode_id != t.episode_id || m.episode_id.is_none() {
            bail!("兩個檔案不是同一卷");
        }
        let (own, other) = (self.pins(t.id)?, self.pins(m.id)?);
        let turned = !other.of(&t.uid).is_empty();
        let (on, with, old, a, b) = if turned { (m.id, &t.uid, other.of(&t.uid), b, a) } else { (t.id, &m.uid, own.of(&m.uid), a, b) };
        let mut p = Pins { pins: old.to_vec(), ..Default::default() };
        p.add(a, b);
        self.put_pins(on, with, p.pins)
    }

    /// Forget the hand-made pairs between two versions.
    pub fn clear_pins(&self, main: i64, translation: i64) -> Result<()> {
        let (m, t) = (self.get_media(main)?, self.get_media(translation)?);
        self.put_pins(m.id, &t.uid, vec![])?;
        self.put_pins(t.id, &m.uid, vec![])
    }

    /// Put a file (or folder) into the library as a reading format, or find it there.
    pub fn reading_media(&self, path: &Path, format: &str) -> Result<Media> {
        let uri = path.to_string_lossy().to_string();
        let title = if path.is_dir() { path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { crate::library::file_name(&uri) };
        let m = self.get_or_create_media("local", &uri, &title)?;
        if m.format != format {
            self.conn.execute("UPDATE media SET format=?2 WHERE id=?1", params![m.id, format])?;
        }
        self.get_media(m.id)
    }

    /// Make a file another language version of a volume. If the scanner filed it as a work of its own, that
    /// work's title becomes an alternative title here (so later volumes find their way), and what is empty
    /// after the move goes.
    pub fn add_version(&self, episode_id: i64, media_id: i64) -> Result<()> {
        let old = self.get_media(media_id)?;
        if old.episode_id == Some(episode_id) {
            return Ok(());
        }
        let work_of = |ep: i64| -> Result<i64> { Ok(self.conn.query_row("SELECT s.work_id FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE e.id=?1", [ep], |r| r.get(0))?) };
        let target = work_of(episode_id)?;
        self.conn.execute("UPDATE media SET hidden=0, align='' WHERE id=?1", [media_id])?;
        self.attach_media(media_id, Some(episode_id))?;
        let Some(ep) = old.episode_id else { return Ok(()) };
        let source = work_of(ep)?;
        if source != target {
            let (from, mut into) = (self.get_work(source)?, self.get_work(target)?);
            if !into.title_alt.contains(&from.title) && into.title != from.title {
                into.title_alt.push(from.title.clone());
                self.update_work(target, &crate::model::WorkPatch { title_alt: Some(into.title_alt), ..Default::default() })?;
            }
        }
        let empty: bool = self.conn.query_row(
            "SELECT NOT EXISTS (SELECT 1 FROM media WHERE episode_id=?1) AND NOT EXISTS (SELECT 1 FROM comments WHERE target_type='episode' AND target_id=?1)
               AND NOT EXISTS (SELECT 1 FROM ratings WHERE target_type='episode' AND target_id=?1)",
            [ep],
            |r| r.get(0),
        )?;
        if empty {
            self.delete_episode(ep)?;
            let bare: bool = self.conn.query_row(
                "SELECT NOT EXISTS (SELECT 1 FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE s.work_id=?1)
                   AND NOT EXISTS (SELECT 1 FROM comments WHERE target_type='work' AND target_id=?1)
                   AND NOT EXISTS (SELECT 1 FROM ratings WHERE target_type='work' AND target_id=?1)
                   AND NOT EXISTS (SELECT 1 FROM relations WHERE from_work=?1 OR to_work=?1)
                   AND NOT EXISTS (SELECT 1 FROM doujin_origins WHERE work_id=?1 OR origin_work_id=?1)",
                [source],
                |r| r.get(0),
            )?;
            if bare && source != target {
                self.delete_work(source)?;
            }
        }
        Ok(())
    }

    /// The same change for many works at once (sorting illustrations).
    pub fn bulk(&self, ids: &[i64], a: &Value) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let tag = opt::<String>(a, "addTag")?.filter(|t| !t.trim().is_empty()).map(|t| self.create_tag(&t, "", "")).transpose()?;
        let creator = match opt::<String>(a, "creator")?.filter(|t| !t.trim().is_empty()) {
            Some(n) => Some((self.find_or_create_creator(&n, "person")?, opt::<String>(a, "role")?.unwrap_or("artist".into()))),
            None => None,
        };
        let status = opt::<String>(a, "watchStatus")?;
        if status.as_deref().is_some_and(|s| !crate::model::WATCH_STATUSES.contains(&s)) {
            bail!("未知的觀看狀態");
        }
        let origin = a.get("origin").filter(|o| !o.is_null()).cloned();
        for &id in ids {
            if let Some(t) = &tag {
                tx.execute("INSERT OR IGNORE INTO work_tags (work_id, tag_id) VALUES (?1, ?2)", params![id, t.id])?;
            }
            if let Some((c, role)) = &creator {
                tx.execute("INSERT OR IGNORE INTO work_creators (work_id, creator_id, role) VALUES (?1, ?2, ?3)", params![id, c.id, role])?;
            }
            if let Some(s) = &status {
                tx.execute("UPDATE works SET watch_status=?2 WHERE id=?1", params![id, s])?;
            }
            if let Some(o) = &origin {
                self.put_origin(id, opt(o, "originId")?, opt(o, "universeId")?, &opt::<String>(o, "name")?.unwrap_or_default())?;
            }
        }
        tx.commit()?;
        if opt::<bool>(a, "delete")?.unwrap_or(false) {
            for &id in ids {
                self.delete_work(id)?;
            }
        }
        Ok(ids.len())
    }
}

/// Reader methods that only need the library. `None`: not one of them.
pub(crate) fn library(s: &Store, method: &str, a: &Value) -> Option<Result<Value>> {
    let r = || -> Result<Value> {
        match method {
            "read.save" => v(s.save_reading(arg(a, "mediaId")?, arg(a, "position")?, arg(a, "total")?, opt::<bool>(a, "finished")?.unwrap_or(false))?),
            "read.prefs" => s.set_reader_prefs(arg(a, "workId")?, &a["prefs"]),
            "bookmarks.toggle" => v(s.toggle_bookmark(arg(a, "mediaId")?, arg(a, "position")?, &opt::<String>(a, "label")?.unwrap_or_default())?),
            "read.pin" => {
                s.add_pin(arg(a, "mediaId")?, arg(a, "pairId")?, arg(a, "a")?, arg(a, "b")?)?;
                Ok(Value::Null)
            }
            "read.clearPins" => {
                s.clear_pins(arg(a, "mediaId")?, arg(a, "pairId")?)?;
                Ok(Value::Null)
            }
            "works.bulk" => v(s.bulk(&arg::<Vec<i64>>(a, "ids")?, a)?),
            "links.add" => links::add(s, a),
            "media.lang" => {
                s.set_media_lang(arg(a, "id")?, &arg::<String>(a, "lang")?)?;
                Ok(Value::Null)
            }
            "media.unhide" => v(s.conn.execute("UPDATE media SET hidden=0 WHERE hidden=1 AND source='local' AND episode_id IS NULL", [])?),
            _ => Ok(Value::Null),
        }
    };
    matches!(method, "read.save" | "read.prefs" | "bookmarks.toggle" | "read.pin" | "read.clearPins" | "works.bulk" | "links.add" | "media.lang" | "media.unhide").then(r)
}
