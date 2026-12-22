use super::*;
use acgnm_core::model::WorkFilter;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;

struct TestHost(PathBuf);
impl Host for TestHost {
    fn asset(&self, path: &str) -> Option<Vec<u8>> {
        match path {
            "remote/index.html" => Some(b"<!doctype html>remote".to_vec()),
            "remote/js/api.js" => Some(b"remote api".to_vec()),
            "js/util.js" => Some(b"util".to_vec()),
            "index.html" => Some(b"desktop".to_vec()),
            _ => None,
        }
    }
    fn covers_dir(&self) -> PathBuf {
        self.0.join("covers")
    }
    fn shelf(&self) -> Arc<Shelf> {
        Arc::new(Shelf::new(self.0.join("cache")))
    }
    fn settings(&self) -> Value {
        json!({ "player.resume": true })
    }
    fn changed(&self, _: &str) {}
    fn devices_changed(&self) {}
}

struct Env {
    dir: tempfile::TempDir,
    share: Share,
    store: Arc<Mutex<Store>>,
    port: u16,
    media: i64,
    episode: i64,
    work: i64,
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}
impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|l| l.split_once(": ").filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_string()))
    }
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir_all(d.join("Anime")).unwrap();
        std::fs::create_dir_all(d.join("covers")).unwrap();
        let video: Vec<u8> = (0..1_000_003u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(d.join("Anime/Frieren - 01.mp4"), &video).unwrap();
        std::fs::write(d.join("private.mp4"), b"loose file").unwrap();
        std::fs::write(d.join("secret.txt"), b"top secret").unwrap();
        std::fs::write(d.join("covers/w1-1.jpg"), b"jpeg").unwrap();
        let db = d.join("library.db");
        let s = Store::new(db::open(&db).unwrap());
        acgnm_core::scan::scan_folders(&s, &[d.join("Anime")], false).unwrap();
        let w = s.list_works(&WorkFilter::default()).unwrap()[0].id;
        let ev = s.work_detail(w).unwrap().seasons[0].episodes[0].clone();
        let store = Arc::new(Mutex::new(s));
        let share = Share::new(Arc::new(TestHost(d.to_path_buf())), store.clone(), db);
        let port = share.start(0).unwrap();
        Env { share, store, port, media: ev.media[0].id, episode: ev.episode.id, work: w, dir }
    }

    fn raw(&self, req: String, body: &[u8]) -> Reply {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let _ = s.write_all(body); // the server may refuse before reading everything
        let mut out = vec![];
        let _ = s.read_to_end(&mut out);
        let at = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(out.len());
        let head = String::from_utf8_lossy(&out[..at]).to_string();
        let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        Reply { status, head, body: out.get(at + 4..).unwrap_or(&[]).to_vec() }
    }
    fn get(&self, path: &str, token: &str, extra: &str) -> Reply {
        self.raw(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nCookie: a=b; {COOKIE}={token}\r\n{extra}\r\n", self.port), b"")
    }
    fn post_with(&self, path: &str, token: &str, body: &Value, headers: &str) -> Reply {
        let b = body.to_string();
        self.raw(
            format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\nCookie: {COOKIE}={token}\r\nContent-Length: {}\r\n{headers}\r\n", self.port, b.len()),
            b.as_bytes(),
        )
    }
    fn post(&self, path: &str, token: &str, body: Value) -> Reply {
        self.post_with(path, token, &body, "Content-Type: application/json\r\nX-Acgnm: 1\r\n")
    }
    fn call(&self, token: &str, method: &str, args: Value) -> Reply {
        self.post("/api/call", token, json!({ "method": method, "args": args }))
    }
    fn pair(&self) -> String {
        let code = {
            let p = Pairing::new();
            let c = p.code.clone();
            *lock(&self.share.pairing) = Some(p);
            c
        };
        let r = self.post("/api/pair", "", json!({ "code": code, "name": "測試平板" }));
        assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
        let c = r.header("set-cookie").unwrap();
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict"));
        c.split(';').next().unwrap().split_once('=').unwrap().1.to_string()
    }
}

#[test]
fn a_new_name_reaches_the_device_at_once() {
    let e = Env::new();
    let t = e.pair();
    assert_eq!(e.call(&t, "app.info", json!({})).json()["device"], "測試平板");
    let id = e.share.status().unwrap()["devices"][0]["id"].as_i64().unwrap();
    e.share.rename(id, " 客廳平板 ").unwrap();
    assert_eq!(e.call(&t, "app.info", json!({})).json()["device"], "客廳平板");
    assert_eq!(e.share.status().unwrap()["devices"][0]["name"], "客廳平板");
}

#[test]
fn nothing_without_pairing() {
    let e = Env::new();
    for token in ["", "0000", &"0".repeat(64)] {
        for p in [format!("/media/{}/file", e.media), format!("/media/{}/info", e.media), format!("/media/{}/subs", e.media), "/cover/w1-1.jpg".into(), "/api/rev".into()] {
            let r = e.get(&p, token, "");
            assert_eq!(r.status, 401, "{p}");
        }
        assert_eq!(e.call(token, "home", json!({})).status, 401);
        assert_eq!(e.call(token, "comments.add", json!({ "type": "work", "id": e.work, "body": "x" })).status, 401);
    }
    assert_eq!(e.get("/api/hello", "", "").json()["paired"], false);
    // The start page and scripts are public, and the tablet gets its own versions.
    assert_eq!(e.get("/", "", "").body, b"<!doctype html>remote");
    assert_eq!(e.get("/js/api.js", "", "").body, b"remote api");
    assert_eq!(e.get("/js/util.js", "", "").body, b"util");
    assert!(e.get("/", "", "").header("content-security-policy").unwrap().contains("frame-ancestors 'none'"));
}

#[test]
fn pairing_codes() {
    let e = Env::new();
    let try_code = |c: &str| e.post("/api/pair", "", json!({ "code": c, "name": "x" })).status;
    assert_eq!(try_code("123456"), 403, "no window open");
    let mut p = Pairing::new();
    p.code = "123456".into();
    *lock(&e.share.pairing) = Some(p);
    for _ in 0..5 {
        assert_eq!(try_code("000000"), 403);
    }
    assert_eq!(try_code("123456"), 403, "window closes after 5 wrong codes");
    let mut p = Pairing::new();
    p.code = "123456".into();
    p.until = Instant::now() - Duration::from_secs(1);
    *lock(&e.share.pairing) = Some(p);
    assert_eq!(try_code("123456"), 403, "expired");
    // Typed with a space, as it is shown; and once only.
    let mut p = Pairing::new();
    p.code = "123456".into();
    *lock(&e.share.pairing) = Some(p);
    assert_eq!(try_code("123 456"), 200);
    assert_eq!(try_code("123456"), 403);
    // The secret in the QR code works too.
    let p = Pairing::new();
    let secret = p.secret.clone();
    *lock(&e.share.pairing) = Some(p);
    assert_eq!(try_code(&secret), 200);
    // Tokens aren't readable from the database.
    let token = e.pair();
    let bytes = std::fs::read(e.dir.path().join("library.db-wal")).unwrap();
    assert!(!bytes.windows(token.len()).any(|w| w == token.as_bytes()));
}

#[test]
fn revoke_restart_and_stop() {
    let e = Env::new();
    let (a, b) = (e.pair(), e.pair());
    assert_eq!(e.get("/api/rev", &a, "").status, 200);
    // Pairing survives switching sharing off and on.
    e.share.stop();
    assert!(TcpStream::connect(("127.0.0.1", e.port)).is_err());
    let e = Env { port: e.share.start(0).unwrap(), ..e };
    assert_eq!(e.get("/api/rev", &a, "").status, 200);
    let ticket = e.call(&a, "media.ticket", json!({ "mediaId": e.media })).json()["path"].as_str().unwrap().to_string();
    assert_eq!(e.get(&ticket, "", "").status, 200);
    // A stream in progress is cut off.
    let mut s = TcpStream::connect(("127.0.0.1", e.port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(s, "GET /media/{}/file HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: {COOKIE}={a}\r\n\r\n", e.media, e.port).unwrap();
    let mut buf = [0u8; 1000];
    s.read_exact(&mut buf).unwrap();
    let id = e.share.status().unwrap()["devices"].as_array().unwrap().iter().map(|d| d["id"].as_i64().unwrap()).min().unwrap();
    e.share.revoke(id).unwrap();
    assert_eq!(e.get("/api/rev", &a, "").status, 401);
    assert_eq!(e.get(&ticket, "", "").status, 404);
    assert_eq!(e.get("/api/rev", &b, "").status, 200, "the other device is not affected");
    // A device can also unpair itself.
    assert_eq!(e.call(&b, "unpair", json!({})).status, 200);
    assert_eq!(e.get("/api/rev", &b, "").status, 401);
}

#[test]
fn other_websites_get_nowhere() {
    let e = Env::new();
    let t = e.pair();
    let body = json!({ "method": "works.update", "args": { "id": e.work, "patch": { "favorite": true } } });
    let ok = "Content-Type: application/json\r\nX-Acgnm: 1\r\n";
    // CSRF: a form post, a missing header, a foreign origin, a cross-site fetch.
    for h in [
        "Content-Type: text/plain\r\nX-Acgnm: 1\r\n".to_string(),
        "Content-Type: application/json\r\n".to_string(),
        format!("{ok}Origin: http://evil.example\r\n"),
        format!("{ok}Origin: null\r\n"),
        format!("{ok}Origin: http://127.0.0.1:1\r\n"),
        format!("{ok}Sec-Fetch-Site: cross-site\r\n"),
        format!("{ok}Sec-Fetch-Site: same-site\r\n"),
    ] {
        assert_eq!(e.post_with("/api/call", &t, &body, &h).status, 403, "{h}");
    }
    assert!(!e.store.lock().unwrap().get_work(e.work).unwrap().favorite);
    let own = format!("{ok}Origin: http://127.0.0.1:{}\r\nSec-Fetch-Site: same-origin\r\n", e.port);
    assert_eq!(e.post_with("/api/call", &t, &body, &own).status, 200);
    // No CORS permission is ever given, and other methods don't exist.
    let r = e.raw(format!("OPTIONS /api/call HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: http://evil.example\r\nConnection: close\r\n\r\n", e.port), b"");
    assert_eq!(r.status, 405);
    assert!(r.header("access-control-allow-origin").is_none());
    // DNS rebinding: right address, wrong name.
    for host in ["evil.example".to_string(), format!("evil.example:{}", e.port), "127.0.0.1".into(), format!("localhost:{}", e.port)] {
        let r = e.raw(format!("GET /media/{}/file HTTP/1.1\r\nHost: {host}\r\nCookie: {COOKIE}={t}\r\nConnection: close\r\n\r\n", e.media), b"");
        assert_eq!(r.status, 421, "{host}");
    }
}

#[test]
fn streaming_with_ranges() {
    let e = Env::new();
    let t = e.pair();
    let file = std::fs::read(e.dir.path().join("Anime/Frieren - 01.mp4")).unwrap();
    let url = format!("/media/{}/file", e.media);
    let r = e.get(&url, &t, "");
    assert_eq!((r.status, r.body.len()), (200, file.len()));
    assert_eq!(r.body, file);
    assert_eq!(r.header("accept-ranges").unwrap(), "bytes");
    assert_eq!(r.header("content-type").unwrap(), "video/mp4");
    let etag = r.header("etag").unwrap();
    for (h, a, b) in [("bytes=0-", 0, 1_000_002), ("bytes=0-0", 0, 0), ("bytes=300000-900000", 300_000, 900_000), ("bytes=-10", 999_993, 1_000_002), ("bytes=999999-9999999", 999_999, 1_000_002)] {
        let r = e.get(&url, &t, &format!("Range: {h}\r\n"));
        assert_eq!(r.status, 206, "{h}");
        assert_eq!(r.header("content-range").unwrap(), format!("bytes {a}-{b}/1000003"));
        assert_eq!(r.header("content-length").unwrap(), (b - a + 1).to_string());
        assert_eq!(r.body, file[a..=b], "{h}");
    }
    let r = e.get(&url, &t, "Range: bytes=2000000-\r\n");
    assert_eq!((r.status, r.header("content-range").unwrap().as_str()), (416, "bytes */1000003"));
    assert_eq!(e.get(&url, &t, &format!("Range: bytes=5-9\r\nIf-Range: {etag}\r\n")).status, 206);
    assert_eq!(e.get(&url, &t, "Range: bytes=5-9\r\nIf-Range: \"old\"\r\n").status, 200);
    let r = e.raw(format!("HEAD {url} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: {COOKIE}={t}\r\nConnection: close\r\n\r\n", e.port), b"");
    assert_eq!((r.status, r.body.len(), r.header("content-length").unwrap().as_str()), (200, 0, "1000003"));
    assert!(e.share.is_streaming());
}

#[test]
fn only_library_files_can_be_read() {
    let e = Env::new();
    let t = e.pair();
    let d = e.dir.path();
    let (loose, text, detached) = {
        let s = e.store.lock().unwrap();
        let loose = s.get_or_create_media("local", &d.join("private.mp4").to_string_lossy(), "").unwrap().id;
        s.save_progress(loose, 10.0, Some(100.0)).unwrap();
        // Even if a wrong record got into the library, only video files are served.
        let text = s.get_or_create_media("local", &d.join("secret.txt").to_string_lossy(), "").unwrap().id;
        s.attach_media(text, Some(e.episode)).unwrap();
        let web = s.get_or_create_media("url", "https://example.com/a.mp4", "").unwrap().id;
        s.attach_media(web, Some(e.episode)).unwrap();
        (loose, text, web)
    };
    for id in [loose, text, detached, 9999, -1] {
        for what in ["file", "info", "subs"] {
            let r = e.get(&format!("/media/{id}/{what}"), &t, "");
            assert!(r.status >= 400, "{id}/{what}: {}", r.status);
            assert!(!String::from_utf8_lossy(&r.body).contains(&*d.to_string_lossy()));
        }
        assert_ne!(e.call(&t, "media.ticket", json!({ "mediaId": id })).status, 200);
    }
    assert_ne!(e.call(&t, "player.context", json!({ "mediaId": loose })).status, 200);
    assert_ne!(e.call(&t, "progress.save", json!({ "mediaId": loose, "position": 1.0 })).status, 200);
    for p in [
        "/media/../secret.txt", "/media/1/../../secret.txt", "/cover/../secret.txt", "/cover/..%2fsecret.txt", "/cover/%2e%2e/secret.txt", "/cover/..\\secret.txt", "/cover/C:secret.txt",
        "/cover/library.db", "/../secret.txt", "/js/../../secret.txt", "/remote/index.html/..", "//etc/passwd", "/t/x/../../secret.txt", "/library.db",
    ] {
        let r = e.get(p, &t, "");
        assert!(r.status >= 400, "{p}: {}", r.status);
        assert!(!r.body.windows(10).any(|w| w == b"top secret"));
    }
    assert_eq!(e.get("/cover/w1-1.jpg", &t, "").body, b"jpeg");
    // A ticket opens its one file and nothing else.
    let ticket = e.call(&t, "media.ticket", json!({ "mediaId": e.media })).json()["path"].as_str().unwrap().to_string();
    assert_eq!(e.get(&ticket, "", "Range: bytes=0-9\r\n").body.len(), 10);
    assert_eq!(e.get("/t/0123/video.mp4", "", "").status, 404);
}

#[test]
fn only_listed_methods_and_no_paths() {
    let e = Env::new();
    let t = e.pair();
    for m in [
        "settings.get", "settings.set", "library.addFolder", "library.removeFolder", "library.scan", "works.delete", "works.merge", "works.create", "works.pickCover", "seasons.delete", "episodes.delete",
        "episodes.addSource", "media.delete", "player.play", "player.open", "player.cmd", "player.set", "system.openPath", "system.reveal", "system.openUrl", "tools.updateYtdlp", "tracker.save",
        "tracker.itemAction", "online.import", "meta.apply", "share.set", "share.revoke", "tags.delete", "doujin.set", "nope", "",
    ] {
        assert_eq!(e.call(&t, m, json!({ "id": e.work, "path": "/", "key": "library.folders", "value": ["/"] })).status, 403, "{m}");
    }
    // Method lists stay in step with the library: everything offered exists.
    for m in remote::READ.iter().chain(remote::WRITE) {
        let err = e.call(&t, m, json!({ "id": e.work, "type": "work", "q": "x", "mediaId": e.media })).json()["error"].as_str().unwrap_or("").to_string();
        assert!(!err.contains("未知的 API"), "{m}: {err}");
    }
    assert_ne!(e.call(&t, "works.update", json!({ "id": e.work, "patch": { "cover": "../x" } })).status, 200);
    assert_ne!(e.call(&t, "works.update", json!({ "id": e.work, "patch": { "title": "x" } })).status, 200);
    let dir = e.dir.path().to_string_lossy().to_string();
    e.store.lock().unwrap().save_progress(e.media, 30.0, Some(100.0)).unwrap();
    for (m, a) in [("home", json!({})), ("works.get", json!({ "id": e.work })), ("player.context", json!({ "mediaId": e.media })), ("works.list", json!({})), ("app.info", json!({})), ("search", json!({ "q": "Frieren" }))] {
        let r = e.call(&t, m, a);
        assert_eq!(r.status, 200, "{m}");
        assert!(!String::from_utf8_lossy(&r.body).contains(&dir), "{m} shows a path");
    }
    let info = e.get(&format!("/media/{}/info", e.media), &t, "").json();
    assert_eq!(info["name"], "Frieren - 01.mp4");
}

#[test]
fn changes_reach_the_laptop_and_old_ones_do_not_win() {
    let e = Env::new();
    let t = e.pair();
    let rev = e.get("/api/rev", &t, "").json();
    assert_eq!(e.call(&t, "progress.save", json!({ "mediaId": e.media, "position": 600.5, "duration": 1440.0 })).status, 200);
    e.call(&t, "ratings.set", json!({ "type": "episode", "id": e.episode, "score": 8.7 }));
    e.call(&t, "comments.add", json!({ "type": "episode", "id": e.episode, "body": "平板留言 @10:00" }));
    assert_ne!(e.get("/api/rev", &t, "").json(), rev);
    let s = e.store.lock().unwrap();
    assert_eq!(s.get_progress(e.media).unwrap().unwrap().position, 600.5);
    assert_eq!(s.get_rating("episode", e.episode).unwrap(), Some(8.7));
    assert_eq!(s.timeline_marks(e.media).unwrap()[0].start_ms, 600_000);
    // Written here, seen there.
    s.add_comment("episode", e.episode, "筆電留言", None).unwrap();
    s.save_progress(e.media, 900.0, Some(1440.0)).unwrap();
    drop(s);
    let r = e.call(&t, "comments.list", json!({ "type": "episode", "id": e.episode })).json();
    assert_eq!(r.as_array().unwrap().len(), 2);
    assert_eq!(e.call(&t, "player.context", json!({ "mediaId": e.media })).json()["resumeAt"], 900.0);
    // The user's own "counts as watched" setting holds for the tablet too.
    e.store.lock().unwrap().rules.finish_percent = 60.0;
    assert_eq!(e.call(&t, "player.context", json!({ "mediaId": e.media })).json()["resumeAt"], 0.0);
    e.store.lock().unwrap().rules.finish_percent = 92.0;
    // A position kept on the tablet for ten minutes is older than what the laptop has.
    assert_eq!(e.call(&t, "progress.save", json!({ "mediaId": e.media, "position": 100.0, "age": 600 })).json()["ignored"], true);
    assert_eq!(e.store.lock().unwrap().get_progress(e.media).unwrap().unwrap().position, 900.0);
    for bad in [json!(-1), json!("x"), Value::Null] {
        assert_ne!(e.call(&t, "progress.save", json!({ "mediaId": e.media, "position": bad })).status, 200);
    }
}

#[test]
fn browsing_continues_while_the_laptop_is_busy() {
    let e = Env::new();
    let t = e.pair();
    let busy = e.store.lock().unwrap(); // like during a folder scan
    busy.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert_eq!(e.call(&t, "works.list", json!({})).status, 200);
    assert_eq!(e.get(&format!("/media/{}/file", e.media), &t, "Range: bytes=0-9\r\n").status, 206);
    busy.conn.execute_batch("COMMIT").unwrap();
}

#[test]
fn managing_devices_while_the_laptop_is_busy() {
    let e = Env::new();
    let (t, other) = (e.pair(), e.pair());
    let ids: Vec<i64> = [&t, &other].iter().map(|t| lock(&e.share.devices).by_token(t).unwrap().id).collect();
    let code = {
        let p = Pairing::new();
        let c = p.code.clone();
        *lock(&e.share.pairing) = Some(p);
        c
    };
    std::thread::scope(|s| {
        let busy = e.store.lock().unwrap(); // like during a folder scan
        let e = &e;
        let id = ids[0];
        let renamed = s.spawn(move || e.share.rename(id, "客廳").unwrap());
        let revoked = s.spawn(|| e.share.revoke(ids[1]).unwrap());
        let paired = s.spawn(move || e.post("/api/pair", "", json!({ "code": code, "name": "新平板" })).status);
        std::thread::sleep(Duration::from_millis(300)); // now all three wait for the library
        let free = e.share.devices.try_lock().is_ok(); // checked before asserting: a panic here would hang the scope
        let status = if free { e.call(&t, "works.list", json!({})).status } else { 0 };
        let out = if free { e.call(&other, "works.list", json!({})).status } else { 0 };
        drop(busy);
        renamed.join().unwrap();
        revoked.join().unwrap();
        assert_eq!(paired.join().unwrap(), 200);
        assert_eq!((free, status, out), (true, 200, 401), "requests go on, and the revoked device is out at once");
    });
    assert_eq!(e.call(&t, "app.info", json!({})).json()["device"], "客廳");
    assert_eq!(e.share.status().unwrap()["devices"].as_array().unwrap().len(), 2);
}

#[test]
fn oversized_and_broken_requests() {
    let e = Env::new();
    let t = e.pair();
    assert_ne!(e.post("/api/call", &t, json!({ "x": "a".repeat(300_000) })).status, 200);
    assert_eq!(e.raw(format!("POST /api/call HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nCookie: {COOKIE}={t}\r\nContent-Type: application/json\r\nX-Acgnm: 1\r\nContent-Length: 3\r\nConnection: close\r\n\r\n", e.port), b"{{{").status, 400);
    assert_eq!(e.get("/api/rev", &t, "").status, 200, "still alive");
    assert!(Path::new(&e.dir.path().join("library.db")).exists());
}

#[test]
fn qr_code_is_an_image() {
    let s = qr_svg("http://192.168.1.10:8730/#pair=0123456789abcdef0123456789abcdef").unwrap();
    assert!(s.starts_with("<svg") && s.len() > 1000);
}

/// A tiny comic without needing an image or zip library here: one folder of pictures.
#[test]
fn reads_books_and_pictures() {
    let e = Env::new();
    let png = {
        // 1×1 PNG
        let mut b = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89];
        b.extend([0, 0, 0, 13, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x56, 0xc7, 0x2f, 0x0d]);
        b.extend([0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82]);
        b
    };
    let d = e.dir.path();
    let vol = d.join("Comics/作品A/第1巻");
    std::fs::create_dir_all(&vol).unwrap();
    for n in 1..=3 {
        std::fs::write(vol.join(format!("{n}.png")), &png).unwrap();
    }
    let novel = d.join("Novels/作品B");
    std::fs::create_dir_all(&novel).unwrap();
    std::fs::write(novel.join("作品B 1.txt"), "第一章\n彼は静かに笑った。\nそして歩き出した。").unwrap();
    std::fs::write(d.join("loose.txt"), "秘密").unwrap();
    use acgnm_core::read::scan::{scan_reading, ReadFolder};
    let f = |p: &str, k: &str| ReadFolder { path: d.join(p), kind: k.into(), ..Default::default() };
    let (comic, text, loose, uid) = {
        let s = e.store.lock().unwrap();
        let r = scan_reading(&s, &[f("Comics", "comic"), f("Novels", "novel")], &Default::default()).unwrap();
        assert_eq!((r.added, r.errors.len()), (2, 0));
        let id = |f: &str| s.conn.query_row("SELECT id FROM media WHERE format=?1", [f], |r| r.get::<_, i64>(0)).unwrap();
        let (c, t) = (id("pages"), id("text"));
        let loose = s.reading_media(&d.join("loose.txt"), "text").unwrap();
        (c, t, loose, s.get_media(c).unwrap().uid)
    };
    let pages = [format!("/read/{comic}/page/0"), format!("/thumb/{uid}/0")];
    for p in &pages {
        assert_eq!(e.get(p, "", "").status, 401, "{p}");
    }
    let t = e.pair();
    for p in &pages {
        let r = e.get(p, &t, "");
        assert_eq!(r.status, 200, "{p}");
        assert!(r.header("content-type").unwrap().starts_with("image/"));
    }
    assert_eq!(e.get(&pages[0], &t, "").body, png);
    for p in [
        format!("/read/{comic}/page/3"),
        format!("/read/{comic}/page/-1"),
        format!("/read/{comic}/page/../../secret.txt"),
        format!("/read/{}/page/0", e.media),
        format!("/read/{}/page/0", loose.id),
        format!("/thumb/{}/0", loose.uid),
        "/thumb/../secret.txt/0".into(),
        "/thumb//0".into(),
    ] {
        assert_eq!(e.get(&p, &t, "").status, 404, "{p}");
    }
    let r = e.call(&t, "read.open", json!({ "mediaId": comic }));
    assert_eq!((r.status, r.json()["total"].as_i64()), (200, Some(3)));
    assert!(!String::from_utf8_lossy(&r.body).contains(&*d.to_string_lossy()), "no paths");
    let r = e.call(&t, "read.chapter", json!({ "mediaId": text, "chapter": 0 }));
    assert!(String::from_utf8_lossy(&r.body).contains("静かに笑った"));
    assert_eq!(e.call(&t, "read.search", json!({ "mediaId": text, "q": "歩き" })).json().as_array().unwrap().len(), 1);
    for (m, a) in [
        ("read.open", json!({ "mediaId": loose.id })),
        ("read.open", json!({ "mediaId": e.media })),
        ("read.chapter", json!({ "mediaId": text, "chapter": 0, "pairId": loose.id })),
        ("read.save", json!({ "mediaId": loose.id, "position": 1, "total": 2 })),
        ("bookmarks.toggle", json!({ "mediaId": loose.id, "position": 1 })),
    ] {
        assert_eq!(e.call(&t, m, a).status, 400, "{m}");
    }
    for m in ["read.addFolder", "read.removeFolder", "read.clearCache", "works.bulk", "links.add", "media.lang", "media.unhide"] {
        assert_eq!(e.call(&t, m, json!({})).status, 403, "{m}");
    }
    assert_eq!(e.call(&t, "read.save", json!({ "mediaId": comic, "position": 2, "total": 3, "finished": true })).json()["finished"], true);
    assert_eq!(e.call(&t, "read.save", json!({ "mediaId": comic, "position": 0, "total": 3, "age": 600 })).json()["ignored"], true, "older than what is there");
    assert_eq!(e.call(&t, "bookmarks.toggle", json!({ "mediaId": comic, "position": 1 })).json().as_array().unwrap().len(), 1);
    let w = e.call(&t, "works.list", json!({ "filter": { "kind": "comic" } })).json()[0]["id"].clone();
    assert_eq!(e.call(&t, "read.prefs", json!({ "workId": w, "prefs": { "mode": "scroll" } })).json()["mode"], "scroll");
}

/// Even if a request is still being worked on, stopping lets go of the library file.
#[test]
fn stopping_releases_the_library() {
    let e = Env::new();
    let busy = lock(&e.share.running).as_ref().unwrap().state.upgrade().unwrap();
    lock(&busy.reader).sync_seq().unwrap();
    e.share.stop();
    db::close(&mut lock(&e.store).conn).unwrap();
    assert!(!e.dir.path().join("library.db-wal").exists());
}
