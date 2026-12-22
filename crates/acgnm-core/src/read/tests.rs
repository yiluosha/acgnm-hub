use super::scan::{scan_reading, ReadFolder};
use super::*;
use crate::db;
use crate::scan::ScanOptions;
use std::io::Write;

fn store() -> Store {
    Store::new(db::open_memory().unwrap())
}

pub fn picture(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
    let mut out = vec![];
    image::codecs::png::PngEncoder::new(&mut out);
    image::DynamicImage::from(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

pub fn zip_of(path: &Path, files: &[(&str, Vec<u8>)]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (n, b) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap();
}

fn put(path: &Path, b: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b).unwrap();
}

pub fn epub_of(path: &Path, title: &str, lang: &str, chapters: &[(&str, &str)]) {
    let mut files: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".into(), b"application/epub+zip".to_vec()),
        ("META-INF/container.xml".into(), br#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.to_vec()),
        ("OEBPS/img/cover.png".into(), picture(60, 90)),
    ];
    let (mut items, mut spine, mut toc) = (String::new(), String::new(), String::new());
    for (i, (t, body)) in chapters.iter().enumerate() {
        items += &format!(r#"<item id="c{i}" href="text/c%20{i}.xhtml" media-type="application/xhtml+xml"/>"#);
        spine += &format!(r#"<itemref idref="c{i}"/>"#);
        toc += &format!(r#"<navPoint id="n{i}"><navLabel><text>{t}</text></navLabel><content src="text/c%20{i}.xhtml"/></navPoint>"#);
        let paras: String = body.lines().map(|l| format!("<p>{l}</p>\n")).collect();
        files.push((format!("OEBPS/text/c {i}.xhtml"), format!("<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>{t}</title></head><body><h2>{t}</h2>{paras}</body></html>").into_bytes()));
    }
    files.push(("OEBPS/content.opf".into(), format!(
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{title}</dc:title><dc:creator>白石定規</dc:creator><dc:language>{lang}</dc:language><meta name="cover" content="cv"/></metadata>
        <manifest><item id="cv" href="img/cover.png" media-type="image/png"/><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>{items}</manifest><spine toc="ncx">{spine}</spine></package>"#).into_bytes()));
    files.push(("OEBPS/toc.ncx".into(), format!(r#"<?xml version="1.0"?><!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd"><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><navMap>{toc}</navMap></ncx>"#).into_bytes()));
    let refs: Vec<(&str, Vec<u8>)> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
    zip_of(path, &refs);
}

const JA: &str = "その国は、平和国ロベッタと呼ばれていました。\n「わたし、魔女になる！」\n母は少し困ったように笑いました。\n<ruby>旅<rt>たび</rt></ruby>が始まります。";
const ZH: &str = "那個國家被稱為和平國羅貝塔。\n「我要當魔女！」\n母親有點困擾似地笑了。\n旅程開始了。";

fn folder(path: &Path, kind: &str) -> ReadFolder {
    ReadFolder { path: path.into(), kind: kind.into(), ..Default::default() }
}
fn titles(s: &Store, kind: &str) -> Vec<String> {
    s.list_works(&crate::model::WorkFilter { kind: Some(kind.into()), sort: Some("title".into()), ..Default::default() }).unwrap().into_iter().map(|w| w.title).collect()
}
/// "season kind / number / title" of every volume of a work.
fn volumes(s: &Store, title: &str) -> Vec<String> {
    let id = s.conn.query_row("SELECT id FROM works WHERE title=?1", [title], |r| r.get(0)).unwrap();
    s.season_views(id)
        .unwrap()
        .iter()
        .flat_map(|sv| sv.episodes.iter().map(|e| format!("{}/{}/{}", sv.season.kind, e.episode.number.map(crate::library::fmt_num).unwrap_or_default(), e.episode.title)))
        .collect()
}

#[test]
fn files_comics() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("漫畫");
    let page = || vec![("001.png", picture(8, 12)), ("002.png", picture(8, 12))];
    zip_of(&r.join("葬送のフリーレン/葬送のフリーレン 第01巻.cbz"), &page());
    zip_of(&r.join("葬送のフリーレン/葬送のフリーレン 第02巻.cbz"), &page());
    put(&r.join("葬送のフリーレン/第101話 再會/01.png"), &picture(8, 12));
    put(&r.join("葬送のフリーレン/第101話 再會/02.png"), &picture(8, 12));
    put(&r.join("葬送のフリーレン/cover.jpg"), &picture(8, 12));
    zip_of(&r.join("One Piece v105 (2023) (Digital).cbz"), &page());
    zip_of(&r.join("短篇集.zip"), &page());
    let mut info = page();
    info.push(("ComicInfo.xml", b"<ComicInfo><Series>Yotsuba</Series><Number>3</Number><Writer>Azuma</Writer><Manga>No</Manga><Year>2003</Year></ComicInfo>".to_vec()));
    zip_of(&r.join("x/Yotsuba.cbz"), &info);
    let s = store();
    let anime = s.create_work("anime", "葬送のフリーレン").unwrap();
    let opt = ScanOptions::default();
    let rep = scan_reading(&s, &[folder(&r, "comic")], &opt).unwrap();
    assert_eq!(rep.errors, Vec::<String>::new());
    assert_eq!((rep.scanned, rep.added), (6, 6));
    assert_eq!(titles(&s, "comic"), ["One Piece", "Yotsuba", "短篇集", "葬送のフリーレン"]);
    let id: i64 = s.conn.query_row("SELECT id FROM works WHERE kind='comic' AND title='葬送のフリーレン'", [], |r| r.get(0)).unwrap();
    let d = s.work_detail(id).unwrap();
    let got: Vec<_> = d.seasons.iter().flat_map(|sv| sv.episodes.iter().map(|e| (sv.season.kind.clone(), e.episode.number, e.episode.title.clone()))).collect();
    assert_eq!(got, [("volume".into(), Some(1.0), "".into()), ("volume".into(), Some(2.0), "".into()), ("chapter".into(), Some(101.0), "再會".to_string())]);
    assert!(d.work.cover.starts_with("thumb/"));
    assert_eq!(d.same_title.iter().map(|w| w.id).collect::<Vec<_>>(), [anime.id], "the anime is offered as related");
    assert_eq!(s.play_context(d.seasons[0].episodes[0].media[0].id).unwrap().display_subtitle, "第 1 卷");
    let y: i64 = s.conn.query_row("SELECT id FROM works WHERE title='Yotsuba'", [], |r| r.get(0)).unwrap();
    let y = s.work_detail(y).unwrap();
    assert_eq!((y.work.reader["dir"].as_str(), y.work.year, y.creators[0].creator.name.as_str()), (Some("ltr"), Some(2003), "Azuma"));

    // Again: nothing. A new volume is flagged. A removed work stays away.
    let opt = ScanOptions { mark_new: true, ..Default::default() };
    assert_eq!(scan_reading(&s, &[folder(&r, "comic")], &opt).unwrap().added, 0);
    zip_of(&r.join("葬送のフリーレン/葬送のフリーレン 第03巻.cbz"), &page());
    let rep = scan_reading(&s, &[folder(&r, "comic")], &opt).unwrap();
    assert_eq!(rep.new_episodes.iter().map(|n| n.label.as_str()).collect::<Vec<_>>(), ["第 3 卷"]);
    let one: i64 = s.conn.query_row("SELECT id FROM works WHERE title='One Piece'", [], |r| r.get(0)).unwrap();
    s.delete_work(one).unwrap();
    std::fs::remove_file(r.join("短篇集.zip")).unwrap();
    let rep = scan_reading(&s, &[folder(&r, "comic")], &opt).unwrap();
    assert_eq!((rep.added, rep.missing), (0, 1));
    assert_eq!(titles(&s, "comic").len(), 3);
    // The video scanner leaves all of this alone.
    let rep = crate::scan::scan_with(&s, &[r.clone()], &opt).unwrap();
    assert_eq!((rep.scanned, rep.missing), (0, 0));
}

#[test]
fn a_single_work_as_root_and_titles_per_chapter() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("[赤坂アカ] かぐや様");
    zip_of(&r.join("第01話 告白.cbz"), &[("1.png", picture(8, 8))]);
    zip_of(&r.join("第02話 電影.cbz"), &[("1.png", picture(8, 8))]);
    zip_of(&r.join("番外篇.cbz"), &[("1.png", picture(8, 8))]);
    let s = store();
    scan_reading(&s, &[folder(&r, "comic")], &Default::default()).unwrap();
    let mut v = volumes(&s, "かぐや様");
    v.sort();
    assert_eq!(v, ["chapter/1/告白", "chapter/2/電影"]);
    assert_eq!(titles(&s, "comic"), ["かぐや様", "番外篇"]);
    assert_eq!(s.list_creators(None).unwrap()[0].name, "赤坂アカ");
}

#[test]
fn novel_versions_share_a_volume() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("小說");
    let ja = [("第一章 旅立ち", JA), ("第二章 花の国", JA)];
    let zh = [("第一章 啟程", ZH), ("第二章 花之國", ZH)];
    epub_of(&r.join("魔女之旅/日文/魔女の旅々 1.epub"), "魔女の旅々 1", "ja", &ja);
    epub_of(&r.join("魔女之旅/中文/魔女之旅 01.epub"), "魔女之旅 1", "en", &zh);
    epub_of(&r.join("魔女之旅/中文/魔女之旅 02.epub"), "魔女之旅 2", "zh", &zh);
    put(&r.join("雪國.txt"), "國境的長長的隧道一穿過，就到了雪國。\n夜空下是白茫茫的一片。\n他們說這裡沒有人。".as_bytes());
    let s = store();
    let rep = scan_reading(&s, &[folder(&r, "novel")], &Default::default()).unwrap();
    assert_eq!(rep.errors, Vec::<String>::new());
    assert_eq!(titles(&s, "novel"), ["雪國", "魔女之旅"], "both languages are one work");
    let id: i64 = s.conn.query_row("SELECT id FROM works WHERE title='魔女之旅'", [], |r| r.get(0)).unwrap();
    let d = s.work_detail(id).unwrap();
    let v1 = &d.seasons[0].episodes[0];
    assert_eq!(v1.media.iter().map(|m| m.lang.as_str()).collect::<Vec<_>>(), ["ja", "zh-Hant"], "read from the text, not the wrong label");
    assert_eq!(d.seasons[0].episodes.len(), 2);

    let shelf = Shelf::new(t.path().join("cache"));
    let with = |f: &mut dyn FnMut(&Store)| f(&s);
    let call = |m: &str, a: Value| dispatch(&shelf, &with, m, &a).unwrap();
    let (a, b) = (v1.media[0].id, v1.media[1].id);
    let o = call("read.open", json!({ "mediaId": a })).unwrap();
    assert_eq!(o["text"]["chapters"][1]["title"], "第二章 花の国");
    assert_eq!(o["versions"].as_array().unwrap().len(), 2);
    let c = call("read.chapter", json!({ "mediaId": a, "chapter": 0, "pairId": b })).unwrap();
    let rows = c["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5, "{c}");
    assert_eq!(rows[2]["b"][0][1], "「我要當魔女！」");
    assert_eq!(rows[4]["a"][0][1], json!({ "k": "p", "r": [{ "t": "旅", "r": "たび" }, "が始まります。"] }));
    // A hand-made pair wins, from whichever side it is read.
    s.add_pin(a, b, 4, 3).unwrap();
    let c = call("read.chapter", json!({ "mediaId": a, "chapter": 0, "pairId": b })).unwrap();
    let row = c["rows"].as_array().unwrap().iter().find(|r| r["a"][0][0] == 4).unwrap().clone();
    assert_eq!(row["b"][0][0], 3);
    let c = call("read.chapter", json!({ "mediaId": b, "chapter": 0, "pairId": a })).unwrap();
    let row = c["rows"].as_array().unwrap().iter().find(|r| r["a"][0][0] == 3).unwrap().clone();
    assert_eq!(row["b"][0][0], 4);
    s.add_pin(b, a, 1, 1).unwrap();
    assert_eq!(s.pins(b).unwrap().pins, [(1, 1), (4, 3)], "kept in one place");
    s.clear_pins(b, a).unwrap();
    assert!(s.pins(b).unwrap().pins.is_empty());

    // A translation that is gone (or has DRM…) leaves the original.
    let zh = &v1.media[1].uri;
    std::fs::rename(zh, format!("{zh}.away")).unwrap();
    let c = call("read.chapter", json!({ "mediaId": a, "chapter": 0, "pairId": b })).unwrap();
    assert_eq!(c["blocks"].as_array().unwrap().len(), 5);
    assert!(c["pairError"].as_str().unwrap().contains("找不到檔案"), "{c}");
    assert!(call("read.chapter", json!({ "mediaId": b, "chapter": 0, "pairId": a })).is_err(), "the original itself");
    std::fs::rename(format!("{zh}.away"), zh).unwrap();

    assert_eq!(call("read.search", json!({ "mediaId": b, "q": "魔女" })).unwrap().as_array().unwrap().len(), 2);
    // Words of the translation are found from the original, at the paragraph they stand next to.
    assert!(call("read.search", json!({ "mediaId": a, "q": "我要當" })).unwrap().as_array().unwrap().is_empty());
    let hits = call("read.search", json!({ "mediaId": a, "pairId": b, "q": "我要當" })).unwrap();
    assert_eq!((hits.as_array().unwrap().len(), &hits[0]["block"], &hits[0]["pair"], &hits[0]["chapter"]), (2, &rows[2]["a"][0][0], &rows[2]["b"][0][0], &json!(0)));
    assert_eq!(hits[1]["chapter"], 1);
    assert!(shelf.thumb(&v1.media[0], 0).unwrap().0.starts_with(&[0xff, 0xd8]));
    let txt: i64 = s.conn.query_row("SELECT m.id FROM media m WHERE uri LIKE '%.txt'", [], |r| r.get(0)).unwrap();
    assert!(call("read.chapter", json!({ "mediaId": a, "chapter": 0, "pairId": txt })).is_err(), "not the same volume");
}

#[test]
fn chapters_that_start_again_in_every_volume() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("小說");
    let zh = |n: &str| format!("{n}。國境的長長的隧道一穿過，就到了雪國。\n夜空下是白茫茫的一片。");
    for (v, n) in [("第一卷", 2), ("第二卷", 2)] {
        for c in &["第一章", "第二章"][..n] {
            put(&r.join(format!("甲/{v}/{c}.txt")), zh(v).as_bytes());
        }
    }
    put(&r.join("乙/第一卷/01.txt"), zh("1").as_bytes());
    put(&r.join("乙/第一卷/02.txt"), zh("2").as_bytes());
    put(&r.join("乙/第二卷/01.txt"), zh("3").as_bytes());
    put(&r.join("乙/第二卷/02.txt"), zh("4").as_bytes());
    // One book per volume folder, and chapters that count on.
    put(&r.join("丙/第一卷/01.txt"), zh("1").as_bytes());
    put(&r.join("丙/第二卷/01.txt"), zh("2").as_bytes());
    put(&r.join("丁/第一卷/第一章.txt"), zh("1").as_bytes());
    put(&r.join("丁/第二卷/第二章.txt"), zh("2").as_bytes());
    // Volumes in a folder for the whole range or for a part of the story stay volumes.
    put(&r.join("戊/v01-v02/01.txt"), zh("1").as_bytes());
    put(&r.join("戊/v01-v02/02.txt"), zh("2").as_bytes());
    put(&r.join("己 第三部/己 01.txt"), zh("1").as_bytes());
    put(&r.join("己 第三部/己 02.txt"), zh("2").as_bytes());
    put(&r.join("庚/上卷/第一章.txt"), zh("1").as_bytes());
    put(&r.join("庚/下卷/第一章.txt"), zh("2").as_bytes());
    // The same volume in two languages is still one.
    put(&r.join("辛/日文/第一卷/第一章.txt"), "これは旅の物語です。\n彼女は歩いていた。".as_bytes());
    put(&r.join("辛/中文/第一卷/第一章.txt"), zh("1").as_bytes());
    let s = store();
    let scan = || scan_reading(&s, &[folder(&r, "novel")], &Default::default()).unwrap();
    assert_eq!(scan().errors, Vec::<String>::new());
    let lists = |title: &str| -> Vec<(String, String, usize)> {
        let id = s.conn.query_row("SELECT id FROM works WHERE title=?1", [title], |r| r.get(0)).unwrap();
        s.season_views(id)
            .unwrap()
            .iter()
            .flat_map(|sv| sv.episodes.iter().map(|e| (sv.season.title.clone(), crate::library::episode_label(None, &e.episode), e.media.len())))
            .collect()
    };
    let e = |list: &str, n: i32, files: usize| (list.to_string(), format!("第 {n} 集"), files);
    let both = [e("第 1 卷", 1, 1), e("第 1 卷", 2, 1), e("第 2 卷", 1, 1), e("第 2 卷", 2, 1)];
    assert_eq!(lists("甲"), both);
    assert_eq!(lists("乙"), both);
    assert_eq!(volumes(&s, "丙"), ["volume/1/", "volume/2/"]);
    assert_eq!(lists("丁"), [e("", 1, 1), e("", 2, 1)]);
    assert_eq!(volumes(&s, "戊"), ["volume/1/", "volume/2/"]);
    assert_eq!(volumes(&s, "己"), ["volume/1/", "volume/2/"]);
    assert_eq!(lists("庚"), [e("第 1 卷", 1, 1), e("第 3 卷", 1, 1)]);
    assert_eq!(lists("辛"), [e("", 1, 2)]);
    // A new chapter joins the list of its volume, and reading goes on into the next one.
    put(&r.join("甲/第一卷/第三章.txt"), zh("3").as_bytes());
    assert_eq!(scan().added, 1);
    assert_eq!(lists("甲").iter().filter(|x| x.0 == "第 1 卷").count(), 3);
    let media = |uri: &str| s.conn.query_row("SELECT id FROM media WHERE uri LIKE ?1", [format!("%甲%{uri}.txt")], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(s.play_context(media("第一卷%第三章")).unwrap().next_media_id, Some(media("第二卷%第一章")));
}

/// "list: chapter×files …" for every list of a work.
fn lists(s: &Store, title: &str) -> Vec<String> {
    let id = s.conn.query_row("SELECT id FROM works WHERE title=?1", [title], |r| r.get(0)).unwrap();
    let views = s.season_views(id).unwrap();
    views.iter().map(|v| format!("{} {}:{}", v.season.kind, v.season.title, v.episodes.iter().map(|e| format!(" {}×{}", crate::library::fmt_num(e.episode.number.unwrap_or(0.0)), e.media.len())).collect::<String>())).collect()
}

/// A folder of novels to scan step by step.
fn novels() -> (tempfile::TempDir, Store, impl Fn(&Store, &[&str])) {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("小說");
    let scan = move |s: &Store, files: &[&str]| {
        files.iter().for_each(|f| put(&r.join(format!("{f}.txt")), "國境的長長的隧道一穿過，就到了雪國。\n夜空下是白茫茫的一片。".as_bytes()));
        let rep = scan_reading(s, &[folder(&r, "novel")], &Default::default()).unwrap();
        assert_eq!((rep.errors.len(), rep.added), (0, files.len()));
    };
    (t, store(), scan)
}

#[test]
fn one_list_unless_chapters_start_again() {
    let (_t, s, scan) = novels();
    // Only one of the versions has folders for the volumes, or names the volume.
    scan(&s, &["甲/日文/第一卷/第一章", "甲/中文/第一章", "乙/第01話", "乙/第1卷/第01話"]);
    assert_eq!((lists(&s, "甲"), lists(&s, "乙")), (vec!["chapter : 1×2".to_string()], vec!["chapter : 1×2".to_string()]));
    scan(&s, &["丙/Vol.01 Ch.001", "丙/Vol.01 Ch.002", "丙/Vol.02 Ch.003", "丙/Ch.003", "丙/Ch.004"]);
    assert_eq!(lists(&s, "丙"), ["chapter : 1×1 2×1 3×2 4×1"]);
    // Two groups disagree on where volume 2 begins.
    scan(&s, &["丁/Vol.01 Ch.001", "丁/Vol.01 Ch.002", "丁/Vol.02 Ch.002", "丁/Vol.02 Ch.003"]);
    assert_eq!(lists(&s, "丁"), ["chapter : 1×1 2×2 3×1"]);
    // Volumes of a range or of a run.
    scan(&s, &["戊/第一卷～第三卷/01", "戊/第一卷～第三卷/02", "己 第01巻-第02巻/01", "己 第01巻-第02巻/02", "Batman v2 (2011)/Batman 001", "Batman v2 (2011)/Batman 002"]);
    for w in ["戊", "己", "Batman"] {
        assert_eq!(lists(&s, w), ["volume : 1×1 2×1"], "{w}");
    }
    // A run's volumes still tell its chapters apart.
    scan(&s, &["庚/v01/第1章", "庚/v02/第1章"]);
    assert_eq!(lists(&s, "庚"), ["chapter 第 1 卷: 1×1", "chapter 第 2 卷: 1×1"]);
}

#[test]
fn filed_chapters_follow_their_volume() {
    let (_t, s, scan) = novels();
    scan(&s, &["甲/第一卷/第一章", "甲/第一卷/第二章"]);
    let m: i64 = s.conn.query_row("SELECT id FROM media WHERE uri LIKE '%第一章.txt'", [], |r| r.get(0)).unwrap();
    s.save_reading(m, 1.0, 40.0, false).unwrap();
    scan(&s, &["甲/第二卷/第一章", "甲/第一卷/第三章", "甲/中文/第一卷/第一章"]);
    assert_eq!(lists(&s, "甲"), ["chapter 第 1 卷: 1×2 2×1 3×1", "chapter 第 2 卷: 1×1"]);
    assert_eq!(s.play_context(m).unwrap().resume_at, 1.0);
    // Several volumes in the list so far.
    scan(&s, &["乙/第一卷/第一章", "乙/第二卷/第二章"]);
    assert_eq!(lists(&s, "乙"), ["chapter : 1×1 2×1"]);
    scan(&s, &["乙/第二卷/第一章", "乙/第一卷/第三章"]);
    assert_eq!(lists(&s, "乙"), ["chapter 第 1 卷: 1×1 3×1", "chapter 第 2 卷: 1×1 2×1"]);
    // Chapters without a volume, usually the newest, come last, whichever were there first.
    scan(&s, &["丙/Vol.01 Ch.001", "丙/Ch.009"]);
    scan(&s, &["丙/Vol.02 Ch.001"]);
    assert_eq!(lists(&s, "丙"), ["chapter 第 1 卷: 1×1", "chapter 第 2 卷: 1×1", "chapter : 9×1"]);
    scan(&s, &["丁/Vol.01 Ch.001", "丁/Vol.02 Ch.001"]);
    scan(&s, &["丁/Ch.009"]);
    assert_eq!(lists(&s, "丁"), ["chapter 第 1 卷: 1×1", "chapter 第 2 卷: 1×1", "chapter : 9×1"]);
}

/// Older versions filed "第一卷/01.txt" as volume 1, and chapters of all volumes in one list.
#[test]
fn libraries_from_before_volumes_had_chapters() {
    let (_t, s, scan) = novels();
    let as_volumes = || s.conn.execute("UPDATE seasons SET kind='volume' WHERE kind='chapter'", []).unwrap();
    scan(&s, &["甲/第一卷/01", "甲/第一卷/02"]);
    as_volumes();
    scan(&s, &["甲/第一卷/03"]);
    assert_eq!(lists(&s, "甲"), ["volume : 1×1 2×1 3×1"]);
    // An episode that holds files of two volumes stays as it is; what is new isn't mixed up again.
    scan(&s, &["乙/第一卷/第一章"]);
    let (ep, uri): (i64, String) = s.conn.query_row("SELECT episode_id, uri FROM media WHERE uri LIKE '%乙%'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    let other = PathBuf::from(uri.replace("第一卷", "第二卷"));
    put(&other, "第一章".as_bytes());
    s.attach_media(s.reading_media(&other, "text").unwrap().id, Some(ep)).unwrap();
    scan(&s, &["乙/第一卷/第二章", "乙/第二卷/第二章"]);
    assert_eq!(lists(&s, "乙"), ["chapter : 1×2", "chapter 第 1 卷: 2×1", "chapter 第 2 卷: 2×1"]);
}

#[test]
fn an_offline_folder_says_nothing_about_its_files() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("漫畫");
    let away = t.path().join("away");
    zip_of(&r.join("作品/第01巻.cbz"), &[("1.png", picture(8, 8))]);
    zip_of(&r.join("作品/第02巻.cbz"), &[("1.png", picture(8, 8))]);
    let s = store();
    let opt = ScanOptions { clean_missing: true, ..Default::default() };
    let scan = || scan_reading(&s, &[folder(&r, "comic")], &opt).unwrap();
    scan();
    std::fs::rename(&r, &away).unwrap();
    let rep = scan();
    assert_eq!((rep.missing, rep.cleaned, rep.errors.len()), (0, 0, 1), "unplugged");
    std::fs::create_dir(&r).unwrap();
    let rep = scan();
    assert_eq!((rep.missing, rep.cleaned, rep.errors.len()), (0, 0, 1), "nothing mounted");
    assert_eq!(volumes(&s, "作品"), ["volume/1/", "volume/2/"]);
    std::fs::remove_dir(&r).unwrap();
    std::fs::rename(&away, &r).unwrap();
    std::fs::remove_file(r.join("作品/第02巻.cbz")).unwrap();
    let rep = scan();
    assert_eq!((rep.missing, rep.cleaned), (1, 1), "really deleted");
}

#[test]
fn versions_filed_apart_can_be_joined() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("books");
    epub_of(&r.join("狼と香辛料 1.epub"), "狼と香辛料 1", "ja", &[("一", JA)]);
    epub_of(&r.join("狼與辛香料 1.epub"), "狼與辛香料 1", "zh", &[("一", ZH)]);
    let s = store();
    scan_reading(&s, &[folder(&r, "novel")], &Default::default()).unwrap();
    assert_eq!(titles(&s, "novel").len(), 2);
    let get = |title: &str| s.work_detail(s.conn.query_row("SELECT id FROM works WHERE title=?1", [title], |r| r.get(0)).unwrap()).unwrap();
    let (a, b) = (get("狼與辛香料"), get("狼と香辛料"));
    s.add_version(a.seasons[0].episodes[0].episode.id, b.seasons[0].episodes[0].media[0].id).unwrap();
    assert_eq!(titles(&s, "novel"), ["狼與辛香料"], "the emptied work is gone");
    assert_eq!(get("狼與辛香料").work.title_alt, ["狼と香辛料"]);
    // The next volume finds its way by the alternative title.
    epub_of(&r.join("狼と香辛料 2.epub"), "狼と香辛料 2", "ja", &[("一", JA)]);
    scan_reading(&s, &[folder(&r, "novel")], &Default::default()).unwrap();
    assert_eq!(volumes(&s, "狼與辛香料"), ["volume/1/", "volume/2/"]);
}

#[test]
fn files_illustrations() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("pics");
    for n in ["12345678_p0.png", "12345678_p1.png", "12345678_p2.png", "sunset.png", "星空_87654321_p0.png"] {
        put(&r.join("Artist A").join(n), &picture(30, 20));
    }
    put(&r.join("loose.png"), &picture(20, 30));
    let s = store();
    let old = links::add(&s, &json!({ "url": "https://www.pixiv.net/artworks/87654321", "title": "我的收藏" })).unwrap();
    let f = ReadFolder { sub: "artist".into(), ..folder(&r, "illustration") };
    let rep = scan_reading(&s, &[f.clone()], &Default::default()).unwrap();
    assert_eq!((rep.scanned, rep.errors.len()), (4, 0));
    assert_eq!(titles(&s, "illustration"), ["loose", "Pixiv 12345678", "sunset", "我的收藏"]);
    let d = s.work_detail(old["workId"].as_i64().unwrap()).unwrap();
    assert_eq!(d.seasons[0].episodes[0].media.iter().map(|m| m.source.as_str()).collect::<Vec<_>>(), ["local", "web"], "the saved link got its picture");
    let set: i64 = s.conn.query_row("SELECT id FROM works WHERE title='Pixiv 12345678'", [], |r| r.get(0)).unwrap();
    let d = s.work_detail(set).unwrap();
    assert_eq!((d.creators[0].creator.name.as_str(), d.creators[0].role.as_str(), d.work.watch_status.as_str()), ("Artist A", "artist", "none"));
    let shelf = Shelf::new(t.path().join("cache"));
    let m = &d.seasons[0].episodes[0].media[0];
    let Book::Pages(p) = &*shelf.book(m).unwrap() else { panic!() };
    assert_eq!((p.len(), p.pages[1].w, p.pages[1].h), (3, 30, 20));
    // Many at once: tag, artist, original.
    let ids: Vec<i64> = s.conn.prepare("SELECT id FROM works").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    let anime = s.create_work("anime", "Frieren").unwrap();
    s.bulk(&ids, &json!({ "addTag": "風景", "origin": { "originId": anime.id } })).unwrap();
    let d = s.work_detail(anime.id).unwrap();
    assert_eq!(d.doujins.len(), ids.len());
    // Looking at a picture doesn't change where it is filed, nor "continue".
    s.save_reading(m.id, 2.0, 3.0, true).unwrap();
    assert_eq!(s.get_work(set).unwrap().watch_status, "none");
    assert!(s.continue_watching(10).unwrap().is_empty());
    s.bulk(&ids, &json!({ "delete": true })).unwrap();
    assert_eq!(scan_reading(&s, &[f], &Default::default()).unwrap().added, 0, "removed pictures stay removed");
    // One work per folder.
    let s = store();
    scan_reading(&s, &[ReadFolder { group: "folder".into(), ..folder(&r, "illustration") }], &Default::default()).unwrap();
    assert_eq!(titles(&s, "illustration"), ["Artist A", "pics"]);
}

#[test]
fn progress_bookmarks_and_prefs() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("c");
    zip_of(&r.join("A/A 1.cbz"), &(0..10).map(|_| ("x", vec![])).take(0).chain([("1.png", picture(9, 9)), ("2.png", picture(9, 9))]).collect::<Vec<_>>());
    zip_of(&r.join("A/A 2.cbz"), &[("1.png", picture(9, 9))]);
    let s = store();
    scan_reading(&s, &[folder(&r, "comic")], &Default::default()).unwrap();
    let w = s.list_works(&Default::default()).unwrap().remove(0);
    let d = s.work_detail(w.id).unwrap();
    let (m1, m2) = (d.seasons[0].episodes[0].media[0].id, d.seasons[0].episodes[1].media[0].id);
    assert_eq!(d.next_up, Some(m1));
    s.save_reading(m1, 1.0, 40.0, false).unwrap();
    assert_eq!(s.get_work(w.id).unwrap().watch_status, "watching");
    let c = s.play_context(m1).unwrap();
    assert_eq!((c.resume_at, c.next_media_id), (1.0, Some(m2)));
    assert_eq!(s.continue_watching(5).unwrap()[0].format, "pages");
    // 95 % of the pages is not the end; only the Reader says when it is.
    assert!(!s.save_reading(m1, 38.0, 40.0, false).unwrap().finished);
    assert!(s.save_reading(m1, 39.0, 40.0, true).unwrap().finished);
    assert_eq!(s.play_context(m1).unwrap().resume_at, 0.0, "finished: from the start again");
    assert_eq!(s.work_detail(w.id).unwrap().next_up, Some(m2));

    assert_eq!(s.toggle_bookmark(m1, 5.0, "跨頁").unwrap().len(), 1);
    assert_eq!(s.toggle_bookmark(m1, 5.0, "").unwrap().len(), 0);
    s.set_reader_prefs(w.id, &json!({ "dir": "ltr", "mode": "scroll" })).unwrap();
    assert_eq!(s.set_reader_prefs(w.id, &json!({ "mode": null })).unwrap(), json!({ "dir": "ltr" }));
    assert!(s.set_reader_prefs(w.id, &json!({ "dir": "up" })).is_err());
    assert!(s.set_reader_prefs(w.id, &json!({ "evil": 1 })).is_err());

    let ep = d.seasons[0].episodes[0].episode.id;
    s.add_comment("episode", ep, "這頁好看 @p3 @12:34", None).unwrap();
    let marks = s.timeline_marks(m1).unwrap();
    assert_eq!(marks.iter().map(|m| m.start_ms).collect::<Vec<_>>(), [3], "pages, not times");
}

#[test]
fn hostile_archives() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("bad.cbz");
    zip_of(&p, &[("../../evil.png", picture(5, 5)), ("/abs.png", picture(5, 5)), ("__MACOSX/._1.png", vec![1]), ("run.exe", vec![0]), ("ok.png", picture(5, 5)), ("broken.png", vec![1, 2, 3])]);
    let cache = t.path().join("cache");
    let b = Pages::open(&p, &cache).unwrap();
    assert_eq!(b.len(), 4, "images only");
    for i in 0..b.len() {
        b.read(i).unwrap();
    }
    assert!(b.read(99).is_err());
    assert!(!cache.exists() && !t.path().join("evil.png").exists(), "nothing is written to disk");
    // A zip bomb is cut off at the page limit instead of filling the memory.
    zip_of(&p, &[("1.png", vec![0u8; pages::MAX_PAGE as usize + 10])]);
    assert!(std::fs::metadata(&p).unwrap().len() < 1 << 20);
    assert!(Pages::open(&p, &cache).unwrap().read(0).is_err());
    // An image that claims to be enormous gets no thumbnail and no allocation.
    let mut png = picture(4, 4);
    png[16..24].copy_from_slice(&[0x7f, 0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff]);
    assert!(pages::thumbnail(&png, 100).is_none());
    std::fs::write(&p, b"not a zip").unwrap();
    assert!(Pages::open(&p, &cache).is_err());

    // Scripts and handlers in a book are gone; its pictures can only come from inside it.
    let e = t.path().join("x.epub");
    epub_of(&e, "x", "ja", &[("一", "<img src=\"../../../../etc/passwd\"/><img src=\"../img/cover.png\" onload=\"alert(1)\"/>こんにちは<script>alert(1)</script>"), ("二", JA)]);
    let b = TextBook::open(&e).unwrap();
    let all = json!(b.blocks.iter().map(|b| b.json()).collect::<Vec<_>>()).to_string();
    assert!(!all.contains("alert") && !all.contains("passwd") && !all.contains('<'), "{all}");
    assert_eq!(b.images, ["OEBPS/img/cover.png"]);
    assert!(b.image(0).is_ok() && b.image(1).is_err());

    // Billion laughs in the contents file.
    let bomb = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;"><!ENTITY c "&b;&b;&b;&b;&b;&b;&b;&b;&b;&b;"><!ENTITY d "&c;&c;&c;&c;&c;&c;&c;&c;&c;&c;"><!ENTITY e "&d;&d;&d;&d;&d;&d;&d;&d;&d;&d;"><!ENTITY f "&e;&e;&e;&e;&e;&e;&e;&e;&e;&e;"><!ENTITY g "&f;&f;&f;&f;&f;&f;&f;&f;&f;&f;"><!ENTITY h "&g;&g;&g;&g;&g;&g;&g;&g;&g;&g;">]><container><rootfile full-path="&h;"/></container>"#;
    zip_of(&e, &[("META-INF/container.xml", bomb.as_bytes().to_vec())]);
    let t0 = std::time::Instant::now();
    assert!(TextBook::open(&e).is_err());
    assert!(t0.elapsed().as_secs() < 5);
}

/// Mark every entry of a zip as encrypted, in both places a zip says so.
fn lock_zip(path: &Path) {
    let mut b = std::fs::read(path).unwrap();
    for i in 0..b.len() - 4 {
        match &b[i..i + 4] {
            b"PK\x03\x04" => b[i + 6] |= 1,
            b"PK\x01\x02" => b[i + 8] |= 1,
            _ => {}
        }
    }
    std::fs::write(path, b).unwrap();
}

#[test]
fn locked_zips_say_so() {
    let t = tempfile::tempdir().unwrap();
    let (p, cache) = (t.path().join("a.cbz"), t.path().join("cache"));
    zip_of(&p, &[("1.png", picture(5, 5)), ("2.png", picture(5, 5))]);
    let plain = std::fs::read(&p).unwrap();
    lock_zip(&p);
    let e = Pages::open(&p, &cache).unwrap_err().to_string();
    assert!(e.contains("密碼"), "{e}");
    // Packed in a way that can't be read here (LZMA).
    let mut b = plain;
    for i in 0..b.len() - 4 {
        match &b[i..i + 4] {
            b"PK\x03\x04" => b[i + 8] = 14,
            b"PK\x01\x02" => b[i + 10] = 14,
            _ => {}
        }
    }
    std::fs::write(&p, b).unwrap();
    let e = Pages::open(&p, &cache).unwrap_err().to_string();
    assert!(e.contains("壓縮方式"), "{e}");
    let p = t.path().join("a.epub");
    epub_of(&p, "x", "ja", &[("一", JA)]);
    lock_zip(&p);
    let e = TextBook::open(&p).err().unwrap().to_string();
    assert!(e.contains("密碼"), "{e}");
}

#[test]
fn avif_pages_have_a_size() {
    let mut b = b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf\0\0\0\0meta".to_vec();
    for (w, h) in [(512u32, 512u32), (2000, 1400)] {
        b.extend(b"\0\0\0\x14ispe\0\0\0\0");
        b.extend(w.to_be_bytes().into_iter().chain(h.to_be_bytes()));
    }
    let size = |b: &[u8]| pages::dimensions(std::io::Cursor::new(b));
    assert_eq!(size(&b), Some((2000, 1400)));
    b.extend(b"\0\0\0\x09irot\x01");
    assert_eq!(size(&b), Some((1400, 2000)));
    assert_eq!(size(b"\0\0\0\x1cftypavif"), None);
    assert_eq!(size(b"ispe"), None);
}

/// Hand-made pairs with one version survive pairs with another.
#[test]
fn pins_for_three_versions() {
    let t = tempfile::tempdir().unwrap();
    let s = store();
    let w = s.create_work("novel", "x").unwrap();
    let ep = |id: i64| s.conn.execute("UPDATE media SET episode_id=(SELECT id FROM episodes LIMIT 1) WHERE id=?1", [id]).unwrap();
    s.conn.execute("INSERT INTO seasons (work_id, number) VALUES (?1, 1)", [w.id]).unwrap();
    s.conn.execute("INSERT INTO episodes (season_id, number, created_at) VALUES ((SELECT id FROM seasons), 1, 1)", []).unwrap();
    let [ja, hant, hans] = ["ja.txt", "hant.txt", "hans.txt"].map(|n| {
        let id = s.reading_media(&t.path().join(n), "text").unwrap().id;
        ep(id);
        id
    });
    let between = |a: i64, b: i64| -> Vec<(usize, usize)> {
        let p = s.pins_between(&s.get_media(a).unwrap(), &s.get_media(b).unwrap()).unwrap();
        serde_json::from_str::<Pins>(&p).unwrap_or_default().pins
    };
    s.add_pin(hant, ja, 1, 2).unwrap();
    // As written by earlier versions of the app.
    let old: String = s.conn.query_row("SELECT align FROM media WHERE id=?1", [ja], |r| r.get(0)).unwrap();
    assert_eq!(old, format!(r#"{{"with":"{}","pins":[[1,2]]}}"#, s.get_media(hant).unwrap().uid));
    s.add_pin(hans, ja, 5, 6).unwrap();
    s.add_pin(hans, hant, 7, 8).unwrap();
    s.add_pin(ja, hant, 4, 3).unwrap();
    assert_eq!((between(hant, ja), between(ja, hant)), (vec![(1, 2), (3, 4)], vec![(2, 1), (4, 3)]));
    assert_eq!((between(hans, ja), between(hant, hans)), (vec![(5, 6)], vec![(8, 7)]));
    s.clear_pins(ja, hant).unwrap();
    assert!(between(hant, ja).is_empty());
    assert_eq!((between(ja, hans), between(hans, hant)), (vec![(6, 5)], vec![(7, 8)]));
    s.clear_pins(hans, ja).unwrap();
    assert_eq!(s.pins(ja).unwrap(), Pins::default());
}

fn tar() -> Option<&'static str> {
    let tar = if cfg!(windows) { r"C:\Windows\System32\tar.exe" } else { "bsdtar" };
    std::process::Command::new(tar).arg("--version").output().is_ok_and(|o| o.status.success()).then_some(tar)
}

/// The unpacked copy of an open book may be thrown away for others, or by hand; the book still opens.
#[test]
fn unpacked_books_stay_readable() {
    let Some(tar) = tar() else { return };
    let t = tempfile::tempdir().unwrap();
    let s = store();
    put(&t.path().join("1.png"), &picture(6, 9));
    put(&t.path().join("2.png"), &picture(6, 9));
    let books: Vec<Media> = (0..OPEN_BOOKS + 1)
        .map(|i| {
            let p = t.path().join(format!("{i}.cbt"));
            assert!(std::process::Command::new(tar).arg("-cf").arg(&p).arg("-C").arg(t.path()).args(["1.png", "2.png"]).status().unwrap().success());
            s.reading_media(&p, "pages").unwrap()
        })
        .collect();
    let shelf = Shelf::new(t.path().join("cache"));
    for m in &books[..OPEN_BOOKS] {
        shelf.picture(m, 0).unwrap();
    }
    shelf.picture(&books[0], 1).expect("the first of six");
    // It was read again just now, so another one goes.
    shelf.picture(&books[OPEN_BOOKS], 0).unwrap();
    let copies = || std::fs::read_dir(t.path().join("cache/unpacked")).unwrap().count();
    assert_eq!(copies(), OPEN_BOOKS);
    assert!(lock(&shelf.books).iter().all(|b| matches!(&*b.1, Book::Pages(p) if p.still_there())));
    for m in &books {
        shelf.picture(m, 1).unwrap();
    }
    std::fs::remove_dir_all(t.path().join("cache")).unwrap();
    shelf.picture(&books[OPEN_BOOKS], 1).expect("unpacked again");
}

#[test]
fn locked_7z_and_rar_say_so() {
    if tar().is_none() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let cache = t.path().join("cache");
    let bytes = |hex: &str| -> Vec<u8> { (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect() };
    // One picture, packed with AES; then the same with its name hidden too.
    let content = "377abcaf271c0004f273539e100000000000000036000000000000002ad7f17f5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a0104060001091000070b0100012406f107010213000c10000800000501110d0031002e0070006e006700000015060100200000000000";
    let header = "377abcaf271c0004be7b894c100000000000000018000000000000000b2d928a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a17060001091000070b0100012406f107010213000c100000";
    put(&t.path().join("a.cb7"), &bytes(content));
    put(&t.path().join("b.7z"), &bytes(header));
    // Many a cbr is a zip in truth.
    zip_of(&t.path().join("c.cbr"), &[("1.png", picture(5, 5))]);
    lock_zip(&t.path().join("c.cbr"));
    for n in ["a.cb7", "b.7z", "c.cbr"] {
        let e = Pages::open(&t.path().join(n), &cache).unwrap_err().to_string();
        assert!(e.contains("加了密碼"), "{n}: {e}");
    }
    assert_eq!(std::fs::read_dir(cache.join("unpacked")).unwrap().count(), 0, "nothing left behind");
}

/// rar/7z/tar go through the system's bsdtar; skipped where it isn't installed.
#[test]
fn unpacks_with_tar() {
    let Some(tar) = tar() else { return };
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("src");
    put(&src.join("ch1/2.png"), &picture(6, 9));
    put(&src.join("ch1/10.png"), &picture(6, 9));
    let p = t.path().join("葬送のフリーレン.cbt");
    // Named plainly and moved: the test is about reading, not about how tar takes Japanese arguments.
    let plain = t.path().join("a.tar");
    assert!(std::process::Command::new(tar).arg("-cf").arg(&plain).arg("-C").arg(&src).arg(".").status().unwrap().success());
    std::fs::rename(&plain, &p).unwrap();
    let cache = t.path().join("cache");
    let b = Pages::open(&p, &cache).unwrap();
    assert_eq!((b.len(), b.pages[0].name.as_str()), (2, "2.png"));
    b.read(1).unwrap();
    std::fs::write(&p, b"garbage").unwrap();
    assert!(Pages::open(&p, &cache).is_err());
}

#[test]
fn syncs_reading_data() {
    let t = tempfile::tempdir().unwrap();
    let r = t.path().join("c");
    zip_of(&r.join("A/A 1.cbz"), &[("1.png", picture(9, 9))]);
    let (a, b) = (store(), store());
    scan_reading(&a, &[folder(&r, "comic")], &Default::default()).unwrap();
    let m: i64 = a.conn.query_row("SELECT id FROM media", [], |r| r.get(0)).unwrap();
    a.toggle_bookmark(m, 3.0, "here").unwrap();
    let w = a.list_works(&Default::default()).unwrap()[0].id;
    a.set_reader_prefs(w, &json!({ "mode": "scroll" })).unwrap();
    let send = |x: &Store, y: &Store| y.sync_apply(&serde_json::from_str(&serde_json::to_string(&x.sync_export(0).unwrap()).unwrap()).unwrap()).unwrap();
    send(&a, &b);
    let bm: i64 = b.conn.query_row("SELECT id FROM media", [], |r| r.get(0)).unwrap();
    assert_eq!(b.get_media(bm).unwrap().format, "pages");
    assert_eq!(b.bookmarks(bm).unwrap()[0].label, "here");
    assert_eq!(b.list_works(&Default::default()).unwrap()[0].title, "A");
    b.toggle_bookmark(bm, 3.0, "").unwrap();
    b.toggle_bookmark(bm, 7.0, "later").unwrap();
    send(&b, &a);
    assert_eq!(a.bookmarks(m).unwrap().iter().map(|b| b.position).collect::<Vec<_>>(), [7.0]);
    assert_eq!(a.get_work(w).unwrap().reader["mode"], "scroll");
    assert!(send(&a, &b).created == 0);
    // Rows from a device that doesn't know the new fields yet.
    let mut batch = a.sync_export(0).unwrap();
    for r in &mut batch.rows {
        for f in ["format", "lang", "align", "hidden", "reader"] {
            r.f.remove(f);
        }
    }
    let c = store();
    c.sync_apply(&batch).unwrap();
    assert_eq!(c.list_works(&Default::default()).unwrap().len(), 1);
}

/// A library from before the Reader (schema 5) opens with everything in it and a copy beside it.
#[test]
fn upgrade_from_v5() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("library.db");
    {
        let c = db::create_old(&path, 5).unwrap();
        c.execute_batch(
            "INSERT INTO works (id, kind, title, watch_status, favorite, doujin, created_at, updated_at) VALUES (7, 'anime', 'Frieren', 'watching', 1, 0, 1000, 2000), (8, 'comic', 'Frieren', 'inbox', 0, 1, 1000, 2000);
             INSERT INTO work_keys VALUES (7, 'frieren'), (8, 'frieren');
             INSERT INTO seasons (id, work_id, number) VALUES (5, 7, 1);
             INSERT INTO episodes (id, season_id, number, created_at) VALUES (11, 5, 1, 1000);
             INSERT INTO media (id, episode_id, source, uri, added_at, uid) VALUES (21, 11, 'local', 'D:\\F 01.mkv', 1000, 'm21');
             INSERT INTO progress (media_id, position, duration, finished, play_count, updated_at) VALUES (21, 300, 1440, 0, 1, 1500);
             INSERT INTO comments (id, target_type, target_id, body, created_at, updated_at) VALUES (31, 'episode', 11, '@00:10', 1500, 1500);
             INSERT INTO comment_anchors VALUES (31, 10000, NULL);",
        )
        .unwrap();
    }
    let s = Store::new(db::open(&path).unwrap());
    let e = &s.work_detail(7).unwrap().seasons[0].episodes[0];
    assert_eq!((e.progress.as_ref().unwrap().position, e.comment_count, e.media[0].format.as_str()), (300.0, 1, ""));
    assert_eq!(s.timeline_marks(21).unwrap()[0].start_ms, 10000, "old anchors are times");
    assert_eq!(e.media[0].uid, "m21");
    let old = rusqlite::Connection::open(t.path().join("library-backup-v5.db")).unwrap();
    assert_eq!(old.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 5);
    // The comic that was already there by hand gets the files.
    zip_of(&t.path().join("c/Frieren 1.cbz"), &[("1.png", picture(9, 9))]);
    scan_reading(&s, &[folder(&t.path().join("c"), "comic")], &Default::default()).unwrap();
    assert_eq!(s.work_detail(8).unwrap().seasons[0].episodes.len(), 1);
}
