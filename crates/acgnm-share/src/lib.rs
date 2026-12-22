//! LAN sharing: lets paired devices on the same private network browse the library in a web browser, stream
//! its files and write back progress, ratings and comments. Off until switched on. See docs/SHARING.md.
//!
//! Defences, outermost first: connections only from this machine's own private subnets (`net`); the Host header
//! must be the address that was connected to (DNS rebinding); every page and file except the pairing screen needs
//! a paired device's token (`pair`); writes need a header and an Origin that other websites can't produce (CSRF);
//! only listed methods exist (`remote`); files are addressed by library id, never by path.

mod file;
pub mod net;
mod pair;
pub mod remote;
#[cfg(test)]
mod tests;

use acgnm_core::read::{self, Shelf};
use acgnm_core::{db, probe, Store};
use anyhow::{anyhow, bail, Context as _, Result};
use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use hyper::body::{Frame, Incoming, SizeHint};
use hyper::{HeaderMap, Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use pair::{Device, Devices, Pairing};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Semaphore};

pub const DEFAULT_PORT: u16 = 8730;
/// All interfaces, filtered per connection by `net`. Tests stay on loopback, so Windows Firewall has nothing to ask.
const LISTEN: &str = if cfg!(test) { "127.0.0.1" } else { "0.0.0.0" };
const COOKIE: &str = "acgnm_share";
const MAX_CONNECTIONS: usize = 64;
const MAX_BODY: usize = 256 * 1024;
/// How long an "open in another player" link works.
const TICKET_TIME: Duration = Duration::from_secs(12 * 3600);

/// What the app provides.
pub trait Host: Send + Sync + 'static {
    /// UI file by path, e.g. "js/util.js".
    fn asset(&self, path: &str) -> Option<Vec<u8>>;
    fn covers_dir(&self) -> PathBuf;
    /// Opened comics, novels and pictures, shared with the app.
    fn shelf(&self) -> Arc<Shelf>;
    /// Settings the tablet's player follows (no paths in here).
    fn settings(&self) -> Value;
    /// A paired device changed the library.
    fn changed(&self, method: &str);
    /// The list of paired devices or the pairing state changed.
    fn devices_changed(&self);
}

pub(crate) enum Body {
    Bytes(Option<Bytes>),
    File { rx: mpsc::Receiver<std::io::Result<Bytes>>, left: u64 },
}
impl Body {
    fn empty() -> Self {
        Body::Bytes(None)
    }
}
impl From<Vec<u8>> for Body {
    fn from(v: Vec<u8>) -> Self {
        Body::Bytes((!v.is_empty()).then(|| v.into()))
    }
}
impl hyper::body::Body for Body {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        match self.get_mut() {
            Body::Bytes(b) => Poll::Ready(b.take().map(|b| Ok(Frame::data(b)))),
            Body::File { rx, .. } => file::poll(rx, cx),
        }
    }
    fn size_hint(&self) -> SizeHint {
        match self {
            Body::Bytes(b) => SizeHint::with_exact(b.as_ref().map(|b| b.len() as u64).unwrap_or(0)),
            Body::File { left, .. } => file::hint(*left),
        }
    }
}
type Res = Response<Body>;

fn text(status: StatusCode, msg: &str) -> Res {
    Response::builder().status(status).header("content-type", "text/plain; charset=utf-8").body(msg.as_bytes().to_vec().into()).unwrap()
}
fn json_res(status: StatusCode, v: &Value) -> Res {
    Response::builder()
        .status(status)
        .header("content-type", "application/json; charset=utf-8")
        .header("cache-control", "no-store")
        .body(serde_json::to_vec(v).unwrap_or_default().into())
        .unwrap()
}
fn error(status: StatusCode, msg: impl std::fmt::Display) -> Res {
    json_res(status, &json!({ "error": msg.to_string() }))
}

struct Ticket {
    media: i64,
    device: Arc<Device>,
    until: Instant,
}

struct State {
    host: Arc<dyn Host>,
    /// The app's own connection: all writes go through it, one at a time.
    store: Arc<Mutex<Store>>,
    /// A second, read-only one, so browsing doesn't wait for a scan.
    reader: Mutex<Store>,
    devices: Arc<Mutex<Devices>>,
    pairing: Arc<Mutex<Option<Pairing>>>,
    tickets: Mutex<HashMap<String, Ticket>>,
    subs: Mutex<Vec<(i64, u64, Arc<Vec<u8>>)>>,
    last_stream: Arc<AtomicI64>,
    rt: tokio::runtime::Handle,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Running {
    rt: tokio::runtime::Runtime,
    port: u16,
    state: Weak<State>,
}

/// Owned by the app for its whole life; the server inside runs only while sharing is on.
pub struct Share {
    host: Arc<dyn Host>,
    store: Arc<Mutex<Store>>,
    db: PathBuf,
    running: Mutex<Option<Running>>,
    devices: Arc<Mutex<Devices>>,
    pairing: Arc<Mutex<Option<Pairing>>>,
    last_stream: Arc<AtomicI64>,
}

impl Share {
    pub fn new(host: Arc<dyn Host>, store: Arc<Mutex<Store>>, db: PathBuf) -> Self {
        Share { host, store, db, running: Mutex::new(None), devices: Default::default(), pairing: Default::default(), last_stream: Default::default() }
    }

    /// Start listening. If the port is taken, the next few are tried. Returns the port in use.
    pub fn start(&self, port: u16) -> Result<u16> {
        let mut running = lock(&self.running);
        if let Some(r) = running.as_ref() {
            return Ok(r.port);
        }
        let known = Devices::load(&lock(&self.store))?;
        *lock(&self.devices) = known;
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).max_blocking_threads(16).thread_name("share").enable_all().build()?;
        let listener = rt
            .block_on(async {
                let mut last = None;
                for p in port..port.saturating_add(if port == 0 { 1 } else { 10 }) {
                    match TcpListener::bind((LISTEN, p)).await {
                        Ok(l) => return Ok(l),
                        Err(e) => last = Some(e),
                    }
                }
                Err(last.unwrap_or_else(|| std::io::Error::other("no port")))
            })
            .context("無法開啟區網分享的連接埠")?;
        let port = listener.local_addr()?.port();
        let st = Arc::new(State {
            host: self.host.clone(),
            store: self.store.clone(),
            reader: Mutex::new(Store::new(db::open_read_only(&self.db)?)),
            devices: self.devices.clone(),
            pairing: self.pairing.clone(),
            tickets: Default::default(),
            subs: Default::default(),
            last_stream: self.last_stream.clone(),
            rt: rt.handle().clone(),
        });
        let state = Arc::downgrade(&st);
        rt.spawn(accept(listener, st));
        *running = Some(Running { rt, port, state });
        Ok(port)
    }

    /// Stop at once: open connections and streams are cut.
    pub fn stop(&self) {
        *lock(&self.pairing) = None;
        if let Some(r) = lock(&self.running).take() {
            r.rt.shutdown_timeout(Duration::from_millis(500));
            // A worker that is still busy keeps the state alive, but its connection must not keep the library open.
            if let Some(st) = r.state.upgrade() {
                let _ = db::close(&mut lock(&st.reader).conn);
            }
        }
    }

    pub fn status(&self) -> Result<Value> {
        let port = lock(&self.running).as_ref().map(|r| r.port);
        let urls: Vec<Value> = net::own_addresses().iter().map(|ip| json!({ "url": format!("http://{ip}:{}", port.unwrap_or(0)), "hotspot": ip.octets()[..3] == [192, 168, 137] })).collect();
        let pairing = lock(&self.pairing).as_ref().and_then(|p| {
            let left = p.until.checked_duration_since(Instant::now())?.as_secs();
            Some(json!({ "code": p.code, "seconds": left }))
        });
        Ok(json!({
            "on": port.is_some(),
            "port": port,
            "urls": if port.is_some() { urls } else { vec![] },
            "devices": pair::list(&lock(&self.store))?,
            "pairing": pairing,
            "streaming": self.is_streaming(),
        }))
    }

    /// A device read from a file within the last two minutes.
    pub fn is_streaming(&self) -> bool {
        lock(&self.running).is_some() && db::now() - self.last_stream.load(Ordering::Relaxed) < 120
    }

    /// Open a pairing window; `url` is what the QR code leads to.
    pub fn begin_pairing(&self, base: Option<&str>) -> Result<Value> {
        let port = lock(&self.running).as_ref().map(|r| r.port).ok_or_else(|| anyhow!("請先開啟區網分享"))?;
        let own: Vec<String> = net::own_addresses().iter().map(|ip| format!("http://{ip}:{port}")).collect();
        let base = match base {
            Some(b) if own.iter().any(|o| o == b) => b.to_string(),
            _ => own.into_iter().next().ok_or_else(|| anyhow!("這台電腦目前沒有連到區域網路"))?,
        };
        let p = Pairing::new();
        // The secret is behind '#': browsers don't send that part to any server.
        let url = format!("{base}/#pair={}", p.secret);
        let out = json!({ "code": p.code, "seconds": pair::PAIR_TIME.as_secs(), "url": base, "qr": qr_svg(&url)? });
        *lock(&self.pairing) = Some(p);
        Ok(out)
    }

    pub fn cancel_pairing(&self) {
        *lock(&self.pairing) = None;
    }

    pub fn revoke(&self, id: i64) -> Result<()> {
        revoke(&self.devices, &self.store, id)
    }

    pub fn rename(&self, id: i64, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            bail!("名稱不可空白");
        }
        lock(&self.store).conn.execute("UPDATE share_devices SET name=?2 WHERE id=?1", (id, name))?;
        lock(&self.devices).rename(id, name);
        Ok(())
    }
}

/// The device is out at once, even while a scan keeps the library busy.
fn revoke(devices: &Mutex<Devices>, store: &Mutex<Store>, id: i64) -> Result<()> {
    lock(devices).revoke(id);
    lock(store).conn.execute("DELETE FROM share_devices WHERE id=?1", [id])?;
    lock(devices).revoke(id); // sharing may have been switched on in between, which reads the list again
    Ok(())
}

fn qr_svg(text: &str) -> Result<String> {
    let q = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium).map_err(|e| anyhow!("{e:?}"))?;
    let n = q.size();
    let mut d = String::new();
    for y in 0..n {
        for x in 0..n {
            if q.get_module(x, y) {
                d += &format!("M{},{}h1v1h-1z", x + 2, y + 2);
            }
        }
    }
    let s = n + 4;
    Ok(format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {s} {s}\" shape-rendering=\"crispEdges\"><rect width=\"{s}\" height=\"{s}\" fill=\"#fff\"/><path d=\"{d}\" fill=\"#000\"/></svg>"))
}

// ───────────────────────── connections ─────────────────────────

async fn accept(listener: TcpListener, st: Arc<State>) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut ifaces = (Instant::now(), net::interfaces());
    loop {
        let Ok((sock, peer)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        if ifaces.0.elapsed() > Duration::from_secs(5) {
            ifaces = (Instant::now(), net::interfaces());
        }
        let Ok(local) = sock.local_addr() else { continue };
        if !net::may_connect(peer, local, &ifaces.1) {
            continue; // closed without a word
        }
        let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
        let _ = sock.set_nodelay(true);
        let st = st.clone();
        tokio::spawn(async move {
            let service = hyper::service::service_fn(move |req| {
                let st = st.clone();
                async move { Ok::<_, std::convert::Infallible>(handle(req, local, st).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(20))
                .max_buf_size(64 * 1024)
                .serve_connection(TokioIo::new(sock), service)
                .await;
            drop(slot);
        });
    }
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

async fn handle(req: Request<Incoming>, local: SocketAddr, st: Arc<State>) -> Res {
    let mut res = route(req, local, st).await;
    let h = res.headers_mut();
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-resource-policy", "same-origin"),
        (
            "content-security-policy",
            "default-src 'self'; img-src 'self' data: https:; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    ] {
        h.insert(k, v.parse().unwrap());
    }
    res
}

async fn route(req: Request<Incoming>, local: SocketAddr, st: Arc<State>) -> Res {
    // DNS rebinding: a website that points its own name at this address still sends that name here.
    let host = local.to_string();
    if header(req.headers(), "host") != Some(&host) {
        return text(StatusCode::MISDIRECTED_REQUEST, "請用筆電上顯示的網址開啟");
    }
    let get = matches!(*req.method(), Method::GET | Method::HEAD);
    let path = req.uri().path().to_string();

    // ── no login needed: the app's own pages, and pairing ──
    if get && !["/api/", "/media/", "/cover/", "/thumb/", "/read/", "/t/"].iter().any(|p| path.starts_with(p)) {
        return asset(&st, &path);
    }
    if req.method() == Method::POST {
        let own_origin = format!("http://{host}");
        let same = header(req.headers(), "origin").is_none_or(|o| o == own_origin) && header(req.headers(), "sec-fetch-site").is_none_or(|s| s == "same-origin");
        let json = header(req.headers(), "content-type").is_some_and(|c| c.starts_with("application/json"));
        if !same || !json || header(req.headers(), "x-acgnm") != Some("1") {
            return error(StatusCode::FORBIDDEN, "拒絕來自其他網站的要求");
        }
    } else if !get {
        return error(StatusCode::METHOD_NOT_ALLOWED, "不支援的方法");
    }

    let device = cookie(req.headers()).and_then(|t| lock(&st.devices).by_token(&t)).filter(|d| d.is_alive());
    if path == "/api/hello" {
        return json_res(StatusCode::OK, &json!({ "paired": device.is_some(), "computer": computer_name() }));
    }
    if path == "/api/pair" && req.method() == Method::POST {
        return match body(req).await {
            Ok(b) => blocking(st, move |st| pair_device(st, &b)).await,
            Err(e) => error(StatusCode::BAD_REQUEST, e),
        };
    }
    // Links for other players carry their own proof instead of a cookie.
    if let Some(rest) = path.strip_prefix("/t/").filter(|_| get) {
        let id = rest.split('/').next().unwrap_or("").to_string();
        let found = lock(&st.tickets).get(&id).filter(|t| t.until > Instant::now() && t.device.is_alive()).map(|t| (t.media, t.device.clone()));
        let Some((media, device)) = found else { return text(StatusCode::NOT_FOUND, "連結已失效，請回到平板上的頁面重新開啟") };
        return stream(req, st, media, device).await;
    }

    // ── paired devices only ──
    let Some(device) = device else { return error(StatusCode::UNAUTHORIZED, "這台裝置還沒配對") };
    if device.touch() {
        let (id, st2) = (device.id, st.clone());
        tokio::task::spawn_blocking(move || {
            let _ = lock(&st2.store).conn.execute("UPDATE share_devices SET last_seen=?2 WHERE id=?1", (id, db::now()));
        });
    }
    if let Some(rest) = path.strip_prefix("/media/").filter(|_| get) {
        let mut parts = rest.split('/');
        let (Some(id), Some(what), None) = (parts.next().and_then(|i| i.parse::<i64>().ok()), parts.next(), parts.next()) else {
            return error(StatusCode::NOT_FOUND, "找不到");
        };
        return match what {
            "file" => stream(req, st, id, device).await,
            "info" => blocking(st, move |st| media_info(st, id)).await,
            "subs" => blocking(st, move |st| media_subs(st, id)).await,
            _ => error(StatusCode::NOT_FOUND, "找不到"),
        };
    }
    if let Some(name) = path.strip_prefix("/cover/").filter(|_| get).map(String::from) {
        return blocking(st, move |st| Ok(cover(st, &name))).await;
    }
    if get && (path.starts_with("/thumb/") || path.starts_with("/read/")) {
        return blocking(st, move |st| Ok(picture(st, &path))).await;
    }
    if path == "/api/rev" && get {
        return blocking(st, |st| Ok(json_res(StatusCode::OK, &json!(lock(&st.reader).sync_seq()?)))).await;
    }
    if path == "/api/call" && req.method() == Method::POST {
        return match body(req).await {
            Ok(b) => blocking(st, move |st| call(st, &device, &b)).await,
            Err(e) => error(StatusCode::BAD_REQUEST, e),
        };
    }
    error(StatusCode::NOT_FOUND, "找不到")
}

async fn body(req: Request<Incoming>) -> Result<Value> {
    let b = tokio::time::timeout(Duration::from_secs(20), Limited::new(req.into_body(), MAX_BODY).collect())
        .await
        .map_err(|_| anyhow!("逾時"))?
        .map_err(|_| anyhow!("內容太大或中斷"))?;
    serde_json::from_slice(&b.to_bytes()).map_err(|_| anyhow!("格式錯誤"))
}

async fn blocking(st: Arc<State>, f: impl FnOnce(&State) -> Result<Res> + Send + 'static) -> Res {
    match tokio::task::spawn_blocking(move || f(&st)).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => error(StatusCode::BAD_REQUEST, e),
        Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "內部錯誤"),
    }
}

fn cookie(h: &HeaderMap) -> Option<String> {
    h.get_all("cookie").iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('=').map(String::from))
}

fn computer_name() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "筆電".into())
}

// ───────────────────────── handlers ─────────────────────────

fn asset(st: &State, path: &str) -> Res {
    let p = path.trim_start_matches('/');
    let safe = p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b)) && !p.contains("..") && !p.contains("//");
    // Files in remote/ replace the desktop ones of the same name: own start page, bridge and player.
    let found = safe
        .then(|| {
            let p = if p.is_empty() { "index.html" } else { p };
            st.host.asset(&format!("remote/{p}")).or_else(|| (p != "index.html").then(|| st.host.asset(p)).flatten()).map(|b| (b, file::mime(p)))
        })
        .flatten();
    match found {
        Some((b, mime)) => Response::builder().header("content-type", mime).header("cache-control", "no-cache").body(b.into()).unwrap(),
        None => text(StatusCode::NOT_FOUND, "找不到"),
    }
}

fn pair_device(st: &State, b: &Value) -> Result<Res> {
    {
        let mut slot = lock(&st.pairing);
        let Some(p) = slot.as_mut() else { return Ok(error(StatusCode::FORBIDDEN, "筆電上沒有正在進行的配對。請在筆電的 設定 → 平板與區網分享 按「配對新裝置」")) };
        match p.check(b["code"].as_str().unwrap_or("")) {
            Ok(true) => *slot = None, // one device per window
            Ok(false) => return Ok(error(StatusCode::FORBIDDEN, "配對碼不對")),
            Err(e) => {
                *slot = None;
                drop(slot);
                st.host.devices_changed();
                return Ok(error(StatusCode::FORBIDDEN, e));
            }
        }
    }
    let (token, device) = pair::add(&lock(&st.store), b["name"].as_str().unwrap_or(""))?;
    lock(&st.devices).insert(&token, device);
    st.host.devices_changed();
    let mut r = json_res(StatusCode::OK, &json!({ "ok": true }));
    // 400 days is the longest browsers keep a cookie. No `Secure`: the LAN address has no certificate.
    r.headers_mut().insert("set-cookie", format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age=34560000").parse()?);
    Ok(r)
}

fn call(st: &State, device: &Arc<Device>, b: &Value) -> Result<Res> {
    let method = b["method"].as_str().unwrap_or("");
    let args = b.get("args").cloned().unwrap_or(Value::Null);
    let v = match method {
        "app.info" => json!({ "remote": true, "computer": computer_name(), "device": *lock(&device.name), "version": env!("CARGO_PKG_VERSION"), "assetBase": "/", "settings": st.host.settings() }),
        "unpair" => {
            revoke(&st.devices, &st.store, device.id)?;
            st.host.devices_changed();
            Value::Null
        }
        "media.ticket" => ticket(st, device, acgnm_core::api::arg(&args, "mediaId")?)?,
        m if remote::BOOK.contains(&m) => {
            for k in ["mediaId", "pairId"] {
                if let Some(id) = acgnm_core::api::opt::<i64>(&args, k)? {
                    remote::in_library(&lock(&st.reader), id)?;
                }
            }
            let mut v = read::dispatch(&st.host.shelf(), &|f| f(&st.reader()), m, &args).unwrap_or_else(|| bail!("未知的 API"))?;
            remote::hide_paths(&mut v);
            v
        }
        m if remote::READ.contains(&m) => remote::read(&st.reader(), m, &args)?,
        m if remote::WRITE.contains(&m) => {
            let v = remote::write(&lock(&st.store), m, &args)?;
            st.host.changed(m);
            v
        }
        _ => return Ok(error(StatusCode::FORBIDDEN, format!("這個動作只能在筆電上做（{method}）"))),
    };
    Ok(json_res(StatusCode::OK, &v))
}

/// A link that plays one file without the cookie, for mpv or VLC on the tablet.
impl State {
    /// The read connection, following the user's rules (e.g. what counts as watched) set on the main one.
    fn reader(&self) -> MutexGuard<'_, Store> {
        let mut r = lock(&self.reader);
        if let Ok(main) = self.store.try_lock() {
            r.rules = main.rules.clone();
        }
        r
    }
}

fn ticket(st: &State, device: &Arc<Device>, media: i64) -> Result<Value> {
    let path = local_file(st, media)?;
    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    let ext: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let id = pair::random_hex(16);
    let mut t = lock(&st.tickets);
    t.retain(|_, t| t.until > Instant::now() && t.device.is_alive());
    t.insert(id.clone(), Ticket { media, device: device.clone(), until: Instant::now() + TICKET_TIME });
    Ok(json!({ "path": format!("/t/{id}/video.{ext}") }))
}

/// The file behind a library id. The path comes from the library, which only the laptop can point at files.
fn local_file(st: &State, id: i64) -> Result<PathBuf> {
    let m = remote::in_library(&lock(&st.reader), id)?;
    let path = PathBuf::from(&m.uri);
    let video = path.extension().is_some_and(|e| acgnm_core::parse::is_video_ext(&e.to_string_lossy()));
    if m.source != "local" || m.missing || !video {
        bail!("找不到影片檔 #{id}");
    }
    Ok(path)
}

async fn stream(req: Request<Incoming>, st: Arc<State>, id: i64, device: Arc<Device>) -> Res {
    let head = req.method() == Method::HEAD;
    let headers = req.headers().clone();
    blocking(st, move |st| {
        let Ok(path) = local_file(st, id) else { return Ok(error(StatusCode::NOT_FOUND, "找不到影片檔")) };
        st.last_stream.store(db::now(), Ordering::Relaxed);
        Ok(file::send(&path, &headers, head, device, st.last_stream.clone(), &st.rt))
    })
    .await
}

fn media_info(st: &State, id: i64) -> Result<Res> {
    let path = local_file(st, id)?;
    let size = std::fs::metadata(&path).map_err(|_| anyhow!("檔案不在了"))?.len();
    let info = probe::probe(&path).unwrap_or_default();
    let mut v = serde_json::to_value(info)?;
    v["size"] = json!(size);
    v["name"] = json!(path.file_name().map(|n| n.to_string_lossy()));
    Ok(json_res(StatusCode::OK, &v))
}

fn media_subs(st: &State, id: i64) -> Result<Res> {
    let path = local_file(st, id)?;
    let size = std::fs::metadata(&path).map_err(|_| anyhow!("檔案不在了"))?.len();
    let cached = lock(&st.subs).iter().find(|(i, s, _)| (*i, *s) == (id, size)).map(|(_, _, b)| b.clone());
    let bytes = match cached {
        Some(b) => b,
        None => {
            st.last_stream.store(db::now(), Ordering::Relaxed);
            let subs = probe::subtitles(&path).map_err(|_| anyhow!("讀不到這個檔案的字幕"))?;
            let b = Arc::new(serde_json::to_vec(&subs)?);
            let mut c = lock(&st.subs);
            c.retain(|(i, _, _)| *i != id);
            c.push((id, size, b.clone()));
            if c.len() > 8 {
                c.remove(0);
            }
            b
        }
    };
    Ok(Response::builder().header("content-type", "application/json; charset=utf-8").header("cache-control", "no-store").body(bytes.to_vec().into()).unwrap())
}

/// A page or its thumbnail, of something filed in the library.
fn picture(st: &State, path: &str) -> Res {
    let found = read::picture_path(path).and_then(|(small, media, page)| {
        let m = {
            let s = lock(&st.reader);
            let id = if small { s.media_by_uid(media).ok()?.id } else { media.parse().ok()? };
            remote::in_library(&s, id).ok()?
        };
        st.last_stream.store(db::now(), Ordering::Relaxed);
        let shelf = st.host.shelf();
        let r = if small { shelf.thumb(&m, page) } else { shelf.picture(&m, page) };
        r.ok().map(|(b, mime)| (b, mime, small))
    });
    match found {
        Some((b, mime, small)) => Response::builder()
            .header("content-type", mime)
            .header("cache-control", if small { "private, max-age=600" } else { "private, max-age=86400, immutable" })
            .body(b.into())
            .unwrap(),
        None => text(StatusCode::NOT_FOUND, "找不到"),
    }
}

fn cover(st: &State, name: &str) -> Res {
    // Names are made by the app: "w12-1789000000.jpg". No other characters, so no way out of the folder.
    let ok = !name.starts_with('.') && !name.contains("..") && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) && file::mime(name).starts_with("image/");
    match ok.then(|| std::fs::read(st.host.covers_dir().join(name)).ok()).flatten() {
        Some(b) => Response::builder().header("content-type", file::mime(name)).header("cache-control", "private, max-age=31536000, immutable").body(b.into()).unwrap(),
        None => text(StatusCode::NOT_FOUND, "找不到"),
    }
}
