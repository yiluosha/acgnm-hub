use crate::db;
use crate::library::*;
use crate::model::*;

fn store() -> Store {
    Store::new(db::open_memory().unwrap())
}

#[test]
fn ratings_one_decimal() {
    let s = store();
    let w = s.create_work("anime", "A").unwrap();
    assert_eq!(s.set_rating("work", w.id, Some(8.75)).unwrap(), Some(8.8));
    assert_eq!(s.set_rating("work", w.id, Some(0.0)).unwrap(), Some(0.0));
    assert!(s.set_rating("work", w.id, Some(10.1)).is_err());
    assert_eq!(s.set_rating("work", w.id, None).unwrap(), None);
}

#[test]
fn relations_inverse_and_same_creator() {
    let s = store();
    let a = s.create_work("anime", "S1").unwrap();
    let b = s.create_work("anime", "S2").unwrap();
    let m = s.create_work("comic", "Manga").unwrap();
    s.set_relation(a.id, b.id, "sequel").unwrap();
    s.set_relation(a.id, m.id, "source").unwrap();
    let rb = s.related_works(b.id).unwrap();
    assert_eq!(rb[0].relation, "prequel");
    let rm = s.related_works(m.id).unwrap();
    assert_eq!(rm[0].relation, "adaptation");
    s.add_work_creator(a.id, "山田鐘人", "original").unwrap();
    s.add_work_creator(m.id, "山田鐘人", "original").unwrap();
    let d = s.work_detail(a.id).unwrap();
    assert_eq!(d.same_creator.len(), 1);
    assert_eq!(d.same_creator[0].works[0].title, "Manga");
}

#[test]
fn tags_lifecycle() {
    let s = store();
    let w = s.create_work("anime", "A").unwrap();
    s.add_work_tag(w.id, "#奇幻").unwrap();
    s.add_work_tag(w.id, "冒險").unwrap();
    let tags = s.list_tags().unwrap();
    assert_eq!(tags.len(), 2);
    let fantasy = tags.iter().find(|t| t.name == "奇幻").unwrap().id;
    let adv = tags.iter().find(|t| t.name == "冒險").unwrap().id;
    // rename onto existing merges
    s.update_tag(fantasy, Some("冒險"), None, None).unwrap();
    assert_eq!(s.list_tags().unwrap().len(), 1);
    assert_eq!(s.work_tags(w.id).unwrap()[0].id, adv);
    let f = WorkFilter { tag_ids: vec![adv], ..Default::default() };
    assert_eq!(s.list_works(&f).unwrap().len(), 1);
    s.delete_tag(adv).unwrap();
    assert!(s.work_tags(w.id).unwrap().is_empty());
}

#[test]
fn favourites_filter() {
    let s = store();
    let w = s.create_work("anime", "A").unwrap();
    s.create_work("comic", "B").unwrap();
    s.update_work(w.id, &WorkPatch { favorite: Some(true), ..Default::default() }).unwrap();
    let ids = |fav: serde_json::Value| -> Vec<i64> {
        let f: WorkFilter = serde_json::from_value(serde_json::json!({ "favorite": fav, "sort": "title" })).unwrap();
        s.list_works(&f).unwrap().iter().map(|w| w.id).collect()
    };
    assert_eq!(ids(true.into()), [w.id]);
    assert_eq!(ids(serde_json::Value::Null).len(), 2);
}

#[test]
fn progress_resume_and_next() {
    let s = store();
    let w = s.create_work("anime", "A").unwrap();
    let se = s.add_season(w.id, Some(1), "", "tv").unwrap();
    let e1 = s.add_episode(se.id, Some(1.0), "", "main").unwrap();
    let e2 = s.add_episode(se.id, Some(2.0), "", "main").unwrap();
    let m1 = s.get_or_create_media("local", "/x/1.mkv", "1").unwrap();
    let m2 = s.get_or_create_media("local", "/x/2.mkv", "2").unwrap();
    s.attach_media(m1.id, Some(e1.id)).unwrap();
    s.attach_media(m2.id, Some(e2.id)).unwrap();
    s.save_progress(m1.id, 600.0, Some(1440.0)).unwrap();
    let ctx = s.play_context(m1.id).unwrap();
    assert_eq!(ctx.resume_at, 600.0);
    assert_eq!(ctx.next_media_id, Some(m2.id));
    assert_eq!(ctx.display_subtitle, "第 1 集");
    assert_eq!(s.next_up(w.id).unwrap(), Some(m1.id));
    let p = s.save_progress(m1.id, 1400.0, Some(1440.0)).unwrap();
    assert!(p.finished);
    assert_eq!(s.play_context(m1.id).unwrap().resume_at, 0.0);
    assert_eq!(s.next_up(w.id).unwrap(), Some(m2.id));
    let cw = s.continue_watching(10).unwrap();
    assert_eq!(cw[0].media_id, m2.id);
    assert_eq!(s.summaries(&[w.id]).unwrap()[0].watched_count, 1);
}

#[test]
fn comments_with_anchors() {
    let s = store();
    let w = s.create_work("anime", "A").unwrap();
    let se = s.add_season(w.id, Some(2), "", "tv").unwrap();
    let e = s.add_episode(se.id, Some(5.0), "", "main").unwrap();
    let m = s.get_or_create_media("local", "/x/5.mkv", "5").unwrap();
    s.attach_media(m.id, Some(e.id)).unwrap();
    let c = s.add_comment("episode", e.id, "這段作畫爆炸 @12:30-13:05", None).unwrap();
    assert_eq!(c.anchors.len(), 1);
    assert_eq!(c.target_label, "第 2 季 · 第 5 集");
    s.add_comment("work", w.id, "整部 9.5", None).unwrap();
    s.add_comment("season", se.id, "第二季節奏更好", None).unwrap();
    assert_eq!(s.list_comments("work", w.id, true).unwrap().len(), 3);
    assert_eq!(s.list_comments("work", w.id, false).unwrap().len(), 1);
    let marks = s.timeline_marks(m.id).unwrap();
    assert_eq!(marks[0].start_ms, 750_000);
    s.update_comment(c.id, "改一下 @1:00").unwrap();
    assert_eq!(s.timeline_marks(m.id).unwrap()[0].start_ms, 60_000);
}

#[test]
fn merge_works() {
    let s = store();
    let a = s.create_work("anime", "Frieren").unwrap();
    let b = s.create_work("anime", "葬送的芙莉蓮").unwrap();
    s.add_season(b.id, Some(1), "", "tv").unwrap();
    s.add_work_tag(b.id, "奇幻").unwrap();
    s.merge_works(a.id, b.id).unwrap();
    assert_eq!(s.find_work_by_title("葬送的芙莉蓮").unwrap(), Some(a.id));
    assert_eq!(s.work_detail(a.id).unwrap().seasons.len(), 1);
    assert_eq!(s.work_tags(a.id).unwrap().len(), 1);
}

#[test]
fn finish_rules_are_adjustable() {
    use crate::library::Rules;
    let def = Rules::default();
    assert!(def.is_finished(1325.0, Some(1440.0))); // 92 %
    assert!(!def.is_finished(1300.0, Some(1440.0)));
    assert!(def.is_finished(7100.0, Some(7200.0)), "100 s left of a movie: under 90 s rule? no, but 98.6 % yes");
    assert!(!def.is_finished(500.0, Some(600.0)), "90 s rule never applies before 80 %");
    assert!(def.is_finished(515.0, Some(600.0)), "85 s left, 86 % in");
    let strict = Rules { finish_percent: 98.0, finish_tail_secs: 0.0, ..Default::default() };
    assert!(!strict.is_finished(1400.0, Some(1440.0)), "the tail rule is off, so 97 % isn't enough");
    assert!(strict.is_finished(1412.0, Some(1440.0)));
}

#[test]
fn auto_watch_status() {
    let s = store();
    let w = s.create_work("anime", "A").unwrap();
    let se = s.add_season(w.id, Some(1), "", "tv").unwrap();
    let sp = s.add_season(w.id, Some(0), "", "special").unwrap();
    let e1 = s.add_episode(se.id, Some(1.0), "", "main").unwrap();
    let e2 = s.add_episode(se.id, Some(2.0), "", "main").unwrap();
    let op = s.add_episode(sp.id, None, "", "op").unwrap();
    let ova = s.add_episode(sp.id, Some(1.0), "", "ova").unwrap();
    let media = |e: i64, n: &str| {
        let m = s.get_or_create_media("local", n, n).unwrap();
        s.attach_media(m.id, Some(e)).unwrap();
        m.id
    };
    let (m1, m2, mop, _mova) = (media(e1.id, "/a/1"), media(e2.id, "/a/2"), media(op.id, "/a/op"), media(ova.id, "/a/ova"));
    let status = || s.get_work(w.id).unwrap().watch_status;
    s.conn.execute("UPDATE works SET watch_status='inbox' WHERE id=?1", [w.id]).unwrap();

    s.save_progress(mop, 80.0, Some(90.0)).unwrap();
    assert_eq!(status(), "inbox", "watching the OP alone doesn't count");
    s.save_progress(m1, 30.0, Some(1440.0)).unwrap();
    assert_eq!(status(), "watching");
    s.save_progress(m1, 1430.0, Some(1440.0)).unwrap();
    s.save_progress(m2, 1430.0, Some(1440.0)).unwrap();
    assert_eq!(status(), "completed", "the OVA isn't needed");

    // A new episode arrives → back to watching.
    let e3 = s.add_episode(se.id, Some(3.0), "", "main").unwrap();
    s.conn.execute("UPDATE episodes SET is_new=1 WHERE id=?1", [e3.id]).unwrap();
    let m3 = media(e3.id, "/a/3");
    s.refresh_auto_status(w.id).unwrap();
    assert_eq!(status(), "watching");

    // Still tracked for new episodes → stays watching even when everything is watched.
    s.conn.execute("INSERT INTO subscriptions (work_id, provider, url, created_at) VALUES (?1, 'feed', 'x', 0)", [w.id]).unwrap();
    s.save_progress(m3, 1430.0, Some(1440.0)).unwrap();
    assert_eq!(status(), "watching");

    // On hold / dropped are left alone; the switch turns it all off.
    s.conn.execute("UPDATE works SET watch_status='dropped' WHERE id=?1", [w.id]).unwrap();
    s.conn.execute("DELETE FROM subscriptions", []).unwrap();
    s.set_watched("work", w.id, true).unwrap();
    assert_eq!(status(), "dropped");
    let mut s = s;
    s.rules.auto_status = false;
    s.conn.execute("UPDATE works SET watch_status='plan' WHERE id=?1", [w.id]).unwrap();
    s.save_progress(m1, 10.0, Some(1440.0)).unwrap();
    assert_eq!(s.get_work(w.id).unwrap().watch_status, "plan");
}

#[test]
fn null_clears_a_field_and_absent_keeps_it() {
    use serde_json::json;
    let s = store();
    let w = s.create_work("anime", "A").unwrap();
    let se = s.add_season(w.id, Some(1), "", "tv").unwrap();
    let call = |m: &str, a| crate::api::dispatch(&s, m, &a).unwrap().unwrap();
    let u = s.create_universe("U").unwrap();
    call("works.update", json!({ "id": w.id, "patch": { "year": 2020, "universeId": u.id } }));
    let r = call("works.update", json!({ "id": w.id, "patch": { "favorite": true } }));
    assert_eq!((r["year"].as_i64(), r["universeId"].as_i64()), (Some(2020), Some(u.id)));
    let r = call("works.update", json!({ "id": w.id, "patch": { "year": null, "universeId": null } }));
    assert!(r["year"].is_null() && r["universeId"].is_null(), "{r}");

    call("seasons.update", json!({ "id": se.id, "patch": { "year": 2021, "skipIntroStart": 1.5, "skipIntroEnd": 90, "skipOutroStart": 1300 } }));
    let r = call("seasons.update", json!({ "id": se.id, "patch": { "title": "x" } }));
    assert_eq!((r["year"].as_i64(), r["skipIntroEnd"].as_f64()), (Some(2021), Some(90.0)));
    call("seasons.update", json!({ "id": se.id, "patch": { "year": null, "skipIntroStart": null, "skipIntroEnd": null, "skipOutroStart": null } }));
    let x = s.get_season(se.id).unwrap();
    assert_eq!((x.year, x.skip_intro_start, x.skip_intro_end, x.skip_outro_start), (None, None, None, None));
}

#[test]
fn searching_a_symbol_finds_only_titles_with_it() {
    let s = store();
    s.create_work("anime", "Lucky★Star").unwrap();
    s.create_work("anime", "Frieren").unwrap();
    s.create_work("anime", "100% \\o/").unwrap();
    s.find_or_create_creator("MADHOUSE", "studio").unwrap();
    let q = |q: &str| {
        let r = s.search(q).unwrap();
        (r.works.into_iter().map(|w| w.title).collect::<Vec<_>>(), r.creators.len())
    };
    assert_eq!(q("★"), (vec!["Lucky★Star".to_string()], 0));
    assert_eq!(q("!!!"), (vec![], 0));
    assert_eq!(q("%"), (vec!["100% \\o/".to_string()], 0));
    assert_eq!(q("_"), (vec![], 0));
    assert_eq!(q("\\"), (vec!["100% \\o/".to_string()], 0));
    assert_eq!(q("lucky star").0, ["Lucky★Star"], "without the symbol it is still found");
}

/// A season with episodes 1..=n, one local file each. Returns (work, season, episodes, media).
fn series(s: &Store, title: &str, n: i64) -> (i64, i64, Vec<i64>, Vec<i64>) {
    let w = s.create_work("anime", title).unwrap().id;
    let se = s.add_season(w, Some(1), "", "tv").unwrap().id;
    let (mut eps, mut media) = (vec![], vec![]);
    for i in 1..=n {
        let e = s.add_episode(se, Some(i as f64), "", "main").unwrap().id;
        let m = s.get_or_create_media("local", &format!("/{title}/{i}.mkv"), "").unwrap().id;
        s.attach_media(m, Some(e)).unwrap();
        eps.push(e);
        media.push(m);
    }
    (w, se, eps, media)
}

#[test]
fn a_finished_special_does_not_end_the_series() {
    let s = store();
    let (w, _, eps, m) = series(&s, "Show", 3);
    let sp = s.add_season(w, Some(0), "", "special").unwrap().id;
    let ova = s.add_episode(sp, Some(1.0), "", "ova").unwrap().id;
    let mo = s.get_or_create_media("local", "/Show/ova.mkv", "").unwrap().id;
    s.attach_media(mo, Some(ova)).unwrap();
    s.set_watched("episode", eps[0], true).unwrap();
    s.set_watched("episode", ova, true).unwrap();
    assert_eq!(s.next_up(w).unwrap(), Some(m[1]));
    assert_eq!(s.continue_watching(5).unwrap()[0].media_id, m[1]);
}

#[test]
fn deleted_files_are_never_offered() {
    let s = store();
    let (w, _, eps, m) = series(&s, "Show", 4);
    s.set_watched("episode", eps[0], true).unwrap();
    s.conn.execute("UPDATE media SET missing=1 WHERE id=?1", [m[1]]).unwrap();
    assert_eq!(s.next_up(w).unwrap(), Some(m[2]));
    assert_eq!(s.play_context(m[0]).unwrap().next_media_id, Some(m[2]));
    assert_eq!(s.play_context(m[2]).unwrap().prev_media_id, Some(m[0]));
    assert_eq!(s.play_context(m[1]).unwrap().next_media_id, Some(m[2]), "also from the deleted one itself");
    // Half watched, then deleted.
    s.save_progress(m[1], 600.0, Some(1440.0)).unwrap();
    assert_eq!(s.next_up(w).unwrap(), Some(m[2]));
    assert_eq!(s.continue_watching(5).unwrap()[0].media_id, m[2]);
    // Another source of the same episode will do.
    let web = s.get_or_create_media("url", "https://x/2", "").unwrap().id;
    s.attach_media(web, Some(eps[1])).unwrap();
    assert_eq!(s.next_up(w).unwrap(), Some(web));
    // A loose file that is gone.
    let loose = s.get_or_create_media("local", "/loose.mkv", "").unwrap().id;
    s.save_progress(loose, 600.0, Some(1440.0)).unwrap();
    s.conn.execute("UPDATE media SET missing=1 WHERE id=?1", [loose]).unwrap();
    assert!(s.continue_watching(5).unwrap().iter().all(|c| c.media_id != loose));
}

#[test]
fn feedback_on_a_loose_video_follows_it_into_the_library() {
    let s = store();
    let (w, se, _, _) = series(&s, "Show", 1);
    let m = s.get_or_create_media("local", "/Show/2.mkv", "").unwrap().id;
    s.set_rating("media", m, Some(8.0)).unwrap();
    s.add_comment("media", m, "好 @01:00", None).unwrap();
    let e = s.add_episode(se, Some(2.0), "", "main").unwrap().id;
    s.attach_media(m, Some(e)).unwrap();
    let c = s.play_context(m).unwrap();
    assert_eq!((c.score, c.marks.len()), (Some(8.0), 1));
    assert_eq!(s.list_comments("episode", e, false).unwrap().len(), 1);
    assert_eq!(s.comment_count("media", m).unwrap(), 0);
    assert_eq!(s.get_rating("media", m).unwrap(), None);
    s.conn.execute("UPDATE media SET missing=1", []).unwrap();
    assert_eq!(s.clean_missing(Some(w)).unwrap(), (1, 1), "only the episode nobody touched");
    assert_eq!(s.list_comments("episode", e, false).unwrap().len(), 1);
}

#[test]
fn feedback_an_older_version_left_on_filed_media_is_moved_on_open() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("library.db");
    let (w, e) = {
        let s = Store::new(db::open(&path).unwrap());
        let (w, _, eps, m) = series(&s, "Show", 1);
        s.set_rating("media", m[0], Some(7.0)).unwrap();
        s.add_comment("media", m[0], "舊的", None).unwrap();
        s.conn.execute("UPDATE media SET missing=1", []).unwrap();
        assert_eq!(s.clean_missing(Some(w)).unwrap(), (0, 0));
        (w, eps[0])
    };
    let s = Store::new(db::open(&path).unwrap());
    assert_eq!(s.get_rating("episode", e).unwrap(), Some(7.0));
    assert_eq!(s.list_comments("episode", e, false).unwrap().len(), 1);
    assert_eq!(s.work_detail(w).unwrap().seasons[0].episodes[0].score, Some(7.0));
}

#[test]
fn episodes_without_a_source_can_be_watched() {
    let s = store();
    let w = s.create_work("anime", "A").unwrap().id;
    let se = s.add_season(w, Some(1), "", "tv").unwrap().id;
    let e = s.add_episode(se, Some(1.0), "", "main").unwrap().id;
    let e2 = s.add_episode(se, Some(2.0), "", "main").unwrap().id;
    let seen = |i: usize| s.work_detail(w).unwrap().seasons[0].episodes[i].progress.as_ref().is_some_and(|p| p.finished);
    let status = || s.get_work(w).unwrap().watch_status;
    s.set_watched("episode", e, true).unwrap();
    assert!(seen(0) && !seen(1));
    assert_eq!((status().as_str(), s.summaries(&[w]).unwrap()[0].watched_count), ("watching", 1));
    s.set_watched("season", se, true).unwrap();
    assert_eq!((status().as_str(), s.summaries(&[w]).unwrap()[0].watched_count), ("completed", 2));
    // A source added later: still watched, also after a look inside, and kept when its file goes.
    let m = s.get_or_create_media("local", "/a/1.mkv", "").unwrap().id;
    s.attach_media(m, Some(e)).unwrap();
    s.conn.execute("UPDATE media SET missing=1", []).unwrap();
    assert_eq!(s.clean_missing(None).unwrap(), (0, 0));
    s.conn.execute("UPDATE media SET missing=0", []).unwrap();
    s.save_progress(m, 60.0, Some(1440.0)).unwrap();
    assert!(seen(0));
    s.set_watched("episode", e, false).unwrap();
    s.set_watched("episode", e2, false).unwrap();
    assert!(!seen(0) && !seen(1));
}

#[test]
fn merging_folds_equal_seasons_and_episodes() {
    let s = store();
    let (a, sa, ea, ma) = series(&s, "Frieren", 2);
    let (b, sb, eb, mb) = series(&s, "葬送", 3);
    s.set_watched("episode", eb[0], true).unwrap();
    s.save_progress(mb[1], 300.0, Some(1440.0)).unwrap();
    s.set_rating("episode", ea[0], Some(9.0)).unwrap();
    s.set_rating("episode", eb[0], Some(5.0)).unwrap();
    s.set_rating("episode", eb[1], Some(6.0)).unwrap();
    s.set_rating("season", sb, Some(7.0)).unwrap();
    s.add_comment("episode", eb[1], "二", None).unwrap();
    s.add_comment("season", sb, "季", None).unwrap();
    s.update_season(sb, &SeasonPatch { skip_intro_end: Some(Some(90.0)), year: Some(Some(2023)), ..Default::default() }).unwrap();
    s.conn.execute("INSERT INTO subscriptions (work_id, season_id, provider, url, created_at) VALUES (?1, ?2, 'feed', 'x', 0)", [b, sb]).unwrap();
    // Specials of the same number but another name are not the same season.
    s.add_season(a, Some(2), "鎮魂歌篇", "tv").unwrap();
    s.add_season(b, Some(2), "劇場版", "movie").unwrap();
    s.merge_works(a, b).unwrap();

    let d = s.work_detail(a).unwrap();
    assert_eq!(d.seasons.iter().map(|x| x.season.title.as_str()).collect::<Vec<_>>(), ["", "鎮魂歌篇", "劇場版"]);
    let one = &d.seasons[0];
    assert_eq!((one.season.id, one.season.skip_intro_end, one.season.year, one.score, one.comment_count), (sa, Some(90.0), Some(2023), Some(7.0), 1));
    assert_eq!(one.episodes.iter().map(|e| (e.episode.number, e.media.len())).collect::<Vec<_>>(), [(Some(1.0), 2), (Some(2.0), 2), (Some(3.0), 1)]);
    assert!(one.episodes[0].progress.as_ref().unwrap().finished);
    assert_eq!(one.episodes[1].progress.as_ref().unwrap().position, 300.0);
    assert_eq!(one.episodes.iter().map(|e| e.score).collect::<Vec<_>>(), [Some(9.0), Some(6.0), None], "the target's own rating stays");
    assert_eq!(one.episodes[1].comment_count, 1);
    assert_eq!(d.next_up, Some(mb[1]));
    assert_eq!(s.play_context(ma[0]).unwrap().next_media_id.map(|m| s.get_media(m).unwrap().episode_id), Some(Some(ea[1])));
    assert_eq!(s.list_subscriptions(Some(a)).unwrap()[0].season_id, Some(sa));
}

#[test]
fn merging_books_joins_volumes_and_language_versions_only() {
    let s = store();
    let book = |title: &str, lang: &str, part: &str| {
        let w = s.create_work("novel", title).unwrap().id;
        let se = s.add_season(w, None, "", "book").unwrap().id;
        let e = s.add_episode(se, None, part, "main").unwrap().id;
        let m = s.reading_media(std::path::Path::new(&format!("/{title}.txt")), "text").unwrap().id;
        s.set_media_lang(m, lang).unwrap();
        s.attach_media(m, Some(e)).unwrap();
        w
    };
    let count = |w: i64| s.season_views(w).unwrap().iter().map(|x| x.episodes.len()).collect::<Vec<_>>();
    let (ja, zh, other) = (book("旅", "ja", ""), book("旅行", "zh-Hant", ""), book("別的書", "zh-Hant", ""));
    s.merge_works(ja, zh).unwrap();
    assert_eq!(count(ja), [1], "two languages of one book");
    s.merge_works(ja, other).unwrap();
    assert_eq!(count(ja), [2], "another book stays its own");
}

/// A work with these seasons: (number, title, kind, episode numbers). Every episode gets a file of its own.
fn work_with(s: &Store, title: &str, seasons: &[(i64, &str, &str, &[i64])]) -> i64 {
    let w = s.create_work("anime", title).unwrap().id;
    for (i, (number, name, kind, eps)) in seasons.iter().enumerate() {
        let se = s.add_season(w, Some(*number), name, kind).unwrap().id;
        for n in *eps {
            // 0: a film or opening, which has no number.
            let e = s.add_episode(se, (*n > 0).then_some(*n as f64), "", if *kind == "movie" { "movie" } else { "main" }).unwrap().id;
            let m = s.get_or_create_media("local", &format!("/{title}/{i}-{n}.mkv"), "").unwrap().id;
            s.attach_media(m, Some(e)).unwrap();
        }
    }
    w
}

/// The seasons of a work, with how many files each episode has.
fn shape(s: &Store, w: i64) -> Vec<(String, Vec<usize>)> {
    s.season_views(w).unwrap().into_iter().map(|x| (x.season.title, x.episodes.iter().map(|e| e.media.len()).collect())).collect()
}

fn shaped(want: &[(&str, &[usize])]) -> Vec<(String, Vec<usize>)> {
    want.iter().map(|(t, n)| (t.to_string(), n.to_vec())).collect()
}

#[test]
fn merging_keeps_the_chapters_of_each_volume_apart() {
    let volumes: &[(i64, &str, &str, &[i64])] = &[(1, "第 1 卷", "chapter", &[1, 2]), (2, "第 2 卷", "chapter", &[1, 2])];
    let loose: &[(i64, &str, &str, &[i64])] = &[(1, "", "chapter", &[1, 2])];
    let kept: &[(&str, &[usize])] = &[("", &[1, 1]), ("第 1 卷", &[1, 1]), ("第 2 卷", &[1, 1])];
    for (into, from) in [(loose, volumes), (volumes, loose), (loose, &volumes[..1])] {
        let s = store();
        let (a, b) = (work_with(&s, "甲", into), work_with(&s, "乙", from));
        s.merge_works(a, b).unwrap();
        let mut got = shape(&s, a);
        got.sort();
        assert_eq!(got, shaped(&kept[..into.len() + from.len()]));
    }
    // The same lists on both sides are the same, also beside an untitled one.
    let s = store();
    let a = work_with(&s, "甲", &[(1, "", "chapter", &[1]), (2, "第 2 卷", "chapter", &[1, 2])]);
    let b = work_with(&s, "乙", volumes);
    s.merge_works(a, b).unwrap();
    assert_eq!(shape(&s, a), shaped(&[("", &[1]), ("第 1 卷", &[1, 1]), ("第 2 卷", &[2, 2])]));
}

#[test]
fn merging_guesses_no_season() {
    let one: &[(i64, &str, &str, &[i64])] = &[(1, "", "tv", &[1, 2])];
    let named: &[(i64, &str, &str, &[i64])] = &[(1, "TV", "tv", &[1, 2]), (1, "Recap", "tv", &[1])];
    let merged = |into, from| {
        let s = store();
        let (a, b) = (work_with(&s, "Show", into), work_with(&s, "別名", from));
        if let Some(tv) = s.seasons(b).unwrap().iter().find(|x| x.title == "TV") {
            s.update_season(tv.id, &SeasonPatch { year: Some(Some(2020)), ..Default::default() }).unwrap();
        }
        s.merge_works(a, b).unwrap();
        (shape(&s, a), s.seasons(a).unwrap().iter().map(|x| x.year).collect::<Vec<_>>())
    };
    // Which of the two would the untitled one be? A year isn't lost either.
    assert_eq!(merged(one, named), (shaped(&[("", &[1, 1]), ("TV", &[1, 1]), ("Recap", &[1])]), vec![None, Some(2020), None]));
    assert_eq!(merged(named, one).0, shaped(&[("TV", &[1, 1]), ("Recap", &[1]), ("別名", &[1, 1])]), "named after its work beside others of that number");
    // Only one it can be.
    assert_eq!(merged(one, &named[..1]), (shaped(&[("TV", &[2, 2])]), vec![Some(2020)]));
    // A series and a film are not the same season 1.
    assert_eq!(merged(one, &[(1, "", "movie", &[0])]).0, shaped(&[("", &[1, 1]), ("別名", &[1])]));

    // The same show whose year says otherwise.
    let s = store();
    let (a, b) = (work_with(&s, "Show", one), work_with(&s, "Show (2024)", one));
    for (w, y) in [(a, 1998), (b, 2024)] {
        s.update_season(s.seasons(w).unwrap()[0].id, &SeasonPatch { year: Some(Some(y)), ..Default::default() }).unwrap();
    }
    s.merge_works(a, b).unwrap();
    assert_eq!(shape(&s, a), shaped(&[("", &[1, 1]), ("Show (2024)", &[1, 1])]));
}

#[test]
fn merging_two_films_keeps_both() {
    let film: &[(i64, &str, &str, &[i64])] = &[(1, "", "movie", &[0])];
    let s = store();
    let (a, b) = (work_with(&s, "Film One", film), work_with(&s, "Film Two", film));
    let episode = |w: i64| s.season_views(w).unwrap()[0].episodes[0].episode.id;
    s.set_rating("episode", episode(a), Some(9.0)).unwrap();
    s.set_rating("episode", episode(b), Some(3.0)).unwrap();
    s.set_watched("episode", episode(b), true).unwrap();
    s.merge_works(a, b).unwrap();
    let got = s.season_views(a).unwrap();
    let each: Vec<_> = got.iter().flat_map(|x| x.episodes.iter().map(|e| (x.season.title.as_str(), e.score, e.progress.is_some(), e.media.len()))).collect();
    assert_eq!(each, [("", Some(9.0), false, 1), ("Film Two", Some(3.0), true, 1)]);

    // Known by a common name: two copies of one film.
    let c = work_with(&s, "電影一", film);
    s.update_work(c, &WorkPatch { title_alt: Some(vec!["Film Three".into()]), ..Default::default() }).unwrap();
    let d = work_with(&s, "Film Three", film);
    s.merge_works(c, d).unwrap();
    assert_eq!(shape(&s, c), shaped(&[("", &[2])]));
    // Unless it is a remake.
    let (e, f) = (work_with(&s, "Dune", film), work_with(&s, "Dune!", film));
    for (w, y) in [(e, 1984), (f, 2021)] {
        s.update_work(w, &WorkPatch { year: Some(Some(y)), ..Default::default() }).unwrap();
    }
    s.merge_works(e, f).unwrap();
    assert_eq!(shape(&s, e), shaped(&[("", &[1]), ("Dune!", &[1])]));
}

#[test]
fn merging_guesses_no_episode() {
    let s = store();
    let show: &[(i64, &str, &str, &[i64])] = &[(1, "", "tv", &[0, 1, 2])];
    let (a, b) = (work_with(&s, "Show", show), work_with(&s, "Other", show));
    let name = |w: i64, title: &str| {
        let e = s.season_views(w).unwrap()[0].episodes[1].episode.id;
        s.update_episode(e, None, Some(title.into()), None, None).unwrap();
    };
    name(a, "Pilot");
    name(b, "Finale");
    s.merge_works(a, b).unwrap();
    let got: Vec<_> = s.season_views(a).unwrap()[0].episodes.iter().map(|e| (e.episode.number, e.episode.title.clone(), e.media.len())).collect();
    let row = |n: Option<f64>, t: &str, m| (n, t.to_string(), m);
    // Another name or no number at all: not the same. The unnumbered one is named after its old work.
    assert_eq!(got, [row(Some(1.0), "", 2), row(Some(2.0), "Pilot", 1), row(Some(2.0), "Finale", 1), row(None, "", 1), row(None, "Other", 1)]);
}

#[test]
fn a_file_known_through_a_link_keeps_its_record() {
    let t = tempfile::tempdir().unwrap();
    let (real, link) = (t.path().join("real"), t.path().join("library"));
    std::fs::create_dir(&real).unwrap();
    std::fs::write(real.join("05.mkv"), b"x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &link).unwrap();
    // A junction: symlinks need special rights on Windows.
    #[cfg(windows)]
    assert!(crate::provider::quiet_command("cmd").arg("/c").arg("mklink").arg("/J").arg(&link).arg(&real).output().unwrap().status.success());
    let s = store();
    let uri = |p: &str| s.known_uri(p, crate::provider::normalize_input(p).unwrap()).unwrap();
    let given = link.join("05.mkv").to_string_lossy().into_owned();
    let resolved = crate::paths::canonical(&real.join("05.mkv")).to_string_lossy().into_owned();
    assert_eq!(uri(&given), resolved, "not known yet");
    s.get_or_create_media("local", &given, "").unwrap(); // as a scan stores it
    assert_eq!(uri(&given), given);
    assert_eq!(uri(&format!("\"{given}\"")), given);
    assert_eq!(uri("https://x/05.mkv"), "https://x/05.mkv");
}

#[test]
fn covers_a_backup_names_stay() {
    let t = tempfile::tempdir().unwrap();
    let (path, dir) = (t.path().join("library.db"), t.path().join("covers"));
    std::fs::create_dir(&dir).unwrap();
    db::create_old(&path, 6).unwrap().execute("INSERT INTO works (id, title, cover, created_at, updated_at) VALUES (1, 'a', 'cover/old.jpg', 1, 1)", []).unwrap();
    let mut s = Store::new(db::open(&path).unwrap());
    s.covers_dir = Some(dir.clone());
    for c in ["old.jpg", "new.jpg", "newer.jpg"] {
        std::fs::write(dir.join(c), b"x").unwrap();
        s.update_work(1, &WorkPatch { cover: Some(format!("cover/{c}")), ..Default::default() }).unwrap();
    }
    assert!(dir.join("old.jpg").exists(), "library-backup-v6.db still shows it");
    assert!(!dir.join("new.jpg").exists() && dir.join("newer.jpg").exists());
}

#[test]
fn a_cover_file_goes_with_its_last_user() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("covers");
    std::fs::create_dir(&dir).unwrap();
    let mut s = store();
    s.covers_dir = Some(dir.clone());
    let put = |n: &str| std::fs::write(dir.join(n), b"x").unwrap();
    let files = || {
        let mut v: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    };
    ["1.jpg", "2.jpg", "3.jpg", "mine.jpg"].into_iter().for_each(put);
    std::fs::write(t.path().join("library.db"), b"x").unwrap();
    let work = |title: &str, c: &str| {
        let w = s.create_work("anime", title).unwrap().id;
        s.update_work(w, &WorkPatch { cover: Some(c.into()), ..Default::default() }).unwrap();
        w
    };
    let cover = |w: i64, c: &str| drop(s.update_work(w, &WorkPatch { cover: Some(c.into()), ..Default::default() }).unwrap());
    let (a, b) = (work("a", "cover/1.jpg"), work("b", "cover/1.jpg"));
    cover(a, "cover/2.jpg");
    assert_eq!(files(), ["1.jpg", "2.jpg", "3.jpg", "mine.jpg"], "b still uses 1");
    cover(b, "cover/3.jpg");
    assert_eq!(files(), ["2.jpg", "3.jpg", "mine.jpg"]);
    s.update_work(b, &WorkPatch { favorite: Some(true), ..Default::default() }).unwrap();
    cover(b, "cover/3.jpg"); // the same file written again
    assert_eq!(files(), ["2.jpg", "3.jpg", "mine.jpg"]);
    // Merging into a work without a cover hands the picture on.
    let c = s.create_work("anime", "c").unwrap().id;
    s.merge_works(c, b).unwrap();
    assert_eq!(s.get_work(c).unwrap().cover, "cover/3.jpg");
    assert_eq!(files(), ["2.jpg", "3.jpg", "mine.jpg"]);
    s.merge_works(c, a).unwrap();
    assert_eq!(files(), ["3.jpg", "mine.jpg"]);
    s.delete_work(c).unwrap();
    assert_eq!(files(), ["mine.jpg"]);
    // Nothing outside the folder, whatever a synced row says.
    for bad in ["cover/../library.db", "cover/..\\library.db", "thumb/x/0", "cover/"] {
        s.delete_work(work("bad", bad)).unwrap();
    }
    assert!(t.path().join("library.db").exists() && dir.exists());
    // Replaced or deleted on another device.
    ["4.jpg", "5.jpg"].into_iter().for_each(put);
    let (x, y) = (work("x", "cover/4.jpg"), work("y", "cover/5.jpg"));
    let other = store();
    other.sync_apply(&s.sync_export(0).unwrap()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(3));
    other.update_work(other.find_work_by_title("x").unwrap().unwrap(), &WorkPatch { cover: Some(String::new()), ..Default::default() }).unwrap();
    other.delete_work(other.find_work_by_title("y").unwrap().unwrap()).unwrap();
    s.sync_apply(&other.sync_export(0).unwrap()).unwrap();
    assert!(s.get_work(x).unwrap().cover.is_empty() && s.get_work(y).is_err());
    assert_eq!(files(), ["mine.jpg"]);
}
