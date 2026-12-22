use crate::model::*;
use crate::sync::{SyncBatch, SyncReport};
use crate::{db, Store};

fn store() -> Store {
    Store::new(db::open_memory().unwrap())
}

/// Send everything both ways until nothing changes.
fn sync(a: &Store, b: &Store) -> SyncReport {
    let mut total = SyncReport::default();
    for _ in 0..4 {
        let mut n = 0;
        for (x, y) in [(a, b), (b, a)] {
            // Through JSON, as it would travel.
            let batch: SyncBatch = serde_json::from_str(&serde_json::to_string(&x.sync_export(0).unwrap()).unwrap()).unwrap();
            let r = y.sync_apply(&batch).unwrap();
            n += r.created + r.updated + r.deleted;
            total.created += r.created;
            total.updated += r.updated;
            total.deleted += r.deleted;
        }
        if n == 0 {
            return total;
        }
    }
    panic!("sync does not settle");
}

/// Everything visible, by uid, without local ids and without clocks.
fn dump(s: &Store) -> Vec<String> {
    let mut out: Vec<String> = s
        .sync_export(0)
        .unwrap()
        .rows
        .into_iter()
        .filter(|r| !r.del)
        .map(|r| format!("{} {} {:?}", r.t, r.k, r.f.iter().map(|(k, v)| (k.clone(), serde_json::to_string(&v.0).unwrap())).collect::<Vec<_>>()))
        .collect();
    out.sort();
    out
}

fn id(s: &Store, title: &str) -> i64 {
    s.conn.query_row("SELECT id FROM works WHERE title=?1", [title], |r| r.get(0)).unwrap()
}
fn tick() {
    std::thread::sleep(std::time::Duration::from_millis(3));
}

fn sample(s: &Store) -> (i64, i64, i64) {
    let w = s.create_work("anime", "葬送的芙莉蓮").unwrap().id;
    let se = s.add_season(w, Some(1), "", "tv").unwrap().id;
    let e = s.add_episode(se, Some(1.0), "", "main").unwrap().id;
    let m = s.get_or_create_media("local", "/home/karl/secret folder/Frieren - 01.mkv", "").unwrap().id;
    s.attach_media(m, Some(e)).unwrap();
    (w, e, m)
}

#[test]
fn full_copy_and_no_paths_leave() {
    let (a, b) = (store(), store());
    b.create_work("movie", "佔用 id 1").unwrap(); // local ids differ on purpose
    let (w, e, m) = sample(&a);
    a.add_work_tag(w, "神作").unwrap();
    a.add_work_creator(w, "山田鐘人", "original").unwrap();
    a.set_rating("work", w, Some(9.3)).unwrap();
    a.set_rating("episode", e, Some(8.0)).unwrap();
    let c = a.add_comment("episode", e, "好 @01:30-03:00", None).unwrap();
    a.add_comment("episode", e, "回覆", Some(c.id)).unwrap();
    a.save_progress(m, 300.0, Some(1440.0)).unwrap();
    let manga = a.create_work("comic", "葬送的芙莉蓮（漫畫）").unwrap().id;
    a.set_relation(w, manga, "source").unwrap();
    let u = a.create_universe("芙莉蓮").unwrap();
    a.update_work(w, &WorkPatch { universe_id: Some(Some(u.id)), ..Default::default() }).unwrap();

    let json = serde_json::to_string(&a.sync_export(0).unwrap()).unwrap();
    assert!(!json.contains("secret") && !json.contains("/home"), "local paths must stay on the device");

    sync(&a, &b);
    let d = b.work_detail(id(&b, "葬送的芙莉蓮")).unwrap();
    assert_eq!(d.score, Some(9.3));
    assert_eq!(d.tags[0].name, "神作");
    assert_eq!(d.creators[0].creator.name, "山田鐘人");
    assert_eq!(d.related[0].relation, "source");
    assert_eq!(d.universe.as_ref().unwrap().name, "芙莉蓮");
    assert_eq!(d.comment_count, 2);
    let ev = &d.seasons[0].episodes[0];
    assert_eq!(ev.score, Some(8.0));
    assert_eq!(ev.progress.as_ref().unwrap().position, 300.0);
    assert_eq!(ev.media[0].source, "peer");
    assert!(ev.media[0].uri.starts_with("peer:"));
    assert_eq!(ev.media[0].title, "Frieren - 01");
    assert_eq!(b.timeline_marks(ev.media[0].id).unwrap()[0].start_ms, 90_000);
    let replies = b.list_comments("episode", ev.episode.id, false).unwrap();
    assert!(replies.iter().any(|c| c.parent_id.is_some()));
    // The search index is derived, not sent.
    assert!(b.find_work_by_title("葬送的芙莉蓮").unwrap().is_some());
    // Going back, the file on A is untouched.
    assert_eq!(a.get_media(m).unwrap().uri, "/home/karl/secret folder/Frieren - 01.mkv");
    // A repeated sync changes nothing, and a cursor returns nothing old.
    let again = a.sync_export(0).unwrap();
    assert_eq!(b.sync_apply(&again).unwrap(), SyncReport::default());
    assert!(a.sync_export(again.cursor).unwrap().rows.is_empty());
}

#[test]
fn different_fields_both_survive_and_later_edit_wins() {
    let (a, b) = (store(), store());
    sample(&a);
    sync(&a, &b);
    let (wa, wb) = (id(&a, "葬送的芙莉蓮"), id(&b, "葬送的芙莉蓮"));
    a.update_work(wa, &WorkPatch { watch_status: Some("watching".into()), year: Some(Some(2020)), ..Default::default() }).unwrap();
    tick();
    b.update_work(wb, &WorkPatch { favorite: Some(true), year: Some(Some(2023)), ..Default::default() }).unwrap();
    a.set_rating("work", wa, Some(5.0)).unwrap();
    tick();
    b.set_rating("work", wb, Some(9.0)).unwrap();
    sync(&a, &b);
    for (s, w) in [(&a, wa), (&b, wb)] {
        let x = s.get_work(w).unwrap();
        assert_eq!((x.watch_status.as_str(), x.favorite, x.year), ("watching", true, Some(2023)));
        assert_eq!(s.get_rating("work", w).unwrap(), Some(9.0));
    }
}

#[test]
fn watched_is_not_undone_by_an_older_partial_view() {
    let (a, b) = (store(), store());
    let (_, _, m) = sample(&a);
    sync(&a, &b);
    let mb: i64 = b.conn.query_row("SELECT id FROM media", [], |r| r.get(0)).unwrap();
    a.set_watched("media", m, true).unwrap();
    tick();
    b.save_progress(mb, 60.0, Some(1440.0)).unwrap(); // the tablet didn't know it was watched
    sync(&a, &b);
    for (s, m) in [(&a, m), (&b, mb)] {
        let p = s.get_progress(m).unwrap().unwrap();
        assert!(p.finished);
        assert_eq!(p.position, 60.0);
    }
    // Marking unwatched on one side reaches the other, even if it is played again right after.
    a.set_watched("media", m, false).unwrap();
    tick();
    a.save_progress(m, 30.0, Some(1440.0)).unwrap();
    sync(&a, &b);
    let p = b.get_progress(mb).unwrap().unwrap();
    assert!(!p.finished);
    assert_eq!(p.position, 30.0);
    // Unwatched on A while B kept playing: B's position stays, "watched" goes.
    b.set_watched("media", mb, true).unwrap();
    sync(&a, &b);
    a.set_watched("media", m, false).unwrap();
    tick();
    b.save_progress(mb, 90.0, Some(1440.0)).unwrap();
    sync(&a, &b);
    for (s, m) in [(&a, m), (&b, mb)] {
        let p = s.get_progress(m).unwrap().unwrap();
        assert!(!p.finished);
        assert_eq!(p.position, 90.0);
    }
}

#[test]
fn watched_without_a_source_travels_and_older_devices_do_not_mind() {
    let (a, b) = (store(), store());
    let (_, e, _) = sample(&a);
    let e2 = a.add_episode(a.get_episode(e).unwrap().season_id, Some(2.0), "", "main").unwrap().id;
    sync(&a, &b);
    a.set_watched("episode", e2, true).unwrap();
    sync(&a, &b);
    let eb: i64 = b.conn.query_row("SELECT id FROM episodes WHERE number=2", [], |r| r.get(0)).unwrap();
    assert!(b.get_episode(eb).unwrap().watched);
    tick();
    b.set_watched("episode", eb, false).unwrap();
    sync(&a, &b);
    assert!(!a.get_episode(e2).unwrap().watched);
    let mut batch = a.sync_export(0).unwrap();
    batch.rows.iter_mut().for_each(|r| drop(r.f.remove("watched")));
    let c = store();
    c.sync_apply(&batch).unwrap();
    assert_eq!(c.conn.query_row("SELECT count(*) FROM episodes", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
}

#[test]
fn upgrade_from_v6_adds_watched_and_logs_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    db::create_old(&path, 6)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER sync_upd_episodes AFTER UPDATE ON episodes BEGIN SELECT 1; END;
             INSERT INTO works (id, uid, title, created_at, updated_at) VALUES (1, 'aa', 'A', 1, 1);
             INSERT INTO seasons (id, uid, work_id) VALUES (1, 'bb', 1);
             INSERT INTO episodes (id, uid, season_id, number, created_at) VALUES (1, 'cc', 1, 1, 1);
             UPDATE sync_state SET triggers=2;",
        )
        .unwrap();
    let s = Store::new(db::open(&path).unwrap());
    assert!(dir.path().join("library-backup-v6.db").exists());
    assert!(!s.get_episode(1).unwrap().watched);
    s.set_watched("episode", 1, true).unwrap();
    assert_eq!(s.conn.query_row("SELECT count(*) FROM sync_log WHERE tbl='episodes' AND key='cc' AND field='watched'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

#[test]
fn deletions_travel_and_later_edits_bring_back() {
    let (a, b) = (store(), store());
    let (w, e, _) = sample(&a);
    let c = a.add_comment("work", w, "刪我", None).unwrap();
    a.add_work_tag(w, "百合").unwrap();
    let other = a.create_work("anime", "會被刪掉").unwrap().id;
    a.add_comment("work", other, "跟著作品一起消失", None).unwrap();
    sync(&a, &b);
    a.delete_comment(c.id).unwrap();
    a.set_rating("episode", e, Some(7.0)).unwrap();
    a.set_rating("episode", e, None).unwrap();
    a.delete_work(other).unwrap();
    a.delete_tag(a.list_tags().unwrap()[0].id).unwrap();
    sync(&a, &b);
    assert_eq!(b.list_works(&WorkFilter::default()).unwrap().len(), 1);
    assert!(b.list_tags().unwrap().is_empty());
    assert_eq!(b.conn.query_row("SELECT COUNT(*) FROM comments", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    assert_eq!(dump(&a), dump(&b));

    // Deleted on A, then edited on B before they met: the edit is newer, so the comment stays.
    let c = a.add_comment("work", w, "一", None).unwrap();
    sync(&a, &b);
    let cb: i64 = b.conn.query_row("SELECT id FROM comments", [], |r| r.get(0)).unwrap();
    a.delete_comment(c.id).unwrap();
    tick();
    b.update_comment(cb, "二").unwrap();
    sync(&a, &b);
    assert_eq!(a.list_comments("work", w, false).unwrap()[0].body, "二");
    assert_eq!(dump(&a), dump(&b));
}

#[test]
fn deleting_on_one_device_keeps_the_others_files_away() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Frieren - 02.mkv"), b"x").unwrap();
    for order in [true, false] {
        let (a, b) = (store(), store());
        let (w, _, m) = sample(&a);
        sync(&a, &b);
        // B files something of its own there, which A hasn't heard of when it deletes the work.
        let scan = || crate::scan::scan_folders(&b, &[dir.path().to_path_buf()], true).unwrap().added;
        b.add_work_key(id(&b, "葬送的芙莉蓮"), "Frieren").unwrap();
        assert_eq!(scan(), 1);
        tick();
        a.delete_work(w).unwrap();
        if order { sync(&a, &b) } else { sync(&b, &a) };
        assert!(b.list_works(&WorkFilter::default()).unwrap().is_empty());
        assert_eq!(scan(), 0);
        assert_eq!(dump(&a), dump(&b));
        // Taken back on the device that has the file.
        a.get_or_create_media("local", &a.get_media(m).unwrap().uri, "").unwrap();
        sync(&a, &b);
        assert_eq!(dump(&a), dump(&b));
    }
}

#[test]
fn tidying_up_on_one_device_leaves_the_others_files_alone() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Frieren - 01.mkv"), b"x").unwrap();
    // What A does to the episode, and whether B's own file of it is then to stay away.
    let user = |a: &Store, _: i64, e: i64| a.delete_episode(e).unwrap();
    let clean = |a: &Store, _: i64, _: i64| {
        a.conn.execute("UPDATE media SET missing=1", []).unwrap();
        assert_eq!(a.clean_missing(None).unwrap(), (1, 1));
    };
    let merge = |a: &Store, w: i64, _: i64| {
        let into = a.create_work("anime", "正確的作品").unwrap().id;
        let se = a.add_season(into, Some(1), "", "tv").unwrap().id;
        a.add_episode(se, Some(1.0), "", "main").unwrap();
        a.merge_works(into, w).unwrap();
    };
    let emptied = |a: &Store, _: i64, e: i64| {
        a.conn.execute("DELETE FROM media WHERE episode_id=?1", [e]).unwrap();
        a.delete_episode(e).unwrap();
    };
    let cases: [(&str, &dyn Fn(&Store, i64, i64), bool); 4] = [("user", &user, true), ("clean", &clean, false), ("merge", &merge, false), ("emptied", &emptied, false)];
    for (name, act, hidden) in cases {
        let (a, b) = (store(), store());
        let (w, e, _) = sample(&a);
        a.conn.execute_batch("DELETE FROM progress; DELETE FROM comments; DELETE FROM ratings").unwrap();
        sync(&a, &b);
        b.add_work_key(id(&b, "葬送的芙莉蓮"), "Frieren").unwrap();
        let scan = || crate::scan::scan_folders(&b, &[dir.path().to_path_buf()], true).unwrap().added;
        assert_eq!(scan(), 1);
        tick();
        act(&a, w, e);
        sync(&a, &b);
        let of_b = || b.conn.query_row("SELECT hidden, episode_id IS NOT NULL FROM media WHERE source='local'", [], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?))).unwrap();
        assert_eq!(of_b(), (hidden, false), "{name}");
        assert_eq!(scan(), !hidden as usize, "{name}");
        assert_eq!(of_b(), (hidden, !hidden), "{name}");
        // A third device hears of it from B, and is told the same.
        let c = store();
        sync(&b, &c);
        let marked = |s: &Store| s.sync_export(0).unwrap().rows.iter().any(|r| r.removed);
        assert_eq!((marked(&b), marked(&c)), (hidden, hidden), "{name}");
        sync(&a, &b);
        assert_eq!(dump(&a), dump(&b), "{name}");
    }
}

#[test]
fn moving_seasons_then_deleting_the_old_work_keeps_them() {
    let (a, b) = (store(), store());
    let (w, _, _) = sample(&a);
    let into = a.create_work("anime", "正確的作品").unwrap().id;
    sync(&a, &b);
    a.merge_works(into, w).unwrap();
    sync(&a, &b);
    let d = b.work_detail(id(&b, "正確的作品")).unwrap();
    assert_eq!(d.seasons[0].episodes.len(), 1);
    assert_eq!(dump(&a), dump(&b));
}

#[test]
fn folding_equal_episodes_travels() {
    let (a, b) = (store(), store());
    let (w, e, m) = sample(&a);
    let into = a.create_work("anime", "正確的作品").unwrap().id;
    let se = a.add_season(into, Some(1), "", "tv").unwrap().id;
    let keep = a.add_episode(se, Some(1.0), "", "main").unwrap().id;
    a.set_rating("episode", e, Some(8.0)).unwrap();
    a.add_comment("episode", e, "好", None).unwrap();
    a.set_watched("media", m, true).unwrap();
    sync(&a, &b);
    a.merge_works(into, w).unwrap();
    assert_eq!(a.get_media(m).unwrap().episode_id, Some(keep));
    sync(&a, &b);
    let d = b.work_detail(id(&b, "正確的作品")).unwrap();
    let ev = &d.seasons[0].episodes[0];
    assert_eq!((d.seasons.len(), d.seasons[0].episodes.len(), ev.media.len(), ev.score, ev.comment_count), (1, 1, 1, Some(8.0), 1));
    assert!(ev.progress.as_ref().unwrap().finished);
    assert_eq!(dump(&a), dump(&b));
}

#[test]
fn same_tag_and_url_made_on_both_devices_become_one() {
    let (a, b) = (store(), store());
    sample(&a);
    sync(&a, &b);
    let (wa, wb) = (id(&a, "葬送的芙莉蓮"), id(&b, "葬送的芙莉蓮"));
    a.create_tag("奇幻", "#7c9cff", "類型").unwrap();
    a.add_work_tag(wa, "奇幻").unwrap();
    tick();
    b.add_work_tag(wb, "奇幻").unwrap(); // no colour: must not wipe the one set on A
    let (ma, mb) = (a.get_or_create_media("youtube", "https://youtu.be/x", "").unwrap().id, b.get_or_create_media("youtube", "https://youtu.be/x", "").unwrap().id);
    a.save_progress(ma, 10.0, Some(100.0)).unwrap();
    tick();
    b.save_progress(mb, 50.0, Some(100.0)).unwrap();
    sync(&a, &b);
    assert_eq!(dump(&a), dump(&b));
    for s in [&a, &b] {
        let t = s.list_tags().unwrap();
        assert_eq!((t.len(), t[0].color.as_str(), t[0].count), (1, "#7c9cff", 1));
        let m = s.media_by_uri("https://youtu.be/x").unwrap().unwrap();
        assert_eq!(s.get_progress(m.id).unwrap().unwrap().position, 50.0);
    }
    // Renaming onto a name the other device uses for another tag also ends in one tag.
    let t = a.create_tag("戰鬥", "", "").unwrap();
    sync(&a, &b);
    a.update_tag(t.id, Some("熱血"), None, None).unwrap();
    b.add_work_tag(wb, "熱血").unwrap();
    sync(&a, &b);
    assert_eq!(dump(&a), dump(&b));
    assert_eq!(a.list_tags().unwrap().len(), 2);
}

#[test]
fn doujin_origins() {
    let (a, b) = (store(), store());
    let w1 = a.create_work("anime", "東方").unwrap().id;
    let w2 = a.create_work("game", "Fate/stay night").unwrap().id;
    let u = a.create_universe("型月世界").unwrap().id;
    let d = a.create_work("comic", "某本同人誌").unwrap().id;
    // A fan work can be marked before its original is known.
    a.set_doujin(d, true).unwrap();
    assert!(a.work_detail(d).unwrap().origins.is_empty());
    a.add_origin(d, Some(w1), None, "").unwrap();
    a.add_origin(d, Some(w1), None, "").unwrap(); // twice is once
    a.add_origin(d, Some(w2), None, "").unwrap();
    a.add_origin(d, None, Some(u), "").unwrap();
    let o = a.add_origin(d, None, None, "艦隊收藏").unwrap();
    assert_eq!(o.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["東方", "Fate/stay night", "型月世界", "艦隊收藏"]);
    assert!(a.add_origin(d, Some(d), None, "").is_err());
    // It doesn't show up among official relations, and the original lists it separately.
    let orig = a.work_detail(w1).unwrap();
    assert!(orig.related.is_empty());
    assert_eq!(orig.doujins[0].id, d);
    let in_universe = a.create_work("anime", "空之境界").unwrap().id;
    a.update_work(in_universe, &WorkPatch { universe_id: Some(Some(u)), ..Default::default() }).unwrap();
    assert_eq!(a.work_detail(in_universe).unwrap().doujins.len(), 1);
    // Filters.
    let ids = |f: Option<bool>| a.list_works(&WorkFilter { doujin: f, ..Default::default() }).unwrap().iter().map(|w| w.id).collect::<Vec<_>>();
    assert_eq!(ids(Some(true)), [d]);
    assert_eq!(ids(Some(false)).len(), 3);
    assert_eq!(ids(None).len(), 4);
    // Added to the library later: offered, then linked.
    assert!(o[3].candidates.is_empty());
    let kan = a.create_work("game", "艦隊收藏").unwrap().id;
    let o = a.doujin_origins(d).unwrap();
    assert_eq!(o[3].candidates[0].id, kan);
    a.link_origin(o[3].id, kan).unwrap();
    assert_eq!(a.work_detail(kan).unwrap().doujins[0].id, d);

    sync(&a, &b);
    let db_ = id(&b, "某本同人誌");
    let det = b.work_detail(db_).unwrap();
    assert!(det.work.doujin);
    assert_eq!(det.origins.len(), 4);
    assert_eq!(det.origins.iter().filter(|o| o.work.is_some()).count(), 3);
    // Deleting an original keeps its name on the fan work; removing an entry travels too.
    a.delete_work(w1).unwrap();
    let last = a.doujin_origins(d).unwrap()[3].id;
    a.remove_origin(last).unwrap();
    sync(&a, &b);
    let o = b.doujin_origins(db_).unwrap();
    assert_eq!(o.len(), 3);
    assert!(o.iter().any(|o| o.name == "東方" && o.work.is_none()));
    assert_eq!(dump(&a), dump(&b));
    // Not a fan work after all.
    b.set_doujin(db_, false).unwrap();
    sync(&a, &b);
    assert!(a.doujin_origins(d).unwrap().is_empty() && !a.get_work(d).unwrap().doujin);
    // Merging works carries origins over in both roles, without self-links.
    a.add_origin(d, Some(w2), None, "").unwrap();
    let dup = a.create_work("comic", "某本同人誌 重複").unwrap().id;
    a.add_origin(dup, Some(w2), None, "").unwrap();
    a.merge_works(d, dup).unwrap();
    assert_eq!(a.doujin_origins(d).unwrap().len(), 1);
}

#[test]
fn bad_input_is_refused_or_ignored() {
    let (a, b) = (store(), store());
    let (_, _, m) = sample(&a);
    sync(&a, &b);
    let mut batch = b.sync_export(0).unwrap();
    // Far-future clock: refused as a whole, nothing half-done.
    let mut future = batch.clone();
    future.rows[0].c.0 += 10 * 365 * 86_400_000;
    assert!(a.sync_apply(&future).is_err());
    assert_eq!(a.conn.query_row("SELECT applying FROM sync_state", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    // Another device can't point this one's file somewhere else, nor smuggle in a path.
    let clock = db::now() * 1000 + 60_000;
    for r in batch.rows.iter_mut().filter(|r| r.t == "media") {
        for place in [["local", "C:\\Windows\\win.ini"], ["youtube", "file:///etc/passwd"], ["url", "/etc/passwd"], ["peer", "x"]] {
            r.f.insert("place".into(), (place.iter().map(|s| (*s).into()).collect(), clock, "ff".into()));
            a.sync_apply(&SyncBatch { device: "ff".into(), rows: vec![r.clone()], ..Default::default() }).unwrap();
            assert_eq!(a.get_media(m).unwrap().uri, "/home/karl/secret folder/Frieren - 01.mkv");
        }
        let mut new = r.clone();
        new.k = "0123456789abcdef0123456789abcdef".into();
        new.f.insert("place".into(), (vec!["local".into(), "../../etc/passwd".into()], clock, "ff".into()));
        assert_eq!(a.sync_apply(&SyncBatch { rows: vec![new], ..Default::default() }).unwrap().skipped, 1);
    }
}

#[test]
fn reused_ids_do_not_inherit_comments() {
    let s = store();
    let (_, e, _) = sample(&s);
    let season = s.get_episode(e).unwrap().season_id;
    s.add_comment("episode", e, "舊的", None).unwrap();
    s.set_rating("episode", e, Some(1.0)).unwrap();
    s.delete_episode(e).unwrap();
    let e2 = s.add_episode(season, Some(2.0), "", "main").unwrap().id;
    assert_eq!(e, e2, "SQLite hands out the freed id again");
    assert_eq!(s.comment_count("episode", e2).unwrap(), 0);
    assert_eq!(s.get_rating("episode", e2).unwrap(), None);
}

#[test]
fn upgrade_from_v4_keeps_everything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    {
        let c = db::create_old(&path, 4).unwrap();
        c.execute_batch(
            "INSERT INTO universes (id, name) VALUES (3, '型月世界');
             INSERT INTO works (id, kind, title, watch_status, favorite, universe_id, created_at, updated_at) VALUES (7, 'anime', 'Fate/Zero', 'completed', 1, 3, 1000, 2000), (9, 'novel', '虛淵玄 Fate/Zero', 'none', 0, 3, 1000, 2000);
             INSERT INTO work_keys VALUES (7, 'fatezero');
             INSERT INTO seasons (id, work_id, number, skip_intro_end) VALUES (5, 7, 1, 90.0);
             INSERT INTO episodes (id, season_id, number, created_at) VALUES (11, 5, 1, 1000), (12, 5, 2, 1000);
             INSERT INTO media (id, episode_id, source, uri, added_at) VALUES (21, 11, 'local', 'D:\\Anime\\FZ 01.mkv', 1000), (22, NULL, 'local', 'D:\\loose.mp4', 1000);
             INSERT INTO progress (media_id, position, duration, finished, play_count, updated_at) VALUES (21, 0, 1440, 1, 3, 1500);
             INSERT INTO relations VALUES (7, 9, 'source');
             INSERT INTO creators (id, name) VALUES (2, '虛淵玄');
             INSERT INTO work_creators VALUES (9, 2, 'original');
             INSERT INTO tags (id, name, color) VALUES (4, '神作', '#fff');
             INSERT INTO work_tags VALUES (7, 4);
             INSERT INTO ratings VALUES ('work', 7, 95, 1500), ('episode', 11, 88, 1500);
             INSERT INTO comments (id, target_type, target_id, body, created_at, updated_at) VALUES (31, 'episode', 11, '開場 @00:10', 1500, 1500);
             INSERT INTO comment_anchors VALUES (31, 10000, NULL);
             INSERT INTO subscriptions (id, work_id, provider, url, created_at) VALUES (1, 7, 'youtube', 'https://youtube.com/playlist?list=x', 1000);
             INSERT INTO settings VALUES ('player.autoNext', 'false');",
        )
        .unwrap();
    }
    let a = Store::new(db::open(&path).unwrap());
    let d = a.work_detail(7).unwrap();
    assert_eq!((d.score, d.tags.len(), d.work.favorite, d.work.doujin), (Some(9.5), 1, true, false));
    assert_eq!(d.related[0].work.id, 9);
    let e = &d.seasons[0].episodes[0];
    assert_eq!((e.score, e.comment_count, e.progress.as_ref().unwrap().play_count), (Some(8.8), 1, 3));
    assert_eq!(e.media[0].uri, "D:\\Anime\\FZ 01.mkv");
    assert_eq!(a.list_subscriptions(None).unwrap().len(), 1);
    assert_eq!(a.get_setting("player.autoNext").unwrap(), Some(false.into()));
    // The old file was copied first, still at the old version.
    let old = rusqlite::Connection::open(dir.path().join("library-backup-v4.db")).unwrap();
    assert_eq!(old.query_row("SELECT count(*) FROM comments", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(old.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 4);
    // Old rows sync like new ones.
    let b = store();
    sync(&a, &b);
    assert_eq!(b.work_detail(id(&b, "Fate/Zero")).unwrap().score, Some(9.5));
    assert_eq!(dump(&a), dump(&b));
    drop(a);
    // Opening again neither migrates nor relabels.
    let again = Store::new(db::open(&path).unwrap());
    assert_eq!(dump(&again), dump(&b));
}

/// Random edits on three devices that meet in random order must end up identical.
#[test]
fn three_devices_converge() {
    let mut seed = std::env::var("SYNC_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x9e3779b97f4a7c15u64);
    let mut rnd = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for round in 0..8 {
        let devs = [store(), store(), store()];
        for step in 0..60 {
            let s = &devs[rnd(3) as usize];
            let pick = |t: &str, r: u64| -> Option<i64> { s.conn.query_row(&format!("SELECT id FROM {t} ORDER BY uid LIMIT 1 OFFSET {r} % max(1, (SELECT count(*) FROM {t}))"), [], |x| x.get(0)).ok() };
            let (r1, r2, op) = (rnd(97), rnd(89), rnd(23));
            let w = pick("works", r1);
            let label = format!("{}", rnd(5));
            match (op, w) {
                (0..=2, _) | (_, None) => {
                    let w = s.create_work("anime", &format!("w{round}-{step}")).unwrap().id;
                    let se = s.add_season(w, Some(1), "", "tv").unwrap().id;
                    let e = s.add_episode(se, Some(1.0), "", "main").unwrap().id;
                    let m = s.get_or_create_media("url", &format!("https://x/{}", rnd(12)), "").unwrap();
                    if m.episode_id.is_none() {
                        s.attach_media(m.id, Some(e)).unwrap();
                    }
                }
                (3, Some(w)) => s.update_work(w, &WorkPatch { title_native: Some(label), ..Default::default() }).map(|_| ()).unwrap(),
                (4, Some(w)) => s.update_work(w, &WorkPatch { favorite: Some(r2 % 2 == 0), year: Some(Some(r2 as i64)), ..Default::default() }).map(|_| ()).unwrap(),
                (5 | 6, Some(w)) => s.add_work_tag(w, &format!("t{label}")).map(|_| ()).unwrap(),
                (7, _) => if let Some(t) = pick("tags", r2) { s.update_tag(t, Some(&format!("t{label}")), Some("#abc"), None).map(|_| ()).unwrap() },
                (8, _) => if let Some(t) = pick("tags", r2) { s.delete_tag(t).unwrap() },
                (9, Some(w)) => s.set_rating("work", w, if r2 % 4 == 0 { None } else { Some((r2 % 100) as f64 / 10.0) }).map(|_| ()).unwrap(),
                (10, Some(w)) => s.add_comment("work", w, &label, None).map(|_| ()).unwrap(),
                (11, _) => if let Some(c) = pick("comments", r2) { s.update_comment(c, &format!("e{label}")).map(|_| ()).unwrap() },
                (12, _) => if let Some(c) = pick("comments", r2) { s.delete_comment(c).unwrap() },
                (13, _) => if let Some(m) = pick("media", r2) { s.save_progress(m, r2 as f64, Some(100.0)).map(|_| ()).unwrap() },
                (14, _) => if let Some(m) = pick("media", r2) { s.set_watched("media", m, r2 % 2 == 0).unwrap() },
                (15, Some(w)) => if let Some(o) = pick("works", r2).filter(|o| *o != w) { s.set_relation(w, o, if r2 % 2 == 0 { "sequel" } else { "source" }).unwrap() },
                (16, Some(w)) => if let Some(o) = pick("works", r2).filter(|o| *o != w) { s.remove_relation(w, o).unwrap() },
                (17, Some(w)) => if let Some(o) = pick("works", r2).filter(|o| *o != w) { s.add_origin(w, Some(o), None, "").map(|_| ()).unwrap() },
                (18, Some(w)) => s.set_doujin(w, r2 % 3 != 0).unwrap(),
                (19, Some(w)) => {
                    let u = s.create_universe(&format!("u{label}")).unwrap().id;
                    s.update_work(w, &WorkPatch { universe_id: Some(Some(u)), ..Default::default() }).map(|_| ()).unwrap();
                    if r2 % 2 == 0 { s.add_origin(w, None, Some(u), "").map(|_| ()).unwrap() }
                }
                (20, _) => if let Some(u) = pick("universes", r2) { if r2 % 2 == 0 { s.delete_universe(u).unwrap() } else { s.rename_universe(u, &format!("u{label}")).unwrap() } },
                (_, Some(w)) => if r2 % 3 == 0 { s.delete_work(w).unwrap() } else { s.add_work_creator(w, &format!("c{label}"), "original").map(|_| ()).unwrap() },
            }
            if rnd(6) == 0 {
                let (i, j) = (rnd(3) as usize, rnd(3) as usize);
                if i != j {
                    devs[j].sync_apply(&devs[i].sync_export(0).unwrap()).unwrap();
                }
            }
            if step % 7 == 0 { tick(); }
        }
        // Finally everyone meets everyone.
        for _ in 0..3 {
            sync(&devs[0], &devs[1]);
            sync(&devs[1], &devs[2]);
            sync(&devs[0], &devs[2]);
        }
        let (a, b, c) = (dump(&devs[0]), dump(&devs[1]), dump(&devs[2]));
        assert!(a.len() > 10, "nothing was tested");
        assert_eq!(a, b, "round {round}: 0 vs 1");
        assert_eq!(b, c, "round {round}: 1 vs 2");
    }
}
