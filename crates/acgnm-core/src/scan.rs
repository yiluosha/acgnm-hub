//! Library folder scanner: walks folders, parses filenames and files new videos into works/seasons/episodes.

use crate::library::{episode_label, Store};
use crate::parse::{folder_season, is_extras_folder, is_generic_folder, is_video_ext, leading_text, parse_filename, parse_folder_title};
use anyhow::Result;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewEpisode {
    pub work_id: i64,
    pub work_title: String,
    pub label: String,
    pub media_id: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub scanned: usize,
    pub added: usize,
    pub new_works: Vec<i64>,
    pub new_episodes: Vec<NewEpisode>,
    pub missing: usize,
    /// Files that were missing before and are back.
    pub restored: usize,
    pub cleaned: usize,
    pub millis: u128,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Flag created episodes as new (auto-update), not on first import.
    pub mark_new: bool,
    /// Watch status for works the scan creates (e.g. "inbox" / 待整理).
    pub new_work_status: String,
    /// Forget missing files of untouched episodes right away (see `Store::clean_missing`).
    pub clean_missing: bool,
}

impl ScanReport {
    /// Add the result of another scan.
    pub fn merge(&mut self, o: ScanReport) {
        self.scanned += o.scanned;
        self.added += o.added;
        self.new_works.extend(o.new_works);
        self.new_episodes.extend(o.new_episodes);
        self.missing += o.missing;
        self.restored += o.restored;
        self.cleaned += o.cleaned;
        self.millis += o.millis;
        self.errors.extend(o.errors);
    }
}

impl Default for ScanOptions {
    fn default() -> Self {
        ScanOptions { mark_new: false, new_work_status: "inbox".into(), clean_missing: false }
    }
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.') || name.eq_ignore_ascii_case("$RECYCLE.BIN") || name.eq_ignore_ascii_case("System Volume Information")
}

/// Hidden or system entries by name, and on Windows also by the file's hidden/system attribute.
pub(crate) fn skip_entry(e: &walkdir::DirEntry) -> bool {
    if is_hidden(&e.file_name().to_string_lossy()) {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
        if e.metadata().map(|m| m.file_attributes() & HIDDEN_OR_SYSTEM != 0).unwrap_or(false) {
            return true;
        }
    }
    false
}

/// Which parts of the folders could really be looked at. A file counts as deleted only when the folder that
/// held it was there: an unplugged drive or a sleeping NAS says nothing about its files.
#[derive(Default)]
pub(crate) struct Reach {
    roots: Vec<PathBuf>,
    failed: Vec<PathBuf>,
}

impl Reach {
    /// Whether `root` can be walked.
    pub(crate) fn open(&mut self, root: &Path, errors: &mut Vec<String>) -> bool {
        let ok = root.is_dir();
        if ok {
            self.roots.push(root.to_path_buf());
        } else {
            errors.push(format!("資料夾不存在或無法讀取：{}", root.display()));
        }
        ok
    }
    /// Something under `root` couldn't be listed.
    pub(crate) fn fail(&mut self, root: &Path, e: walkdir::Error, errors: &mut Vec<String>) {
        self.failed.push(e.path().unwrap_or(root).to_path_buf());
        errors.push(e.to_string());
    }
    /// Once the walk is over: leave out the roots that went away meanwhile, and the empty ones that had files
    /// before, which is what a mount point looks like while nothing is mounted.
    pub(crate) fn settle<'a>(&mut self, known: impl Iterator<Item = &'a String> + Clone, errors: &mut Vec<String>) {
        self.roots.retain(|r| {
            let there = std::fs::read_dir(r).is_ok_and(|mut d| d.next().is_some());
            if !there && known.clone().any(|uri| Path::new(uri).starts_with(r)) {
                errors.push(format!("資料夾是空的或讀不到，裡面的檔案先不標成已刪除：{}", r.display()));
            }
            there
        });
    }
    pub(crate) fn gone(&self, uri: &str) -> bool {
        let p = Path::new(uri);
        self.roots.iter().any(|r| p.starts_with(r)) && !self.failed.iter().any(|f| p.starts_with(f)) && matches!(p.try_exists(), Ok(false))
    }
}

/// Scan `roots`. `mark_new` flags created episodes as new (used by the auto-update tracker, not by first import).
pub fn scan_folders(store: &Store, roots: &[PathBuf], mark_new: bool) -> Result<ScanReport> {
    scan_with(store, roots, &ScanOptions { mark_new, ..Default::default() })
}

/// What the library already knows about a local file.
struct Known {
    id: i64,
    missing: bool,
    /// In an episode, or removed from the library by the user: nothing to file.
    filed: bool,
}

/// Scan `roots`. Every folder is listed (listing is cheap), but a file the library already knows is
/// recognised from one in-memory lookup and never parsed or queried again, so a rescan costs about as
/// much as a directory listing. New files are found by "not known yet", never by folder timestamps,
/// which Windows/NTFS may update late and network drives may not update at all.
pub fn scan_with(store: &Store, roots: &[PathBuf], opt: &ScanOptions) -> Result<ScanReport> {
    let started = std::time::Instant::now();
    let mut rep = ScanReport::default();
    let mut seen: HashSet<String> = HashSet::new();
    let known: HashMap<String, Known> = {
        let mut st = store.conn.prepare("SELECT id, uri, missing, episode_id IS NOT NULL OR hidden=1 FROM media WHERE source='local' AND format=''")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(1)?, Known { id: r.get(0)?, missing: r.get::<_, i64>(2)? != 0, filed: r.get::<_, i64>(3)? != 0 }))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let tx = store.conn.unchecked_transaction()?;
    let mut reach = Reach::default();
    let mut shelves = HashMap::new();
    for root in roots {
        if !reach.open(root, &mut rep.errors) {
            continue;
        }
        // Files before sub-folders, then by name, so a folder's own releases name the work.
        let walker = walkdir::WalkDir::new(root)
            .follow_links(true)
            .sort_by(|a, b| a.file_type().is_dir().cmp(&b.file_type().is_dir()).then_with(|| a.file_name().cmp(b.file_name())))
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !skip_entry(e));
        for entry in walker {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    reach.fail(root, e, &mut rep.errors);
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
            if !is_video_ext(&ext) {
                continue;
            }
            rep.scanned += 1;
            let uri = path.to_string_lossy().to_string();
            if let Some(k) = known.get(&uri) {
                if k.missing {
                    store.conn.execute("UPDATE media SET missing=0 WHERE id=?1", [k.id])?;
                    rep.restored += 1;
                }
                if k.filed {
                    seen.insert(uri);
                    continue;
                }
                // Known file that was played ad-hoc before: file it now, progress is kept.
            }
            seen.insert(uri);
            match file_one(store, root, path, &mut shelves, opt) {
                Ok(Some((created_work, ne))) => {
                    rep.added += 1;
                    if let Some(w) = created_work {
                        if !rep.new_works.contains(&w) {
                            rep.new_works.push(w);
                        }
                    }
                    if let Some(ne) = ne {
                        rep.new_episodes.push(ne);
                    }
                }
                Ok(None) => {}
                Err(e) => rep.errors.push(format!("{}: {e}", path.display())),
            }
        }
    }
    // Known files under the roots that the walk didn't meet.
    reach.settle(known.keys(), &mut rep.errors);
    let mut gone: Vec<i64> = vec![];
    for (uri, k) in known.iter().filter(|(uri, _)| !seen.contains(*uri)) {
        if (k.missing && !opt.clean_missing) || !reach.gone(uri) {
            continue;
        }
        gone.push(k.id);
        if !k.missing {
            store.conn.execute("UPDATE media SET missing=1 WHERE id=?1", [k.id])?;
            rep.missing += 1;
        }
    }
    // A completed work that just got a new episode goes back to "watching".
    let mut touched: Vec<i64> = rep.new_episodes.iter().map(|n| n.work_id).collect();
    touched.dedup();
    for w in touched {
        store.refresh_auto_status(w)?;
    }
    tx.commit()?;
    if opt.clean_missing && rep.missing > 0 {
        rep.cleaned = store.clean_media(&gone)?.1;
    }
    rep.millis = started.elapsed().as_millis();
    Ok(rep)
}

/// What the scanned folder itself is called, for when it is one show's own folder ("Frieren", "Frieren/Season 1").
fn root_names(root: &Path) -> Vec<String> {
    let mut out = vec![];
    for name in root.ancestors().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()) {
        if is_generic_folder(&name) {
            break;
        }
        let part = folder_season(&name).is_some() || is_extras_folder(&name);
        out.push(name);
        if !part {
            break;
        }
    }
    out
}

/// Whether the files in `dir` that start with their number ("第01話 …") carry the names of shows after it, not of
/// episodes: a show's name comes back with other numbers, or several shows have the same number.
fn holds_shows(dir: &Path) -> bool {
    let files: HashSet<(String, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| Path::new(n).extension().is_some_and(|e| is_video_ext(&e.to_string_lossy())))
        .filter_map(|n| leading_text(&n))
        .collect();
    let mut texts: HashMap<&str, usize> = HashMap::new();
    files.iter().for_each(|(_, t)| *texts.entry(t).or_default() += 1);
    // A few titles do repeat within a show ("總集篇").
    let again = files.iter().filter(|(_, t)| texts[t.as_str()] > 1).count();
    let numbers: HashSet<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    files.len() > 1 && (again * 2 >= files.len() || numbers.len() == 1)
}

type Filed = (Option<i64>, Option<NewEpisode>);

fn file_one(store: &Store, root: &Path, path: &Path, shelves: &mut HashMap<PathBuf, bool>, opt: &ScanOptions) -> Result<Option<Filed>> {
    let mark_new = opt.mark_new;
    let file_name = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    // Parent folder names between root and file, nearest first.
    let rel = path.strip_prefix(root).unwrap_or(path);
    let dirs: Vec<String> = rel
        .parent()
        .map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect())
        .unwrap_or_default();
    let dir = path.parent().unwrap_or(root);
    let shelf = leading_text(&file_name).is_some() && *shelves.entry(dir.to_path_buf()).or_insert_with(|| holds_shows(dir));
    // Folders of a shelf only say the season or that these are extras.
    let useful = |d: &&str| !shelf || folder_season(d).is_some() || is_extras_folder(d);
    let hint: Vec<&str> = dirs.iter().rev().map(|s| s.as_str()).filter(useful).collect();
    let mut parsed = parse_filename(&file_name, &hint);
    // "Frieren/01.mkv" with Frieren itself added: only the folder says which show it is.
    let own = root_names(root);
    let with_root = parse_filename(&file_name, &hint.iter().copied().chain(own.iter().map(|s| s.as_str()).filter(useful)).collect::<Vec<_>>());
    if with_root.title != parsed.title {
        parsed = with_root;
    }
    let top_folder_title = dirs.first().map(|d| parse_folder_title(d)).filter(|t| !t.is_empty());

    let mut candidates: Vec<String> = vec![];
    if !parsed.title.is_empty() {
        candidates.push(parsed.title.clone());
    }
    candidates.extend(parsed.alt_titles.iter().cloned());
    // A folder name only identifies the work when it plausibly names the same thing as the file
    // ("Frieren/" holding "Sousou no Frieren - 01"), never for generic folders like "Movies" or "Downloads".
    if let Some(t) = &top_folder_title {
        let fk = crate::parse::title_key(t);
        let related = candidates.is_empty()
            || candidates.iter().any(|c| {
                let ck = crate::parse::title_key(c);
                fk.chars().count() >= 2 && (ck.contains(&fk) || fk.contains(&ck))
            });
        if related {
            candidates.push(t.clone());
        }
    }
    let mut work_id = None;
    for c in &candidates {
        if let Some(w) = store.find_work_of_kind(c, "anime")? {
            work_id = Some(w);
            break;
        }
    }
    let mut created = None;
    let work_id = match work_id {
        Some(w) => w,
        None => {
            let title = if parsed.title.is_empty() {
                top_folder_title.clone().unwrap_or_else(|| crate::library::file_name(&file_name))
            } else {
                parsed.title.clone()
            };
            let kind = if parsed.episode_kind == "movie" { "movie" } else { "anime" };
            let w = store.create_work(kind, &title)?;
            if parsed.year.is_some() {
                store.conn.execute("UPDATE works SET year=?2 WHERE id=?1", params![w.id, parsed.year])?;
            }
            if !parsed.alt_titles.is_empty() {
                store.conn.execute("UPDATE works SET title_alt=?2 WHERE id=?1", params![w.id, parsed.alt_titles.join("\n")])?;
            }
            if crate::model::WATCH_STATUSES.contains(&opt.new_work_status.as_str()) {
                store.conn.execute("UPDATE works SET watch_status=?2 WHERE id=?1", params![w.id, opt.new_work_status])?;
            }
            created = Some(w.id);
            w.id
        }
    };
    for c in &candidates {
        store.add_work_key(work_id, c)?;
    }
    // If a "movie" work later receives numbered episodes, it's a series.
    if parsed.episode.is_some() && parsed.episode_kind == "main" {
        store.conn.execute("UPDATE works SET kind='anime' WHERE id=?1 AND kind='movie'", [work_id])?;
    }

    let (season_no, season_kind) = match parsed.episode_kind.as_str() {
        "sp" | "ova" | "op" | "ed" | "pv" => (0, "special"),
        "movie" => (parsed.season.unwrap_or(1) as i64, "movie"),
        _ => (parsed.season.unwrap_or(1) as i64, "tv"),
    };
    let season = store.find_or_create_season(work_id, season_no, season_kind)?;
    let ep_kind = parsed.episode_kind.as_str();
    let episode_id = match store.find_episode(season.id, parsed.episode, ep_kind)? {
        Some(e) => e,
        None => {
            let e = store.add_episode(season.id, parsed.episode, "", ep_kind)?;
            if mark_new {
                store.conn.execute("UPDATE episodes SET is_new=1 WHERE id=?1", [e.id])?;
            }
            e.id
        }
    };
    let uri = path.to_string_lossy().to_string();
    let title = crate::library::file_name(&file_name);
    let media = store.get_or_create_media("local", &uri, &title)?;
    let meta = std::fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len() as i64);
    let mtime = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
    store.conn.execute("UPDATE media SET size=?2, mtime=?3 WHERE id=?1", params![media.id, size, mtime])?;
    store.attach_media(media.id, Some(episode_id))?;
    let ne = if mark_new {
        let ep = store.get_episode(episode_id)?;
        Some(NewEpisode {
            work_id,
            work_title: store.get_work(work_id)?.title,
            label: episode_label(Some(&season), &ep),
            media_id: media.id,
        })
    } else {
        None
    };
    Ok(Some((created, ne)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn scan_groups_works_and_seasons() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        touch(&r.join("Frieren/[SubsPlease] Sousou no Frieren - 01 (1080p).mkv"));
        touch(&r.join("Frieren/[SubsPlease] Sousou no Frieren - 02 (1080p).mkv"));
        touch(&r.join("Frieren/Season 2/05.mkv"));
        touch(&r.join("Frieren/[SubsPlease] Sousou no Frieren - NCOP (1080p).mkv"));
        touch(&r.join("Movies/[Group] Kimi no Na wa (2016) [BD 1080p].mkv"));
        touch(&r.join("Movies/葬送的芙莉蓮 第二季 第03話.mp4"));
        touch(&r.join("notes.txt"));
        let store = Store::new(db::open_memory().unwrap());
        let rep = scan_folders(&store, &[r.to_path_buf()], false).unwrap();
        assert_eq!(rep.scanned, 6);
        assert_eq!(rep.added, 6);
        let works = store.list_works(&Default::default()).unwrap();
        assert_eq!(works.len(), 3, "{works:?}");
        let fr = works.iter().find(|w| w.title == "Sousou no Frieren").unwrap();
        let d = store.work_detail(fr.id).unwrap();
        let nums: Vec<i64> = d.seasons.iter().map(|s| s.season.number).collect();
        assert_eq!(nums, vec![1, 2, 0]);
        assert_eq!(d.seasons[0].episodes.len(), 2);
        let movie = works.iter().find(|w| w.title == "Kimi no Na wa").unwrap();
        assert_eq!(movie.kind, "movie");
        assert_eq!(movie.year, Some(2016));

        // Rescan: nothing new. New file → flagged new.
        let rep = scan_folders(&store, &[r.to_path_buf()], true).unwrap();
        assert_eq!(rep.added, 0);
        touch(&r.join("Frieren/[SubsPlease] Sousou no Frieren - 03 (1080p).mkv"));
        let rep = scan_folders(&store, &[r.to_path_buf()], true).unwrap();
        assert_eq!(rep.new_episodes.len(), 1);
        assert_eq!(rep.new_episodes[0].label, "第 3 集");
        assert_eq!(store.summaries(&[fr.id]).unwrap()[0].new_count, 1);

        assert_eq!(movie.watch_status, "inbox", "scanned works land in 待整理");

        // Missing file detection.
        std::fs::remove_file(r.join("Frieren/[SubsPlease] Sousou no Frieren - 01 (1080p).mkv")).unwrap();
        let rep = scan_folders(&store, &[r.to_path_buf()], true).unwrap();
        assert_eq!(rep.missing, 1);
        assert_eq!(store.summaries(&[fr.id]).unwrap()[0].missing_count, 1);

        // Nothing changed: nothing added, nothing missing. Putting the file back restores it.
        let rep = scan_folders(&store, &[r.to_path_buf()], true).unwrap();
        assert_eq!(rep.added + rep.missing + rep.restored, 0, "{rep:?}");
        touch(&r.join("Frieren/[SubsPlease] Sousou no Frieren - 01 (1080p).mkv"));
        let rep = scan_folders(&store, &[r.to_path_buf()], true).unwrap();
        assert_eq!((rep.restored, rep.added), (1, 0), "{rep:?}");
        assert_eq!(store.summaries(&[fr.id]).unwrap()[0].missing_count, 0);
        std::fs::remove_file(r.join("Frieren/[SubsPlease] Sousou no Frieren - 01 (1080p).mkv")).unwrap();
        assert_eq!(scan_folders(&store, &[r.to_path_buf()], true).unwrap().missing, 1);

        // Cleaning keeps episodes you touched, drops untouched missing ones.
        // Build the path the way the walker does (native separators), so this also holds on Windows.
        let ep2 = r.join("Frieren").join("[SubsPlease] Sousou no Frieren - 02 (1080p).mkv").to_string_lossy().to_string();
        let m2 = store.media_by_uri(&ep2).unwrap().unwrap();
        store.save_progress(m2.id, 1400.0, Some(1440.0)).unwrap();
        std::fs::remove_file(r.join("Frieren/[SubsPlease] Sousou no Frieren - 02 (1080p).mkv")).unwrap();
        scan_folders(&store, &[r.to_path_buf()], true).unwrap();
        let before = store.work_detail(fr.id).unwrap().seasons[0].episodes.len();
        let (_, removed) = store.clean_missing(Some(fr.id)).unwrap();
        assert_eq!(removed, 1, "episode 1 (untouched) removed, episode 2 (watched) kept");
        assert_eq!(store.work_detail(fr.id).unwrap().seasons[0].episodes.len(), before - 1);
    }

    #[test]
    fn deleted_things_stay_away_until_asked_back() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        for n in 1..=3 {
            touch(&r.join("Show").join(format!("[G] Some Show - {n:02}.mkv")));
            touch(&r.join("Show").join(format!("[G] Some Show S2 - {n:02}.mkv")));
        }
        touch(&r.join("Other").join("[G] Other - 01.mkv"));
        let s = Store::new(db::open_memory().unwrap());
        let scan = || scan_folders(&s, &[r.to_path_buf()], true).unwrap().added;
        let file = |p: &str| s.media_by_uri(&r.join("Show").join(p).to_string_lossy()).unwrap().unwrap();
        assert_eq!(scan(), 7);
        s.save_progress(file("[G] Some Show - 01.mkv").id, 600.0, Some(1440.0)).unwrap();
        s.delete_episode(file("[G] Some Show - 01.mkv").episode_id.unwrap()).unwrap();
        s.delete_season(s.get_episode(file("[G] Some Show S2 - 01.mkv").episode_id.unwrap()).unwrap().season_id).unwrap();
        s.delete_work(s.find_work_by_title("Other").unwrap().unwrap()).unwrap();
        assert_eq!(scan(), 0);
        assert_eq!(s.list_works(&Default::default()).unwrap().len(), 1);
        assert!(s.continue_watching(5).unwrap().iter().all(|c| c.work_id.is_some()), "a removed file isn't offered either");
        // Opened by hand: the next scan files it again, with its progress.
        let m = s.get_or_create_media("local", &file("[G] Some Show - 01.mkv").uri, "").unwrap();
        assert_eq!(scan(), 1);
        assert_eq!(s.play_context(m.id).unwrap().resume_at, 600.0);
        // Folder added again: everything below it, and only that.
        s.unhide_under(&r.join("Show")).unwrap();
        assert_eq!(scan(), 3);
        assert_eq!(crate::api::dispatch(&s, "media.unhide", &Default::default()).unwrap().unwrap(), 1);
        assert_eq!(scan(), 1);
        assert_eq!(s.list_works(&Default::default()).unwrap().len(), 2);
    }

    fn titles(s: &Store) -> Vec<(String, String)> {
        let mut v: Vec<_> = s.list_works(&Default::default()).unwrap().into_iter().map(|w| (w.kind, w.title)).collect();
        v.sort();
        v
    }
    /// "season/kind/number × files" of every episode of the only work with this title and kind.
    fn episodes(s: &Store, kind: &str, title: &str) -> Vec<String> {
        let id = s.conn.query_row("SELECT id FROM works WHERE kind=?1 AND title=?2", [kind, title], |r| r.get(0)).unwrap();
        let views = s.season_views(id).unwrap();
        views
            .iter()
            .flat_map(|sv| sv.episodes.iter().map(|e| format!("{}/{}/{}×{}", sv.season.number, e.episode.kind, e.episode.number.map(crate::library::fmt_num).unwrap_or_default(), e.media.len())))
            .collect()
    }

    #[test]
    fn offline_folders_keep_their_files() {
        let dir = tempfile::tempdir().unwrap();
        let (usb, disk, away) = (dir.path().join("usb"), dir.path().join("disk"), dir.path().join("away"));
        touch(&usb.join("Show - 01.mkv"));
        touch(&usb.join("Show - 02.mkv"));
        touch(&disk.join("Other - 01.mkv"));
        touch(&disk.join("Other - 02.mkv"));
        let store = Store::new(db::open_memory().unwrap());
        let opt = ScanOptions { clean_missing: true, ..Default::default() };
        let scan = || scan_with(&store, &[usb.clone(), disk.clone()], &opt).unwrap();
        scan();
        // Marked by an older version while the drive was away.
        store.conn.execute("UPDATE media SET missing=1 WHERE uri LIKE '%Show - 02%'", []).unwrap();
        std::fs::rename(&usb, &away).unwrap();
        std::fs::remove_file(disk.join("Other - 02.mkv")).unwrap();
        let rep = scan();
        assert_eq!((rep.missing, rep.cleaned, rep.errors.len()), (1, 1, 1), "only the deleted file: {rep:?}");
        std::fs::create_dir(&usb).unwrap();
        let rep = scan();
        assert_eq!((rep.missing, rep.cleaned, rep.errors.len()), (0, 0, 1), "an empty mount point: {rep:?}");
        assert_eq!(episodes(&store, "anime", "Show"), ["1/main/1×1", "1/main/2×1"]);
        std::fs::remove_dir(&usb).unwrap();
        std::fs::rename(&away, &usb).unwrap();
        let rep = scan();
        assert_eq!((rep.added, rep.missing, rep.restored, rep.errors.len()), (0, 0, 1, 0), "{rep:?}");
    }

    #[test]
    fn unreadable_subfolder_keeps_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let (r, target) = (dir.path().join("lib"), dir.path().join("nas"));
        touch(&r.join("Here - 01.mkv"));
        touch(&target.join("There - 01.mkv"));
        let link = r.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap().status.success());
        let store = Store::new(db::open_memory().unwrap());
        assert_eq!(scan_folders(&store, &[r.clone()], false).unwrap().added, 2);
        std::fs::rename(&target, dir.path().join("away")).unwrap();
        let rep = scan_folders(&store, &[r.clone()], false).unwrap();
        assert_eq!((rep.missing, rep.errors.len()), (0, 1), "{rep:?}");
    }

    #[test]
    fn a_comic_of_the_same_name_is_another_work() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(db::open_memory().unwrap());
        let comic = store.create_work("comic", "Frieren").unwrap();
        let vol = store.add_season(comic.id, None, "", "volume").unwrap();
        store.add_episode(vol.id, Some(1.0), "", "main").unwrap();
        touch(&dir.path().join("Frieren - 01.mkv"));
        scan_folders(&store, &[dir.path().to_path_buf()], false).unwrap();
        assert_eq!(titles(&store), [("anime".into(), "Frieren".into()), ("comic".into(), "Frieren".into())]);
        assert_eq!(episodes(&store, "comic", "Frieren"), ["1/main/1×0"]);
        assert_eq!(episodes(&store, "anime", "Frieren"), ["1/main/1×1"]);
    }

    #[test]
    fn a_shows_own_folder_names_it() {
        let scan = |root: &str, files: &[&str]| {
            let dir = tempfile::tempdir().unwrap();
            let r = dir.path().join(root);
            files.iter().for_each(|f| touch(&r.join(f)));
            let store = Store::new(db::open_memory().unwrap());
            scan_folders(&store, &[r], false).unwrap();
            store
        };
        let anime = |t: &str| ("anime".to_string(), t.to_string());
        let s = scan("Frieren", &["01.mkv", "EP02.mkv", "第03話 人を殺す魔法.mkv", "#04.mkv", "NCOP1.mkv", "Season 2/01.mkv", "SP/01.mkv"]);
        assert_eq!(titles(&s), [anime("Frieren")]);
        assert_eq!(episodes(&s, "anime", "Frieren"), ["1/main/1×1", "1/main/2×1", "1/main/3×1", "1/main/4×1", "2/main/1×1", "0/sp/1×1", "0/op/1×1"]);
        let s = scan("Frieren/Season 2", &["01.mkv", "02.mkv"]);
        assert_eq!(episodes(&s, "anime", "Frieren"), ["2/main/1×1", "2/main/2×1"]);
        let s = scan("[VCB-Studio] Frieren 第二季 [Ma10p_1080p]", &["01.mkv"]);
        assert_eq!(episodes(&s, "anime", "Frieren"), ["2/main/1×1"]);
        // A shelf's name is no show's, and a name that says which show it is wins.
        assert_eq!(titles(&scan("Anime", &["01.mkv", "Frieren - 01.mkv"])), [anime("01"), anime("Frieren")]);
        assert_eq!(titles(&scan("Downloads", &["第05話 葬送的芙莉蓮.mkv"])), [anime("葬送的芙莉蓮")]);
        assert_eq!(titles(&scan("My shelf", &["Frieren - 01.mkv", "Bocchi/01.mkv"])), [anime("Bocchi"), anime("Frieren")]);
    }

    #[test]
    fn title_words_and_episode_titles_keep_one_work() {
        let dir = tempfile::tempdir().unwrap();
        for f in [
            "Trailer Park Boys S01E01.mkv",
            "Trailer Park Boys S02E01.mkv",
            "葬送的芙莉蓮 第01話 冒険の終わり.mp4",
            "葬送的芙莉蓮 第02話 別に魔法じゃなくたって.mp4",
            "Yuru Camp #01.mkv",
            "Yuru Camp #02.mkv",
        ] {
            touch(&dir.path().join(f));
        }
        let store = Store::new(db::open_memory().unwrap());
        scan_folders(&store, &[dir.path().to_path_buf()], false).unwrap();
        assert_eq!(titles(&store).len(), 3);
        assert_eq!(episodes(&store, "anime", "Trailer Park Boys"), ["1/main/1×1", "2/main/1×1"]);
        assert_eq!(episodes(&store, "anime", "葬送的芙莉蓮"), ["1/main/1×1", "1/main/2×1"]);
        assert_eq!(episodes(&store, "anime", "Yuru Camp"), ["1/main/1×1", "1/main/2×1"]);
    }

    /// Works of a new library with these files, each with its episodes.
    fn filed(root: &str, files: &[&str]) -> Vec<(String, Vec<String>)> {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path().join(root);
        files.iter().for_each(|f| touch(&r.join(f)));
        let store = Store::new(db::open_memory().unwrap());
        scan_folders(&store, &[r], false).unwrap();
        titles(&store).into_iter().map(|(k, t)| (t.clone(), episodes(&store, &k, &t))).collect()
    }

    #[test]
    fn names_that_start_with_the_episode() {
        let work = |t: &str, e: &[&str]| (t.to_string(), e.iter().map(|e| e.to_string()).collect::<Vec<_>>());
        let two = [work("搖曳露營", &["1/main/1×1"]), work("葬送的芙莉蓮", &["1/main/1×1"])];
        for shelf in ["2024年4月新番", "Mine"] {
            assert_eq!(filed("Anime", &[&format!("{shelf}/第01話 葬送的芙莉蓮.mp4"), &format!("{shelf}/第01話 搖曳露營.mp4")]), two, "{shelf}");
        }
        // The names tell what an unknown folder holds, also when it is the scanned one.
        let show = [work("葬送的芙莉蓮", &["1/main/1×1", "1/main/2×1"])];
        assert_eq!(filed("Mine", &["第01話 葬送的芙莉蓮.mp4", "第02話 葬送的芙莉蓮.mp4"]), show);
        assert_eq!(filed("Mine", &["第01話 葬送的芙莉蓮.mp4", "第02話 葬送的芙莉蓮.mp4", "第01話 搖曳露營.mp4"]), [two[0].clone(), show[0].clone()]);
        assert_eq!(filed("Frieren", &["第01話 出發.mp4", "第02話 總集篇.mp4", "第03話 花.mp4", "第04話 龍.mp4", "第05話 總集篇.mp4"]).len(), 1);
        assert_eq!(filed("Downloads", &["第二季 第01話 葬送的芙莉蓮.mp4", "第二季 第02話 葬送的芙莉蓮.mp4"]), [work("葬送的芙莉蓮", &["2/main/1×1", "2/main/2×1"])]);
    }

    #[test]
    fn extras_stay_out_of_the_episodes() {
        let files = ["Foo/Foo - 01.mkv", "Foo/Foo OVA Darkness - 01.mkv", "Foo/Foo NCOP Ver 2 - 01.mkv", "Foo/Foo Special S01E01.mkv", "Foo/Foo 第01話 預告.mkv"];
        assert_eq!(filed("Anime", &files), [("Foo".to_string(), ["1/main/1×1", "0/sp/1×1", "0/ova/1×1", "0/op/1×1", "0/pv/1×1"].map(String::from).to_vec())]);
        assert_eq!(filed("Anime", &["進撃 第二集 - 05.mkv", "進撃 第二集 - 06.mkv"]), [("進撃 第二集".to_string(), ["1/main/5×1", "1/main/6×1"].map(String::from).to_vec())]);
    }

    /// A new file must be found even when the folder's timestamp didn't move (Windows can report the
    /// folder's old time for a while; network drives may never update it).
    #[cfg(unix)]
    #[test]
    fn new_file_found_when_folder_time_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        let show = r.join("Show");
        touch(&show.join("[Grp] Some Show - 01.mkv"));
        let store = Store::new(db::open_memory().unwrap());
        scan_folders(&store, &[r.to_path_buf()], false).unwrap();
        let before = std::fs::metadata(&show).unwrap().modified().unwrap();
        touch(&show.join("[Grp] Some Show - 02.mkv"));
        let d = std::fs::File::open(&show).unwrap();
        d.set_times(std::fs::FileTimes::new().set_modified(before).set_accessed(before)).unwrap();
        drop(d);
        assert_eq!(std::fs::metadata(&show).unwrap().modified().unwrap(), before);
        let rep = scan_folders(&store, &[r.to_path_buf()], true).unwrap();
        assert_eq!(rep.new_episodes.len(), 1, "{rep:?}");
    }
}
