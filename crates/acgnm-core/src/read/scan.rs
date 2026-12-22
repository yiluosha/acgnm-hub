//! Files comics, novels and illustrations from folders into the library, by their names and what is inside.
//!
//! Comics: an archive or a folder of images is one volume or chapter. Novels: one epub/txt/html each; the
//! Japanese and the Chinese file of the same volume end up as two versions of one volume. Illustrations:
//! every picture (or Pixiv post) is a work of its own, or every folder is.

use super::names::{self, natural_cmp, BookName};
use super::pages::{self, is_archive, is_image};
use super::{ask, epub, links, text, WithStore};
use crate::library::{episode_label, Store};
use crate::model::Work;
use crate::parse::title_key;
use crate::scan::{skip_entry, NewEpisode, Reach, ScanOptions, ScanReport};
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ReadFolder {
    pub path: PathBuf,
    /// comic | novel | illustration
    pub kind: String,
    /// Illustrations: "image" (each picture is a work) or "folder" (each folder is).
    pub group: String,
    /// Illustrations: what a subfolder's name is: "artist", "tag" or "" (nothing).
    pub sub: String,
}

struct Known {
    id: i64,
    missing: bool,
    filed: bool,
    hidden: bool,
    /// The number of the volume it is filed as.
    volume: Option<f64>,
}

/// One volume, chapter, book or picture found on disk.
struct Unit {
    path: PathBuf,
    /// Folder names between the root and it.
    dirs: Vec<String>,
}

/// Scan with the library at hand all the time.
pub fn scan_reading(store: &Store, folders: &[ReadFolder], opt: &ScanOptions) -> Result<ScanReport> {
    scan_reading_with(&|f| f(store), folders, opt)
}

/// Files are looked into without holding the library; new ones are filed some dozens at a time, so the
/// app stays usable during a first import of thousands of books.
pub fn scan_reading_with(store: WithStore, folders: &[ReadFolder], opt: &ScanOptions) -> Result<ScanReport> {
    let started = std::time::Instant::now();
    let mut rep = ScanReport::default();
    let known: HashMap<String, Known> = ask(store, |s| {
        let mut st = s.conn.prepare("SELECT m.uri, m.id, m.missing, m.episode_id IS NOT NULL, m.hidden, CASE WHEN s.kind='volume' THEN e.number END FROM media m LEFT JOIN episodes e ON e.id=m.episode_id LEFT JOIN seasons s ON s.id=e.season_id WHERE m.source='local' AND m.format<>''")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, Known { id: r.get(1)?, missing: r.get(2)?, filed: r.get(3)?, hidden: r.get(4)?, volume: r.get(5)? })))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut back: Vec<i64> = vec![];
    let mut reach = Reach::default();
    for f in folders {
        if !reach.open(&f.path, &mut rep.errors) {
            continue;
        }
        let units = find(f, &mut reach, &mut rep.errors);
        // Whether the files next to each other are parts of one work: most of them carry a number.
        let mut parts: HashMap<PathBuf, (usize, usize)> = HashMap::new();
        // Folders that are one novel's: a book in them carries the folder's name, so the ones that don't
        // are the same novel in another language.
        let mut own: HashSet<PathBuf> = HashSet::new();
        if f.kind != "illustration" {
            for u in &units {
                let dir = u.path.parent().unwrap_or(&f.path).to_path_buf();
                let e = parts.entry(dir.clone()).or_default();
                e.0 += names::parse(&stem(&u.path), true).leading_number().numbered() as usize;
                e.1 += 1;
                if let Some(d) = u.dirs.last().filter(|_| f.kind == "novel") {
                    let key = title_key(&names::parse(d, false).title);
                    if !key.is_empty() && key == title_key(&names::parse(&stem(&u.path), true).title) {
                        own.insert(dir);
                    }
                }
            }
        }
        let numbering = if f.kind == "illustration" { Numbering::default() } else { Numbering::of(f, &units, &parts, &known) };
        let mut fresh: Vec<Unit> = vec![];
        for u in units {
            rep.scanned += 1;
            let uri = u.path.to_string_lossy().to_string();
            let k = known.get(&uri);
            if !seen.insert(uri) {
                continue;
            }
            if let Some(k) = k {
                if k.missing {
                    back.push(k.id);
                }
                if k.filed || k.hidden {
                    continue;
                }
            }
            fresh.push(u);
        }
        for batch in fresh.chunks(32) {
            let looked: Vec<Result<Inside>> = batch.iter().map(|u| if f.kind == "illustration" { Ok(Inside::default()) } else { look_inside(&f.kind, &u.path) }).collect();
            let r = ask(store, |s| {
                let tx = s.conn.unchecked_transaction()?;
                let mut r = ScanReport::default();
                for (u, inside) in batch.iter().zip(looked) {
                    let dir = u.path.parent().unwrap_or(&f.path);
                    let series = is_series(&parts, dir);
                    let done = inside.and_then(|i| if f.kind == "illustration" { file_picture(s, f, u) } else { file_book(s, f, u, i, series, own.contains(dir), &numbering, opt) });
                    match done {
                        Ok((created, ne)) => {
                            r.added += 1;
                            r.new_works.extend(created);
                            r.new_episodes.extend(ne);
                        }
                        Err(e) => r.errors.push(format!("{}：{e}", u.path.display())),
                    }
                }
                tx.commit()?;
                Ok(r)
            })?;
            rep.merge(r);
        }
    }
    reach.settle(known.keys(), &mut rep.errors);
    let away: Vec<&Known> = known
        .iter()
        .filter(|(uri, k)| (!k.missing || opt.clean_missing) && !seen.contains(*uri) && reach.gone(uri))
        .map(|(_, k)| k)
        .collect();
    let gone: Vec<i64> = away.iter().filter(|k| !k.missing).map(|k| k.id).collect();
    (rep.restored, rep.missing) = (back.len(), gone.len());
    rep.cleaned = ask(store, |s| {
        let tx = s.conn.unchecked_transaction()?;
        for (ids, missing) in [(&back, 0), (&gone, 1)] {
            for id in ids {
                s.conn.execute("UPDATE media SET missing=?2 WHERE id=?1", [*id, missing])?;
            }
        }
        let touched: HashSet<i64> = rep.new_episodes.iter().map(|n| n.work_id).collect();
        for w in touched {
            s.refresh_auto_status(w)?;
        }
        tx.commit()?;
        Ok(if opt.clean_missing && !gone.is_empty() { s.clean_media(&away.iter().map(|k| k.id).collect::<Vec<_>>())?.1 } else { 0 })
    })?;
    rep.millis = started.elapsed().as_millis();
    Ok(rep)
}

/// What a file says about itself.
#[derive(Default)]
struct Inside {
    meta: Option<text::TextBook>,
    info: Option<epub::ComicInfo>,
    lang: Option<&'static str>,
}

fn look_inside(kind: &str, path: &Path) -> Result<Inside> {
    let e = pages::ext(path);
    Ok(Inside {
        meta: if e == "epub" { Some(epub::metadata(path)?) } else { None },
        info: if kind == "comic" && pages::ZIP_EXTS.contains(&e.as_str()) { epub::comic_info(path) } else { None },
        lang: if kind == "novel" { sample_lang(path) } else { None },
    })
}

fn stem(p: &Path) -> String {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let e = pages::ext(p);
    let known = is_archive(&e) || text::TEXT_EXTS.contains(&e.as_str()) || pages::IMAGE_EXTS.contains(&e.as_str());
    // A folder "Vol.1" has no extension, whatever Path thinks.
    if known && name.len() > e.len() + 1 { name[..name.len() - e.len() - 1].to_string() } else { name }
}

/// "cover.jpg" and friends beside the volumes don't make their folder a volume.
fn is_side_image(name: &str) -> bool {
    let n = name.to_lowercase();
    ["cover", "folder", "poster", "thumb", "封面"].iter().any(|w| n.starts_with(w))
}

fn find(f: &ReadFolder, reach: &mut Reach, errors: &mut Vec<String>) -> Vec<Unit> {
    let mut out: Vec<Unit> = vec![];
    // Folder → images directly in it, for everything where a folder counts as one thing.
    let mut picture_dirs: HashMap<PathBuf, (usize, usize)> = HashMap::new();
    let by_folder = f.kind == "comic" || (f.kind == "illustration" && f.group == "folder");
    let mut sets: HashMap<(PathBuf, u64), (u32, PathBuf)> = HashMap::new();
    let walker = walkdir::WalkDir::new(&f.path).follow_links(true).into_iter().filter_entry(|e| {
        let name = e.file_name().to_string_lossy();
        // "page_files": what browsers save beside an .html
        e.depth() == 0 || (!skip_entry(e) && name != "__MACOSX" && !(e.file_type().is_dir() && f.kind == "novel" && name.ends_with("_files")))
    });
    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                reach.fail(&f.path, e, errors);
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path().to_path_buf();
        let name = entry.file_name().to_string_lossy().to_string();
        let e = pages::ext(&path);
        let unit = |path: PathBuf| Unit { dirs: dirs_of(&f.path, &path), path };
        match f.kind.as_str() {
            "novel" if text::TEXT_EXTS.contains(&e.as_str()) => out.push(unit(path)),
            "comic" if is_archive(&e) => out.push(unit(path)),
            _ if by_folder && is_image(&name) => {
                let c = picture_dirs.entry(path.parent().unwrap_or(&f.path).to_path_buf()).or_default();
                c.0 += 1;
                c.1 += is_side_image(&name) as usize;
            }
            "illustration" if is_image(&name) => match pages::pixiv_name(&name) {
                Some((id, n)) => {
                    let slot = sets.entry((path.parent().unwrap_or(&f.path).to_path_buf(), id)).or_insert((n, path.clone()));
                    if (n, &path) < (slot.0, &slot.1) {
                        *slot = (n, path);
                    }
                }
                None => out.push(unit(path)),
            },
            // An archive among illustrations is an album.
            "illustration" if is_archive(&e) => out.push(unit(path)),
            _ => {}
        }
    }
    out.extend(sets.into_values().map(|(_, path)| Unit { dirs: dirs_of(&f.path, &path), path }));
    out.extend(picture_dirs.into_iter().filter(|(_, (all, side))| all > side || *all > 2).map(|(path, _)| Unit { dirs: dirs_of(&f.path, &path), path }));
    // Volume 1 before volume 2, so the first one gives the work its cover.
    out.sort_by(|a, b| natural_cmp(&a.path.to_string_lossy(), &b.path.to_string_lossy()));
    out
}

fn dirs_of(root: &Path, path: &Path) -> Vec<String> {
    path.strip_prefix(root).ok().and_then(|p| p.parent()).map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

/// Whether most of the files directly in `dir` carry a number.
fn is_series(parts: &HashMap<PathBuf, (usize, usize)>, dir: &Path) -> bool {
    parts.get(dir).is_some_and(|(n, all)| n * 2 >= *all)
}

/// How the books of one folder count, which no single name tells.
#[derive(Default)]
struct Numbering {
    /// Folders of one volume with several numbered files: "第一卷/01.txt", "02.txt" are its chapters.
    chapters: HashSet<PathBuf>,
    /// Works whose chapters start again in every volume, by folder and file title.
    restarts: HashSet<(String, String)>,
    /// Folders of one volume whose files the library has as volumes, from before they were read as chapters.
    kept: HashSet<PathBuf>,
    /// The volume each file belongs to.
    volumes: HashMap<String, f64>,
}

impl Numbering {
    fn of(f: &ReadFolder, units: &[Unit], parts: &HashMap<PathBuf, (usize, usize)>, known: &HashMap<String, Known>) -> Numbering {
        let mut out = Numbering::default();
        let read: Vec<(BookName, Vec<BookName>)> = units.iter().map(|u| (names::parse(&stem(&u.path), true), folders_of(u))).collect();
        let mut bare: HashMap<&Path, HashSet<u64>> = HashMap::new();
        for (u, (name, _)) in units.iter().zip(&read).filter(|(_, (n, _))| n.bare) {
            bare.entry(u.path.parent().unwrap_or(&f.path)).or_default().extend(name.volume.map(f64::to_bits));
        }
        out.chapters = bare.into_iter().filter(|(_, n)| n.len() > 1).map(|(d, _)| d.to_path_buf()).collect();
        out.kept = Numbering::kept(f, units, &read, known);
        let hundredths = |n: f64| (n * 100.0).round() as i64;
        let mut chapters: HashMap<(String, String), BTreeMap<i64, BTreeSet<i64>>> = HashMap::new();
        for (u, (name, folders)) in units.iter().zip(read) {
            let name = if is_series(parts, u.path.parent().unwrap_or(&f.path)) { name.leading_number() } else { name };
            let key = Numbering::key(&name, &folders);
            let (name, volume) = out.apply(u, name, &folders);
            let Some(v) = volume else { continue };
            out.volumes.insert(u.path.to_string_lossy().into_owned(), v);
            if let Some(c) = name.chapter {
                chapters.entry(key).or_default().entry(hundredths(v)).or_default().insert(hundredths(c));
            }
        }
        out.restarts = chapters.into_iter().filter(|(_, v)| restart(v)).map(|(key, _)| key).collect();
        out
    }
    /// One volume only: with several, their files were mixed up, and new ones shouldn't be.
    fn kept(f: &ReadFolder, units: &[Unit], read: &[(BookName, Vec<BookName>)], known: &HashMap<String, Known>) -> HashSet<PathBuf> {
        type Dirs = HashMap<PathBuf, bool>;
        let mut works: HashMap<(String, String), (HashSet<u64>, Dirs)> = HashMap::new();
        for (u, (name, folders)) in units.iter().zip(read).filter(|(_, (n, _))| n.bare) {
            let filed = known.get(&*u.path.to_string_lossy()).and_then(|k| k.volume);
            if let (Some(n), Some(v)) = (filed, folders.iter().find_map(|b| b.volume)) {
                let w = works.entry(Numbering::key(name, folders)).or_default();
                w.0.insert(v.to_bits());
                *w.1.entry(u.path.parent().unwrap_or(&f.path).to_path_buf()).or_default() |= Some(n) == name.volume && n != v;
            }
        }
        works.into_values().filter(|(volumes, _)| volumes.len() == 1).flat_map(|(_, dirs)| dirs).filter(|(_, as_volumes)| *as_volumes).map(|(d, _)| d).collect()
    }
    fn key(name: &BookName, folders: &[BookName]) -> (String, String) {
        (folders.iter().find(|b| !b.says_nothing()).map(|b| title_key(&b.title)).unwrap_or_default(), title_key(&name.title))
    }
    /// The name as the folder it is in reads it, and the volume it belongs to.
    fn apply(&self, u: &Unit, mut name: BookName, folders: &[BookName]) -> (BookName, Option<f64>) {
        // Up to the work's own folder; what is above holds several works.
        let own = folders.iter().position(|b| !b.says_nothing()).map_or(folders.len(), |i| i + 1);
        let at = folders[..own].iter().position(|b| b.volume.is_some());
        let folder = at.and_then(|i| folders[i].volume);
        let dir = u.path.parent();
        // "JOJO 第三部/01.cbz" is a volume of that part, not a chapter.
        if name.bare && !dir.is_some_and(|d| self.kept.contains(d)) && at.is_some_and(|i| !names::is_arc(&u.dirs[u.dirs.len() - 1 - i])) {
            // A single "01" in "第二卷" is all of that volume.
            let whole = name.volume == folder || name.volume == Some(1.0);
            if !whole || dir.is_some_and(|d| self.chapters.contains(d)) {
                name.chapter = name.volume.take();
            } else {
                name.volume = folder;
            }
        }
        let volume = name.volume.or(folder);
        (name, volume)
    }
}

/// Whether chapters start again in some volume. `volumes`: the chapters of each. One chapter in two volumes that
/// otherwise go on from each other is only labelled in two ways.
fn restart(volumes: &BTreeMap<i64, BTreeSet<i64>>) -> bool {
    volumes.iter().any(|(v, a)| {
        volumes.range(v + 1..).any(|(_, b)| {
            let goes_on = a.first() < b.first() && a.last() == b.first();
            !goes_on && !a.is_disjoint(b)
        })
    })
}

/// Names of the folders a book is in, nearest first.
fn folders_of(u: &Unit) -> Vec<BookName> {
    u.dirs.iter().rev().map(|d| names::folder(d)).collect()
}

type Filed = (Option<i64>, Option<NewEpisode>);

fn file_book(store: &Store, f: &ReadFolder, u: &Unit, inside: Inside, series: bool, own: bool, numbering: &Numbering, opt: &ScanOptions) -> Result<Filed> {
    let kind = f.kind.as_str();
    let format = if kind == "novel" { "text" } else { "pages" };
    let mut name = names::parse(&stem(&u.path), true);
    let folders = folders_of(u);
    // Asked before the title inside the file replaces the one on it.
    let restarts = {
        let n = name.clone();
        numbering.restarts.contains(&Numbering::key(&if series { n.leading_number() } else { n }, &folders))
    };
    let root = names::parse(&f.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), false);
    // The work's own folder: the nearest one whose name says something. The root itself counts only when
    // the file names don't tell which work they are.
    let folder = folders.iter().find(|b| !b.says_nothing());

    // ── what is inside ──
    let mut extra: Vec<String> = vec![];
    let (mut author, mut lang) = (None, None);
    let (mut year, mut summary, mut ltr) = (None, None, None);
    let e = pages::ext(&u.path);
    if let Some(meta) = inside.meta {
        author = Some(meta.author.clone()).filter(|a| !a.is_empty() && !matches!(a.to_lowercase().as_str(), "unknown" | "未知" | "佚名"));
        lang = names::lang_of(&meta.lang).or(names::lang_of(&u.path.to_string_lossy()));
        let named = names::parse(&meta.title, true);
        // A code instead of a name ("B07XYZ1234.epub").
        let code = name.title.len() >= 8 && name.title.bytes().all(|b| b.is_ascii_alphanumeric()) && name.title.bytes().any(|b| b.is_ascii_digit());
        if (name.title.is_empty() && !name.numbered()) || code {
            name = BookName { lang: name.lang, ..named.clone() };
        }
        if name.volume.is_none() && name.chapter.is_none() {
            name.volume = meta.volume.or(named.volume);
        }
        if !meta.series.is_empty() {
            extra.push(meta.series);
        }
        extra.push(named.title);
    } else {
        if let Some(c) = inside.info {
            (author, year, summary, ltr) = (c.author, c.year, c.summary, c.ltr);
            if let Some(s) = c.series {
                if name.title.is_empty() {
                    name.title = s.clone();
                }
                extra.push(s);
            }
            if !name.numbered() {
                name.volume = c.volume;
                name.chapter = c.number.filter(|_| c.volume.is_none());
            }
            if name.part.is_empty() {
                name.part = c.title.filter(|t| title_key(t) != title_key(&name.title)).unwrap_or_default();
            }
        }
    }

    // ── which work ──
    if series && (folder.is_some() || !root.says_nothing()) {
        name = name.leading_number();
    }
    let (mut name, volume) = numbering.apply(u, name, &folders);
    // "作品/日文/…"
    let own = own || folders.first().is_some_and(|b| b.lang.is_some() && b.says_nothing());
    let in_folder = folder.filter(|b| {
        let (a, c) = (title_key(&b.title), title_key(&name.title));
        own || name.title.is_empty() || a.contains(&c) || c.contains(&a) || (series && !name.numbered())
    });
    let title = if let Some(b) = in_folder {
        if series && !name.numbered() && name.part.is_empty() && title_key(&b.title) != title_key(&name.title) {
            name.part = std::mem::take(&mut name.title); // "作品/特別篇.cbz"
        }
        b.title.clone()
    } else if !name.title.is_empty() {
        name.title.clone()
    } else if let Some(b) = folder {
        b.title.clone()
    } else if !root.says_nothing() {
        root.title.clone()
    } else if !name.part.is_empty() {
        std::mem::take(&mut name.part)
    } else {
        stem(&u.path)
    };
    let author = name.author.clone().or_else(|| folders.iter().find_map(|b| b.author.clone())).or_else(|| root.author.clone().filter(|_| title == root.title)).or(author);
    let mut lang = name.lang.or_else(|| folders.iter().find_map(|b| b.lang)).or(lang);
    if format == "text" {
        // Labels are often missing or wrong; the text itself isn't.
        lang = inside.lang.or(lang);
    }

    let mut candidates = vec![title.clone(), name.title.clone()];
    candidates.extend(in_folder.map(|b| b.title.clone()));
    candidates.extend(extra);
    candidates.retain(|c| !c.is_empty() && !names::is_generic(c));
    let found = candidates.iter().find_map(|c| find_work(store, kind, c).transpose()).transpose()?;
    let mut created = None;
    let work = match found {
        Some(w) => store.get_work(w)?,
        None => {
            let w = store.create_work(kind, &title)?;
            if crate::model::WATCH_STATUSES.contains(&opt.new_work_status.as_str()) {
                store.conn.execute("UPDATE works SET watch_status=?2 WHERE id=?1", params![w.id, opt.new_work_status])?;
            }
            store.conn.execute("UPDATE works SET year=?2, synopsis=?3 WHERE id=?1", params![w.id, year, summary.unwrap_or_default()])?;
            if ltr == Some(true) {
                store.set_reader_prefs(w.id, &serde_json::json!({ "dir": "ltr" }))?;
            }
            created = Some(w.id);
            store.get_work(w.id)?
        }
    };
    for c in &candidates {
        store.add_work_key(work.id, c)?;
    }
    if let Some(a) = author {
        // "山田鐘人×アベツカサ", "作者 / 譯者"
        let role = if kind == "comic" { "artist" } else { "original" };
        if store.work_creators(work.id)?.is_empty() {
            for a in a.split(['×', '/', '／', '、', '&', ';']).map(str::trim).filter(|a| !a.is_empty()).take(4) {
                store.add_work_creator(work.id, a, role)?;
            }
        }
    }

    // ── which volume or chapter ──
    let (season_kind, number) = match (name.volume, name.chapter) {
        (_, Some(c)) => ("chapter", Some(c)),
        (Some(v), None) => ("volume", Some(v)),
        _ => ("book", None),
    };
    // Chapter 1 of volume 2 isn't chapter 1 of volume 1: each volume gets a list of its own.
    let own_list = volume.filter(|_| restarts && name.chapter.is_some());
    if let (Some(v), Some(_), None) = (name.volume, name.chapter, own_list) {
        if name.part.is_empty() {
            name.part = volume_title(v);
        }
    }
    let season = season(store, work.id, season_kind, own_list, numbering)?;
    let lang = lang.unwrap_or("");
    let episode = match find_volume(store, season, number, &name.part, lang)? {
        Some(e) => e,
        None => {
            let e = store.add_episode(season, number, &name.part, "main")?;
            if opt.mark_new {
                store.conn.execute("UPDATE episodes SET is_new=1 WHERE id=?1", [e.id])?;
            }
            e.id
        }
    };
    let m = put_media(store, &u.path, format, episode)?;
    store.conn.execute("UPDATE media SET lang=?2 WHERE id=?1", params![m, lang])?;
    if format == "pages" || e == "epub" {
        first_cover(store, &work, m)?;
    }
    let ne = if opt.mark_new && created.is_none() {
        let s = store.get_season(season)?;
        Some(NewEpisode { work_id: work.id, work_title: work.title, label: episode_label(Some(&s), &store.get_episode(episode)?), media_id: m })
    } else {
        None
    };
    Ok((created, ne))
}

/// A work of this kind by any of its names. The anime of the same name is another work.
fn find_work(store: &Store, kind: &str, title: &str) -> Result<Option<i64>> {
    Ok(store.conn.query_row("SELECT k.work_id FROM work_keys k JOIN works w ON w.id=k.work_id WHERE k.key=?1 AND w.kind=?2 ORDER BY w.id LIMIT 1", params![title_key(title), kind], |r| r.get(0)).optional()?)
}

fn volume_title(v: f64) -> String {
    format!("第 {} 卷", crate::library::fmt_num(v))
}
fn volume_order(v: f64) -> i64 {
    2 + v as i64
}
/// Chapters that name no volume, beside lists of single volumes: usually the newest.
const LAST: i64 = 100_000;

/// `volume`: the list of that volume's own chapters.
fn season(store: &Store, work: i64, kind: &str, volume: Option<f64>, numbering: &Numbering) -> Result<i64> {
    if let Some(id) = find_season(store, work, kind, volume)? {
        return Ok(id);
    }
    if volume.is_some() {
        split_by_volume(store, work, kind, numbering)?;
        if let Some(id) = find_season(store, work, kind, volume)? {
            return Ok(id);
        }
    }
    add_season(store, work, kind, volume)
}

fn find_season(store: &Store, work: i64, kind: &str, volume: Option<f64>) -> Result<Option<i64>> {
    let found = "SELECT id FROM seasons WHERE work_id=?1 AND kind=?2 AND (title=?3 OR ?3='' AND title NOT LIKE '第 % 卷') ORDER BY id LIMIT 1";
    Ok(store.conn.query_row(found, params![work, kind, volume.map(volume_title).unwrap_or_default()], |r| r.get(0)).optional()?)
}

fn add_season(store: &Store, work: i64, kind: &str, volume: Option<f64>) -> Result<i64> {
    let volumes: bool = store.conn.query_row("SELECT EXISTS (SELECT 1 FROM seasons WHERE work_id=?1 AND kind=?2 AND title LIKE '第 % 卷')", params![work, kind], |r| r.get(0))?;
    let order = match (kind, volume) {
        ("volume", _) => 0,
        ("book", _) => 1,
        (_, Some(v)) => volume_order(v),
        _ => if volumes { LAST } else { 2 },
    };
    let s = store.add_season(work, None, &volume.map(volume_title).unwrap_or_default(), kind)?;
    store.conn.execute("UPDATE seasons SET sort_order=?2 WHERE id=?1", params![s.id, order])?;
    Ok(s.id)
}

/// The first time chapters turn out to start again in every volume: those filed so far, all in the untitled list,
/// go to the lists of their volumes, so later files and translations find them. An episode that already holds
/// files of several volumes stays where it is.
fn split_by_volume(store: &Store, work: i64, kind: &str, numbering: &Numbering) -> Result<()> {
    let list: Option<i64> = store.conn.query_row("SELECT id FROM seasons WHERE work_id=?1 AND kind=?2 AND title='' ORDER BY id LIMIT 1", params![work, kind], |r| r.get(0)).optional()?;
    let Some(list) = list else { return Ok(()) };
    let (mut single, mut loose, mut mixed) = (vec![], false, false);
    for e in store.episode_views(list)? {
        let mut of: Vec<f64> = e.media.iter().filter_map(|m| numbering.volumes.get(&m.uri).copied()).collect();
        of.sort_by(f64::total_cmp);
        of.dedup();
        match of[..] {
            [] => loose = true,
            [v] => single.push((e.episode, v)),
            _ => mixed = true,
        }
    }
    // Nothing would be left: the list becomes that of its first volume.
    if let Some(first) = single.iter().map(|(_, v)| *v).min_by(f64::total_cmp).filter(|v| !loose && !mixed && !matches!(find_season(store, work, kind, Some(*v)), Ok(Some(_)))) {
        store.conn.execute("UPDATE seasons SET title=?2, sort_order=?3 WHERE id=?1", params![list, volume_title(first), volume_order(first)])?;
    } else if loose && !mixed {
        store.conn.execute("UPDATE seasons SET sort_order=?2 WHERE id=?1", params![list, LAST])?;
    }
    for (e, v) in single {
        let to = match find_season(store, work, kind, Some(v))? {
            Some(id) => id,
            None => add_season(store, work, kind, Some(v))?,
        };
        if to != list && store.find_episode(to, e.number, &e.kind)?.is_none() {
            store.conn.execute("UPDATE episodes SET season_id=?2 WHERE id=?1", [e.id, to])?;
        }
    }
    Ok(())
}

fn find_volume(store: &Store, season: i64, number: Option<f64>, part: &str, lang: &str) -> Result<Option<i64>> {
    if number.is_some() {
        return store.find_episode(season, number, "main");
    }
    // Without a number: the same title, or the other language of the only book there is.
    let eps = store.episode_views(season)?;
    let key = title_key(part);
    if let Some(e) = eps.iter().find(|e| e.episode.number.is_none() && title_key(&e.episode.title) == key && !key.is_empty()) {
        return Ok(Some(e.episode.id));
    }
    let family = |l: &str| l.split('-').next().unwrap_or("").to_string();
    Ok(match eps.as_slice() {
        [e] if !lang.is_empty() && e.media.iter().all(|m| !m.lang.is_empty() && family(&m.lang) != family(lang)) => Some(e.episode.id),
        _ => None,
    })
}

fn put_media(store: &Store, path: &Path, format: &str, episode: i64) -> Result<i64> {
    let m = store.reading_media(path, format)?;
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file());
    let mtime = meta.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    store.conn.execute("UPDATE media SET size=?2, mtime=?3, hidden=0 WHERE id=?1", params![m.id, meta.map(|m| m.len() as i64), mtime])?;
    store.attach_media(m.id, Some(episode))?;
    Ok(m.id)
}

/// The first page of the first volume stands in for a cover until the user picks one.
fn first_cover(store: &Store, w: &Work, media: i64) -> Result<()> {
    if w.cover.is_empty() {
        let uid = store.get_media(media)?.uid;
        store.conn.execute("UPDATE works SET cover=?2 WHERE id=?1", params![w.id, format!("thumb/{uid}/0")])?;
    }
    Ok(())
}

/// Language of a novel from some of its text.
pub fn language(path: &Path) -> Option<&'static str> {
    sample_lang(path)
}

/// The same without reading all of it.
fn sample_lang(path: &Path) -> Option<&'static str> {
    let blocks = if pages::ext(path) == "epub" {
        epub::sample(path).ok()?
    } else {
        use std::io::Read;
        let mut b = vec![];
        std::fs::File::open(path).ok()?.take(300 << 10).read_to_end(&mut b).ok()?;
        // Not in the middle of a character, which would make UTF-8 look like something else.
        if b.len() == 300 << 10 {
            let end = b.iter().rposition(|x| *x == b'\n').map(|i| i + 1).unwrap_or(b.len());
            b.truncate(end);
        }
        let s = text::decode(&b);
        s.lines().map(str::trim).filter(|l| !l.is_empty()).map(text::Block::para).collect()
    };
    Some(text::detect(&blocks).0).filter(|l| !l.is_empty())
}

fn file_picture(store: &Store, f: &ReadFolder, u: &Unit) -> Result<Filed> {
    let file = u.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let id = if u.path.is_dir() { None } else { pages::pixiv_name(&file).map(|x| x.0) };
    // A saved Pixiv link and the picture itself are the same work.
    let linked = match id {
        Some(id) => store.media_by_uri(&links::pixiv_url(id))?.filter(|m| m.episode_id.is_some()),
        None => None,
    };
    if let Some(ep) = linked.and_then(|m| m.episode_id) {
        let m = put_media(store, &u.path, "image", ep)?;
        let w: i64 = store.conn.query_row("SELECT s.work_id FROM episodes e JOIN seasons s ON s.id=e.season_id WHERE e.id=?1", [ep], |r| r.get(0))?;
        first_cover(store, &store.get_work(w)?, m)?;
        return Ok((None, None));
    }
    let base = stem(&u.path);
    let title = match id {
        Some(id) => {
            let before = base.split(&id.to_string()).next().unwrap_or("").trim_matches([' ', '_', '-', '[', '(', '.']).to_string();
            if before.is_empty() { format!("Pixiv {id}") } else { before }
        }
        None => base,
    };
    let w = store.create_work("illustration", &title)?;
    let season = store.add_season(w.id, Some(1), "", "art")?;
    let ep = store.add_episode(season.id, None, "", "main")?;
    let m = put_media(store, &u.path, if is_archive(&pages::ext(&u.path)) { "pages" } else { "image" }, ep.id)?;
    first_cover(store, &w, m)?;
    if let Some(id) = id {
        let l = store.get_or_create_media(links::SOURCE, &links::pixiv_url(id), &format!("Pixiv {id}"))?;
        store.conn.execute("UPDATE media SET format='image' WHERE id=?1", [l.id])?;
        store.attach_media(l.id, Some(ep.id))?;
    }
    if let Some(d) = u.dirs.first().filter(|d| !names::is_generic(d)) {
        match f.sub.as_str() {
            "artist" => {
                store.add_work_creator(w.id, d, "artist")?;
            }
            "tag" => {
                store.add_work_tag(w.id, d)?;
            }
            _ => {}
        }
    }
    Ok((Some(w.id), None))
}
