//! ACGNM Hub from the command line, for scripts and agents: one method of the app's API per call (or many with
//! `batch`), JSON in and JSON out. Reads by default; `--write` allows changes and first makes a backup.
//! See docs/CLI.md.

mod methods;

use acgnm_core::api::{arg, dispatch, dispatch_online, opt};
use acgnm_core::meta::RateLimited;
use acgnm_core::provider::{Providers, Tools};
use acgnm_core::tracker::{self, Subscription};
use acgnm_core::{db, folders, parse, paths, settings, Store};
use anyhow::{anyhow, bail, Context, Result};
use rusqlite::types::ValueRef;
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const USAGE: &str = "\
用法：acgnm-cli [選項] <方法> [參數]
      acgnm-cli [選項] batch [檔案]

參數是一個 JSON 物件；寫 - 從 stdin 讀。batch 每行一個 {\"method\": …, \"args\": {…}}，
每行回一行 {\"ok\": true, \"result\": …}；遇到錯誤就停，前面成功的會保留。

  --write        允許修改（預設唯讀）。修改前先備份作品庫
  --data <資料夾> 作品庫的資料夾（裡面有 library.db）。預設找 app 的那一份
  --keep-going   batch 遇到錯誤時繼續做後面的

方法（* = 會修改，要加 --write；? = 可省略）：
";

/// Backups kept, and how long one serves the calls that follow it.
const BACKUPS: usize = 20;
const BACKUP_SERVES: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Options {
    write: bool,
    keep_going: bool,
    data: Option<PathBuf>,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(args, &mut std::io::stdout().lock()) {
        Ok(true) => {}
        Ok(false) => std::process::exit(1),
        Err(e) => {
            eprintln!("錯誤：{e:#}");
            std::process::exit(1);
        }
    }
}

/// Whether everything worked.
fn run(args: Vec<String>, out: &mut dyn Write) -> Result<bool> {
    let mut o = Options::default();
    let mut rest = vec![];
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--write" => o.write = true,
            "--keep-going" => o.keep_going = true,
            "--data" => o.data = Some(it.next().context("--data 後面要有資料夾")?.into()),
            "--help" | "-h" => rest.insert(0, "help".to_string()),
            _ if a.starts_with("--") => bail!("未知的選項 {a}"),
            _ => rest.push(a),
        }
    }
    let (method, param) = match rest.as_slice() {
        [] => ("help", None),
        [m] => (m.as_str(), None),
        [m, p] => (m.as_str(), Some(p.as_str())),
        _ => bail!("參數太多。JSON 有空白時要用引號包起來，或寫 - 從 stdin 讀"),
    };
    if method == "help" {
        write!(out, "{USAGE}")?;
        for m in methods::METHODS {
            let about = if m.about.is_empty() { String::new() } else { format!("\n      {}", m.about) };
            writeln!(out, "{} {}  {{{}}}{about}", if m.writes { "*" } else { " " }, m.name, m.args)?;
        }
        return Ok(true);
    }
    if method == "batch" {
        let text = match param {
            None | Some("-") => stdin()?,
            Some(f) => std::fs::read_to_string(f).with_context(|| format!("讀不到 {f}"))?,
        };
        // Everything is checked before anything is done.
        let calls = parse_batch(&text, o.write)?;
        let lib = Library::open(&o)?;
        let mut all_ok = true;
        for (line, method, args) in calls {
            let r = lib.call(&method, &args);
            let failed = r.is_err();
            let row = match r {
                Ok(v) => json!({ "ok": true, "result": v }),
                Err(e) => json!({ "ok": false, "line": line, "method": method, "error": format!("{e:#}") }),
            };
            writeln!(out, "{row}")?;
            all_ok &= !failed;
            if failed && !o.keep_going {
                break;
            }
        }
        lib.close()?;
        return Ok(all_ok);
    }
    check(method, o.write)?;
    let args = match param {
        None => json!({}),
        Some("-") => parse_args(&stdin()?)?,
        Some(q) if method == "sql" && !q.trim_start().starts_with('{') => json!({ "q": q }),
        Some(p) => parse_args(p)?,
    };
    if method == "parse" {
        writeln!(out, "{}", serde_json::to_string_pretty(&parse_name(&args)?)?)?;
        return Ok(true);
    }
    let lib = Library::open(&o)?;
    let r = lib.call(method, &args);
    lib.close()?;
    writeln!(out, "{}", serde_json::to_string_pretty(&r?)?)?;
    Ok(true)
}

fn stdin() -> Result<String> {
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s).context("stdin 不是 UTF-8")?;
    Ok(s)
}

fn parse_args(text: &str) -> Result<Value> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).context("參數不是正確的 JSON（可以改寫 - 從 stdin 讀，避開 shell 的引號規則）")?;
    if !v.is_object() {
        bail!("參數要是 JSON 物件");
    }
    Ok(v)
}

fn check(method: &str, write: bool) -> Result<()> {
    let m = methods::find(method).ok_or_else(|| anyhow!("沒有 {method} 這個方法。執行 acgnm-cli help 看全部"))?;
    if m.writes && !write {
        bail!("{method} 會修改作品庫，要加 --write");
    }
    Ok(())
}

fn parse_batch(text: &str, write: bool) -> Result<Vec<(usize, String, Value)>> {
    let mut calls = vec![];
    for (i, l) in text.trim_start_matches('\u{feff}').lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let one = || -> Result<(String, Value)> {
            let mut v = parse_args(l)?;
            let method: String = arg(&v, "method")?;
            check(&method, write)?;
            let args = v.get_mut("args").map(Value::take).unwrap_or(json!({}));
            if !args.is_object() {
                bail!("args 要是 JSON 物件");
            }
            Ok((method, args))
        };
        let (method, args) = one().with_context(|| format!("第 {} 行（什麼都還沒做）", i + 1))?;
        calls.push((i + 1, method, args));
    }
    Ok(calls)
}

fn parse_name(a: &Value) -> Result<Value> {
    let dirs = opt::<Vec<String>>(a, "dirs")?.unwrap_or_default();
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    Ok(serde_json::to_value(parse::parse_filename(&arg::<String>(a, "name")?, &dirs))?)
}

struct Library {
    store: Store,
    data: PathBuf,
    providers: Providers,
    write: bool,
}

/// The program's folder: this file is either next to the app or in its `bin` folder.
fn program_dir() -> PathBuf {
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    match dir.file_name() {
        Some(n) if n == "bin" => dir.parent().map(Path::to_path_buf).unwrap_or(dir),
        _ => dir,
    }
}

/// Where the app keeps the library when it isn't portable.
fn installed_data() -> Result<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    Ok(base.context("找不到使用者的資料夾，請用 --data 指定")?.join("app.acgnm.player"))
}

impl Library {
    fn open(o: &Options) -> Result<Self> {
        let program = program_dir();
        let data = match &o.data {
            Some(d) => std::path::absolute(d)?,
            None => paths::portable_data(&program).map_or_else(installed_data, Ok)?,
        };
        let file = data.join("library.db");
        // Only a folder that was named gets a new library: a wrong guess must not look like an empty one.
        let new = !file.exists();
        if new && !(o.write && o.data.is_some()) {
            bail!("這裡沒有作品庫：{}。先開一次 app，或用 --data 指定資料夾（加 --write 會在那裡建立新的）", file.display());
        }
        if !new {
            let conn = db::open_read_only(&file)?;
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if version != db::VERSION {
                bail!("作品庫是第 {version} 版，這個 acgnm-cli 用第 {} 版。{}", db::VERSION, if version < db::VERSION { "先用新版 app 開一次" } else { "請換成和 app 同一版的 acgnm-cli" });
            }
            if o.write {
                eprintln!("備份：{}", backup(&file, &data)?.display());
            }
        }
        let mut store = Store::new(if o.write { db::open(&file)? } else { db::open_read_only(&file)? });
        store.rules = settings::rules(&library_settings(&store)?);
        // `covers_dir` stays unset, so no cover file is deleted: a restored backup finds its pictures.
        let providers = Providers::new(Tools::discover(Some(&program.join("bin"))), &[data.join("plugins"), program.join("plugins")]);
        Ok(Library { store, data, providers, write: o.write })
    }

    fn close(mut self) -> Result<()> {
        if self.write {
            db::close(&mut self.store.conn)?;
        }
        Ok(())
    }

    /// AniList asks to slow down now and then; a batch waits for it.
    fn call(&self, method: &str, a: &Value) -> Result<Value> {
        for _ in 0..3 {
            match self.once(method, a) {
                Err(e) if e.is::<RateLimited>() => {
                    let secs = e.downcast::<RateLimited>().map_or(60, |r| r.0).min(120);
                    eprintln!("AniList 要求放慢，等 {secs} 秒…");
                    std::thread::sleep(Duration::from_secs(secs));
                }
                r => return r,
            }
        }
        self.once(method, a)
    }

    fn once(&self, method: &str, a: &Value) -> Result<Value> {
        let s = &self.store;
        let with = |f: &mut dyn FnMut(&Store)| f(s);
        let folder = || -> Result<PathBuf> {
            let p = std::path::absolute(arg::<PathBuf>(a, "path")?)?;
            if !p.is_dir() {
                bail!("找不到資料夾：{}", p.display());
            }
            Ok(p)
        };
        match method {
            "info" => {
                let works: i64 = s.conn.query_row("SELECT COUNT(*) FROM works", [], |r| r.get(0))?;
                Ok(json!({ "version": env!("CARGO_PKG_VERSION"), "libraryVersion": db::VERSION, "dataDir": self.data, "works": works }))
            }
            "sql" => sql(&s.conn, &arg::<String>(a, "q")?),
            "parse" => parse_name(a),
            "settings.get" => library_settings(s),
            "library.addFolder" => folders::add_videos(&with, &library_settings(s)?, folder()?),
            "read.addFolder" => {
                let f = serde_json::from_value(a.clone()).context("參數錯誤")?;
                folders::add_reading(&with, &library_settings(s)?, acgnm_core::read::scan::ReadFolder { path: folder()?, ..f })
            }
            "library.scan" => Ok(serde_json::to_value(folders::scan_all(&with, &library_settings(s)?, opt(a, "markNew")?.unwrap_or(true))?)?),
            "tracker.save" => {
                // What isn't given stays as it is, or is switched on for a new one.
                let given: Map<String, Value> = arg(a, "sub")?;
                let mut sub = match given.get("id").and_then(Value::as_i64).filter(|id| *id != 0) {
                    Some(id) => serde_json::to_value(s.get_subscription(id)?)?,
                    None => json!({ "enabled": true }),
                };
                sub.as_object_mut().context("sub")?.extend(given);
                Ok(serde_json::to_value(s.save_subscription(&serde_json::from_value::<Subscription>(sub).context("參數 sub 錯誤")?)?)?)
            }
            "tracker.preview" => {
                let rules = Subscription {
                    include_pattern: opt(a, "includePattern")?.unwrap_or_default(),
                    exclude_pattern: opt(a, "excludePattern")?.unwrap_or_default(),
                    ..Default::default()
                };
                let mut items = self.api(&with, method, a)?;
                for it in items.as_array_mut().into_iter().flatten() {
                    it["matched"] = json!(tracker::matches(&rules, it["title"].as_str().unwrap_or("")));
                }
                Ok(items)
            }
            _ => self.api(&with, method, a),
        }
    }

    fn api(&self, with: acgnm_core::read::WithStore, method: &str, a: &Value) -> Result<Value> {
        let covers = self.data.join("covers");
        if self.write {
            std::fs::create_dir_all(&covers)?;
        }
        dispatch_online(with, &self.providers, &covers, method, a)
            .or_else(|| dispatch(&self.store, method, a))
            .unwrap_or_else(|| Err(anyhow!("沒有 {method} 這個方法")))
    }
}

fn library_settings(s: &Store) -> Result<Value> {
    let known = settings::library_defaults();
    let mut stored = s.all_settings()?;
    stored.retain(|k, _| known.get(k).is_some());
    Ok(settings::merge(known, stored))
}

/// A copy of the library from before the changes. Calls that follow soon share one, so that a series of small
/// ones doesn't push out the copy from before them all.
fn backup(library: &Path, data: &Path) -> Result<PathBuf> {
    let dir = data.join("cli-backups");
    std::fs::create_dir_all(&dir)?;
    // The names sort by time.
    let mut have: Vec<PathBuf> = std::fs::read_dir(&dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "db")).collect();
    have.sort();
    if let Some(last) = have.last() {
        if last.metadata()?.modified()?.elapsed().is_ok_and(|t| t < BACKUP_SERVES) {
            return Ok(last.clone());
        }
    }
    let conn = Connection::open(library)?; // a read-only one can't copy
    conn.busy_timeout(Duration::from_secs(5))?;
    let name: String = conn.query_row("SELECT strftime('library-%Y%m%d-%H%M%S.db', 'now', 'localtime')", [], |r| r.get(0))?;
    let file = dir.join(name);
    // Under another name until it is complete.
    let part = file.with_extension("part");
    let _ = std::fs::remove_file(&part);
    conn.execute("VACUUM INTO ?1", [part.to_string_lossy()]).context("備份失敗，沒有修改任何東西")?;
    std::fs::rename(&part, &file)?;
    for old in have.iter().rev().skip(BACKUPS - 1) {
        let _ = std::fs::remove_file(old);
    }
    Ok(file)
}

/// Rows as objects. One statement that can't change anything, whatever connection it runs on.
fn sql(conn: &Connection, q: &str) -> Result<Value> {
    let first = q.split_whitespace().next().unwrap_or("").to_ascii_uppercase();
    if !matches!(first.as_str(), "SELECT" | "WITH") {
        bail!("sql 只收 SELECT 或 WITH 開頭的查詢");
    }
    let mut st = conn.prepare(q)?;
    if !st.readonly() {
        bail!("sql 只能讀取。修改請用其他方法，才會照作品庫的規則處理");
    }
    let names: Vec<String> = st.column_names().into_iter().map(String::from).collect();
    let mut rows = st.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let mut o = Map::new();
        for (i, n) in names.iter().enumerate() {
            let v = match r.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(n) => json!(n),
                ValueRef::Real(n) => json!(n),
                ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                ValueRef::Blob(b) => json!(format!("<{} bytes>", b.len())),
            };
            o.insert(n.clone(), v);
        }
        out.push(Value::Object(o));
    }
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lib(tempfile::TempDir);

    impl Lib {
        fn new() -> Self {
            let l = Lib(tempfile::tempdir().unwrap());
            l.ok(&["--write", "works.create", r#"{"title":"Show"}"#]);
            l
        }
        fn run(&self, args: &[&str]) -> Result<(bool, String)> {
            let mut all = vec!["--data".to_string(), self.0.path().join("lib").to_string_lossy().into_owned()];
            all.extend(args.iter().map(|a| a.to_string()));
            let mut out = vec![];
            let ok = run(all, &mut out)?;
            Ok((ok, String::from_utf8(out)?))
        }
        fn ok(&self, args: &[&str]) -> Value {
            let (ok, text) = self.run(args).unwrap();
            assert!(ok, "{text}");
            serde_json::from_str(&text).unwrap()
        }
        fn err(&self, args: &[&str]) -> String {
            format!("{:#}", self.run(args).unwrap_err())
        }
        fn backups(&self) -> Vec<PathBuf> {
            std::fs::read_dir(self.0.path().join("lib/cli-backups")).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default()
        }
    }

    #[test]
    fn changes_need_write() {
        let l = Lib::new();
        assert!(l.err(&["works.create", r#"{"title":"B"}"#]).contains("--write"));
        for q in ["DELETE FROM works", "PRAGMA query_only=OFF", "WITH x AS (SELECT 1) DELETE FROM works", "ATTACH 'x.db' AS x"] {
            l.err(&["--write", "sql", q]);
        }
        assert_eq!(l.ok(&["sql", "SELECT count(*) n FROM works"]), json!([{ "n": 1 }]));
        assert!(l.err(&["no.such"]).contains("help"));
        // Reading leaves nothing behind that looks like a crash.
        assert!(!l.0.path().join("lib/library.db-wal").exists());
    }

    /// Every listed method exists, and those listed as reading really only read.
    #[test]
    fn list_of_methods_is_true() {
        let l = Lib::new();
        let args = |m: &str| match m {
            "works.get" | "creators.get" => json!({ "id": 1 }),
            "ratings.get" | "comments.list" => json!({ "type": "work", "id": 1 }),
            "search" => json!({ "q": "Show" }),
            "creators.list" => json!({ "q": "x" }),
            "sql" => json!({ "q": "SELECT 1" }),
            "parse" => json!({ "name": "Show - 01.mkv" }),
            _ => json!({}),
        };
        let mut o = Options { data: Some(l.0.path().join("lib")), ..Default::default() };
        let read = Library::open(&o).unwrap();
        o.write = true;
        let write = Library::open(&o).unwrap();
        write.store.add_work_creator(1, "x", "studio").unwrap();
        for m in methods::METHODS {
            let r = if m.writes { &write } else { &read }.once(m.name, &args(m.name));
            match r {
                Err(e) => {
                    let e = format!("{e:#}");
                    assert!(!e.contains("這個方法"), "{}: {e}", m.name);
                    // The rest fails on a missing argument, before anything else.
                    assert!(m.writes || e.contains("參數"), "{}: {e}", m.name);
                }
                Ok(_) => assert!(!m.writes || m.name == "library.scan", "{} did something without arguments", m.name),
            }
        }
    }

    #[test]
    fn batch_is_checked_first_and_stops_at_an_error() {
        let l = Lib::new();
        let f = l.0.path().join("ops.jsonl");
        let f = f.to_str().unwrap();
        let add = |t: &str| format!(r#"{{"method":"works.create","args":{{"title":"{t}"}}}}"#);
        let bad = r#"{"method":"works.get","args":{"id":99}}"#;
        let count = || l.ok(&["info"])["works"].as_i64().unwrap();

        std::fs::write(f, format!("{}\n{{\"method\":\"nope\"}}\n", add("A"))).unwrap();
        assert!(l.err(&["--write", "batch", f]).contains("第 2 行"));
        assert_eq!(count(), 1);

        std::fs::write(f, format!("\u{feff}{}\n\n{bad}\n{}\n", add("甲"), add("乙"))).unwrap();
        let (ok, out) = l.run(&["--write", "batch", f]).unwrap();
        assert!(!ok && out.lines().count() == 2 && out.contains(r#""line":3"#), "{out}");
        assert_eq!(count(), 2);
        let (ok, out) = l.run(&["--write", "--keep-going", "batch", f]).unwrap();
        assert!(!ok && out.lines().count() == 3, "{out}");
        assert_eq!(count(), 4);
    }

    #[test]
    fn backup_from_before_the_changes() {
        let l = Lib::new();
        assert!(l.backups().is_empty(), "nothing to keep of a new library");
        l.ok(&["--write", "works.create", r#"{"title":"B"}"#]);
        l.ok(&["--write", "works.delete", r#"{"id":1}"#]);
        let [b] = &l.backups()[..] else { panic!("calls in a row share a backup") };
        let old = Connection::open(b).unwrap();
        assert_eq!(old.query_row("SELECT group_concat(title) FROM works", [], |r| r.get::<_, String>(0)).unwrap(), "Show");
    }

    #[test]
    fn no_library_is_made_by_accident() {
        let l = Lib(tempfile::tempdir().unwrap());
        assert!(l.err(&["info"]).contains("沒有作品庫"));
        assert!(!l.0.path().join("lib").exists());
    }

    #[test]
    fn other_library_versions_are_left_alone() {
        let l = Lib::new();
        let file = l.0.path().join("lib/library.db");
        for (v, hint) in [(db::VERSION + 1, "同一版"), (db::VERSION - 1, "先用新版 app")] {
            Connection::open(&file).unwrap().execute_batch(&format!("PRAGMA user_version={v}")).unwrap();
            assert!(l.err(&["--write", "works.create", r#"{"title":"B"}"#]).contains(hint));
        }
    }

    #[test]
    fn tracking_keeps_what_is_not_given() {
        let l = Lib::new();
        let s = l.ok(&["--write", "tracker.save", r#"{"sub":{"workId":1,"provider":"feed","url":"https://x/rss","action":"notify","excludePattern":"720p"}}"#]);
        assert_eq!(s["enabled"], true);
        let s = l.ok(&["--write", "tracker.save", &json!({ "sub": { "id": s["id"], "action": "add" } }).to_string()]);
        assert_eq!((&s["action"], &s["excludePattern"], &s["enabled"]), (&json!("add"), &json!("720p"), &json!(true)));
    }

    /// The app has the library open, too, and sees what changed.
    #[test]
    fn works_beside_the_app() {
        let l = Lib::new();
        let app = db::open(&l.0.path().join("lib/library.db")).unwrap();
        let version = || app.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0)).unwrap();
        let before = version();
        app.execute("UPDATE works SET favorite=1", []).unwrap();
        l.ok(&["info"]);
        assert_eq!(version(), before, "neither its own changes nor reading count");
        l.ok(&["--write", "works.addTag", r#"{"workId":1,"name":"百合"}"#]);
        assert_ne!(version(), before);
        assert_eq!(app.query_row("SELECT count(*) FROM work_tags", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }
}
