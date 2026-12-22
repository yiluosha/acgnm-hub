//! Drive an mpv process over its JSON IPC (Windows named pipe / Unix socket).
//!
//! Two connections are opened: one only reads events (property changes, end-file...), the other sends
//! commands and waits for their replies. Keeping reads and writes on separate handles avoids the
//! synchronous-pipe deadlock on Windows without needing async I/O.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum Event {
    Property { name: String, value: Value },
    Event { name: String, data: Value },
    Exited,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub mpv_path: PathBuf,
    /// Native window handle to render into (HWND on Windows, X11 window id on Linux).
    pub wid: Option<i64>,
    pub ytdl_path: Option<PathBuf>,
    pub screenshot_dir: Option<PathBuf>,
    pub extra_args: Vec<String>,
    /// Properties to observe; changes arrive as `Event::Property`.
    pub observe: Vec<String>,
}

#[cfg(unix)]
type Conn = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Conn = std::fs::File;

fn ipc_path() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let id = format!("acgnm-mpv-{}-{nanos}", std::process::id());
    if cfg!(windows) {
        format!(r"\\.\pipe\{id}")
    } else {
        std::env::temp_dir().join(format!("{id}.sock")).to_string_lossy().into_owned()
    }
}

fn connect(path: &str, deadline: Instant, child: &mut Child) -> Result<Conn> {
    loop {
        #[cfg(unix)]
        let r = std::os::unix::net::UnixStream::connect(path);
        #[cfg(windows)]
        let r = std::fs::OpenOptions::new().read(true).write(true).open(path);
        match r {
            Ok(c) => return Ok(c),
            Err(e) => {
                // Fail fast if mpv exited (e.g. it rejected an option) instead of waiting for the deadline.
                if let Ok(Some(st)) = child.try_wait() {
                    return Err(anyhow!("mpv 結束了（{st}）"));
                }
                if Instant::now() >= deadline {
                    return Err(anyhow!("無法連到 mpv（{path}）：{e}"));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

struct CmdConn {
    writer: Conn,
    reader: BufReader<Conn>,
}

pub struct Mpv {
    child: Mutex<Child>,
    cmd: Mutex<CmdConn>,
    next_id: AtomicU64,
    pub ipc_path: String,
}

/// Default mpv options tuned for anime: good scaling, hardware decoding, sensible subtitle/audio picks.
pub fn default_args() -> Vec<String> {
    [
        "--idle=yes",
        "--force-window=yes",
        "--keep-open=yes",
        "--no-terminal",
        "--osc=no",
        "--osd-bar=no",
        "--osd-on-seek=no",
        "--osd-level=0",
        "--input-default-bindings=no",
        "--input-vo-keyboard=no",
        "--input-cursor=no",
        "--cursor-autohide=no",
        "--save-position-on-quit=no",
        "--resume-playback=no",
        "--hwdec=auto-safe",
        "--vo=gpu-next,gpu,",
        "--profile=high-quality",
        "--volume-max=100",
        "--audio-pitch-correction=yes",
        "--deband=yes",
        "--sub-auto=fuzzy",
        "--sub-file-paths=subs;Subs;subtitles;字幕",
        "--slang=zh-TW,zh-Hant,cht,tc,chi,zho,zh,chs,sc,jpn,ja,eng,en",
        "--alang=jpn,ja,chi,zho,zh,eng,en",
        "--sub-font=Noto Sans CJK TC",
        "--sub-font-size=44",
        "--sub-border-size=2.6",
        "--sub-shadow-offset=1",
        "--cache=yes",
        "--demuxer-max-bytes=200MiB",
        "--demuxer-max-back-bytes=60MiB",
        "--ytdl-format=bv*[height<=1080]+ba/b",
        "--screenshot-format=png",
        "--screenshot-template=%F-%wH.%wM.%wS",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

impl Mpv {
    /// Start mpv. If it rejects our tuned options (version differences), retry with a minimal safe set.
    pub fn spawn<F>(opts: Options, on_event: F) -> Result<Mpv>
    where
        F: Fn(Event) + Send + Sync + Clone + 'static,
    {
        match Self::spawn_with(&opts, default_args(), on_event.clone()) {
            Ok(m) => Ok(m),
            Err(e) => {
                log::warn!("mpv rejected tuned options ({e}), retrying with minimal options");
                let minimal = ["--idle=yes", "--force-window=yes", "--keep-open=yes", "--no-terminal", "--osc=no", "--osd-level=0",
                    "--input-default-bindings=no", "--input-vo-keyboard=no", "--volume-max=100", "--hwdec=auto-safe"]
                    .iter().map(|s| s.to_string()).collect();
                Self::spawn_with(&opts, minimal, on_event)
            }
        }
    }

    fn spawn_with<F>(opts: &Options, base_args: Vec<String>, on_event: F) -> Result<Mpv>
    where
        F: Fn(Event) + Send + 'static,
    {
        let path = ipc_path();
        let mut cmd = Command::new(&opts.mpv_path);
        cmd.args(base_args).arg(format!("--input-ipc-server={path}"));
        if let Some(w) = opts.wid {
            cmd.arg(format!("--wid={w}"));
        }
        if let Some(y) = &opts.ytdl_path {
            cmd.arg(format!("--script-opts=ytdl_hook-ytdl_path={}", y.display()));
        }
        if let Some(d) = &opts.screenshot_dir {
            cmd.arg(format!("--screenshot-directory={}", d.display()));
        }
        cmd.args(&opts.extra_args);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().with_context(|| format!("無法啟動 mpv：{}", opts.mpv_path.display()))?;
        let deadline = Instant::now() + Duration::from_secs(8);
        let conns = connect(&path, deadline, &mut child).and_then(|a| Ok((a, connect(&path, deadline, &mut child)?)));
        let (ev_conn, cmd_conn) = match conns {
            Ok(c) => c,
            Err(e) => {
                let _ = child.kill();
                return Err(e);
            }
        };

        // Event connection: register observers, then only read.
        {
            let mut w = ev_conn.try_clone()?;
            for (i, p) in opts.observe.iter().enumerate() {
                writeln!(w, "{}", json!({ "command": ["observe_property", i as u64 + 1, p] }))?;
            }
            w.flush()?;
        }
        std::thread::Builder::new().name("mpv-events".into()).spawn(move || {
            let reader = BufReader::new(ev_conn);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                match v.get("event").and_then(Value::as_str) {
                    Some("property-change") => on_event(Event::Property {
                        name: v.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                        value: v.get("data").cloned().unwrap_or(Value::Null),
                    }),
                    Some(name) => on_event(Event::Event { name: name.to_string(), data: v }),
                    None => {}
                }
            }
            on_event(Event::Exited);
        })?;

        let reader = BufReader::new(cmd_conn.try_clone()?);
        Ok(Mpv { child: Mutex::new(child), cmd: Mutex::new(CmdConn { writer: cmd_conn, reader }), next_id: AtomicU64::new(1), ipc_path: path })
    }

    /// Run an mpv command, e.g. `["loadfile", "/x.mkv", "replace"]`. Returns the reply's `data`.
    pub fn command(&self, args: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut c = self.cmd.lock().map_err(|_| anyhow!("mpv lock poisoned"))?;
        writeln!(c.writer, "{}", json!({ "command": args, "request_id": id }))?;
        c.writer.flush()?;
        let mut line = String::new();
        loop {
            line.clear();
            if c.reader.read_line(&mut line)? == 0 {
                bail!("mpv 已關閉");
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            if v.get("request_id").and_then(Value::as_u64) != Some(id) {
                continue; // broadcast events also arrive on this connection; ignore them here
            }
            let err = v.get("error").and_then(Value::as_str).unwrap_or("success");
            if err != "success" {
                bail!("mpv: {err}");
            }
            return Ok(v.get("data").cloned().unwrap_or(Value::Null));
        }
    }

    pub fn set_property(&self, name: &str, value: Value) -> Result<()> {
        self.command(json!(["set_property", name, value])).map(|_| ())
    }

    pub fn get_property(&self, name: &str) -> Result<Value> {
        self.command(json!(["get_property", name]))
    }

    pub fn is_alive(&self) -> bool {
        self.child.lock().map(|mut c| matches!(c.try_wait(), Ok(None))).unwrap_or(false)
    }

    pub fn quit(&self) {
        if let Ok(mut c) = self.child.lock() {
            if !matches!(c.try_wait(), Ok(None)) {
                return;
            }
        }
        let _ = self.command(json!(["quit"]));
        if let Ok(mut c) = self.child.lock() {
            let deadline = Instant::now() + Duration::from_millis(800);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = c.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = c.kill();
        }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        self.quit();
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.ipc_path);
    }
}

/// Locate mpv: `<bin_dir>/mpv(.exe)` first, then PATH.
pub fn find_mpv(bin_dir: Option<&std::path::Path>) -> PathBuf {
    let exe = if cfg!(windows) { "mpv.exe" } else { "mpv" };
    if let Some(d) = bin_dir {
        for p in [d.join(exe), d.join("mpv").join(exe)] {
            if p.exists() {
                return p;
            }
        }
    }
    PathBuf::from(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// Needs `mpv` on PATH; skipped otherwise.
    #[test]
    fn plays_and_reports_properties() {
        if Command::new("mpv").arg("--version").output().is_err() {
            eprintln!("mpv not installed, skipping");
            return;
        }
        let dir = std::env::temp_dir().join("acgnm-mpv-test");
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mkv");
        if !clip.exists() {
            let ok = Command::new("ffmpeg")
                .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=24:duration=6", "-f", "lavfi", "-i", "sine=frequency=440:duration=6", "-shortest"])
                .arg(&clip)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                return;
            }
        }
        let (tx, rx) = mpsc::channel();
        let mpv = Mpv::spawn(
            Options {
                mpv_path: "mpv".into(),
                extra_args: vec!["--vo=null".into(), "--ao=null".into(), "--profile=default".into()],
                observe: vec!["duration".into(), "speed".into(), "volume".into()],
                ..Default::default()
            },
            move |e| {
                let _ = tx.send(e);
            },
        )
        .unwrap();
        mpv.command(json!(["loadfile", clip.to_string_lossy(), "replace"])).unwrap();
        mpv.set_property("speed", json!(1.3)).unwrap();
        mpv.set_property("volume", json!(80)).unwrap(); // callers clamp to 0–100 themselves
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut duration = None;
        let mut speed = None;
        while Instant::now() < deadline && (duration.is_none() || speed.is_none()) {
            if let Ok(Event::Property { name, value }) = rx.recv_timeout(Duration::from_millis(200)) {
                match name.as_str() {
                    "duration" if !value.is_null() => duration = value.as_f64(),
                    "speed" if value.as_f64() == Some(1.3) => speed = Some(1.3),
                    _ => {}
                }
            }
        }
        assert!(duration.unwrap_or(0.0) > 5.0);
        assert_eq!(speed, Some(1.3));
        assert_eq!(mpv.get_property("volume").unwrap().as_f64(), Some(80.0));
        mpv.quit();
        assert!(!mpv.is_alive());
    }

    /// What the app counts on when it plays an address or shows mpv's own window. Needs `mpv` on PATH too.
    #[test]
    fn header_lists_titles_and_window_keys() {
        if Command::new("mpv").arg("--version").output().is_err() {
            eprintln!("mpv not installed, skipping");
            return;
        }
        let (tx, rx) = mpsc::channel();
        let conf = concat!(env!("CARGO_MANIFEST_DIR"), "/../../player/input.conf");
        let mpv = Mpv::spawn(
            Options {
                mpv_path: "mpv".into(),
                extra_args: vec!["--vo=null".into(), "--ao=null".into(), "--profile=default".into(), format!("--input-conf={conf}")],
                ..Default::default()
            },
            move |e| {
                let _ = tx.send(e);
            },
        )
        .unwrap();
        // A list keeps commas inside a header.
        let headers = json!(["User-Agent: Mozilla/5.0 (KHTML, like Gecko)", "Referer: https://a.example/"]);
        mpv.set_property("http-header-fields", headers.clone()).unwrap();
        assert_eq!(mpv.get_property("http-header-fields").unwrap(), headers);
        mpv.set_property("http-header-fields", json!([])).unwrap();
        assert_eq!(mpv.get_property("http-header-fields").unwrap(), json!([]));

        let wait = |f: &dyn Fn(&Event) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if rx.recv_timeout(Duration::from_millis(200)).is_ok_and(|e| f(&e)) {
                    return true;
                }
            }
            false
        };
        // Forcing no title shows the file's own again, from the next file on.
        for (forced, shown) in [("forced", "forced"), ("", "sample.mp4")] {
            mpv.set_property("force-media-title", json!(forced)).unwrap();
            mpv.command(json!(["loadfile", concat!(env!("CARGO_MANIFEST_DIR"), "/../acgnm-core/tests/data/sample.mp4"), "replace"])).unwrap();
            assert!(wait(&|e| matches!(e, Event::Event { name, .. } if name == "file-loaded")));
            assert_eq!(mpv.get_property("media-title").unwrap(), json!(shown));
        }
        assert_eq!(mpv.get_property("filename").unwrap(), json!("sample.mp4"));

        for (key, id) in [("N", "nextEp"), ("P", "prevEp"), ("ENTER", "skip"), ("n", "comment"), ("e", "panelEpisodes"), ("C", "panelComments")] {
            mpv.command(json!(["keypress", key])).unwrap();
            assert!(wait(&|e| matches!(e, Event::Event { name, data } if name == "client-message" && data["args"] == json!(["acgnm", id]))), "{key}");
        }
        mpv.quit();
    }
}
