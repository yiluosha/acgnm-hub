//! Sending a file with HTTP Range support, in small pieces, stopping as soon as the device is revoked.

use crate::pair::Device;
use crate::{text, Body, Res};
use bytes::Bytes;
use hyper::body::{Frame, SizeHint};
use hyper::{HeaderMap, Response, StatusCode};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::sync::mpsc;

const CHUNK: usize = 256 * 1024;

#[derive(Debug, PartialEq)]
pub enum Range {
    Full,
    Part(u64, u64), // first..=last
    Unsatisfiable,
}

/// One `bytes=` range. Several ranges, or anything unreadable, get the whole file, as HTTP allows.
pub fn parse_range(h: Option<&str>, len: u64) -> Range {
    let Some(spec) = h.and_then(|h| h.trim().strip_prefix("bytes=")) else { return Range::Full };
    let Some((a, b)) = spec.split_once('-').filter(|_| !spec.contains(',')) else { return Range::Full };
    let num = |s: &str| s.trim().parse::<u64>().ok();
    match (num(a), num(b), a.trim().is_empty(), b.trim().is_empty()) {
        (Some(a), _, _, true) if a < len => Range::Part(a, len - 1),
        (Some(a), Some(b), ..) if a <= b && a < len => Range::Part(a, b.min(len - 1)),
        (None, Some(n), true, _) if n > 0 && len > 0 => Range::Part(len - n.min(len), len - 1),
        (Some(a), Some(b), ..) if a > b => Range::Full,
        (Some(_), ..) | (None, Some(_), true, _) => Range::Unsatisfiable,
        _ => Range::Full,
    }
}

pub fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mp4" | "m4v" | "mov" => "video/mp4",
        "ts" | "m2ts" => "video/mp2t",
        "avi" => "video/x-msvideo",
        _ => "application/octet-stream",
    }
}

/// Blocking part (open, stat) included: call from a worker thread. `rt` runs the sending task.
pub fn send(path: &Path, headers: &HeaderMap, head_only: bool, device: Arc<Device>, active: Arc<AtomicI64>, rt: &tokio::runtime::Handle) -> Res {
    let gone = || text(StatusCode::NOT_FOUND, "檔案不在了");
    let Ok(mut f) = File::open(path) else { return gone() };
    let Some(meta) = f.metadata().ok().filter(|m| m.is_file()) else { return gone() };
    let len = meta.len();
    let stamp = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let etag = format!("\"{len:x}-{stamp:x}\"");
    let get = |n: &str| headers.get(n).and_then(|v| v.to_str().ok());
    let range = match get("if-range") {
        Some(t) if t != etag => Range::Full, // the file changed since: start over
        _ => parse_range(get("range"), len),
    };
    let base = Response::builder()
        .header("content-type", mime(&path.to_string_lossy()))
        .header("accept-ranges", "bytes")
        .header("etag", etag)
        .header("cache-control", "private, no-cache");
    let (from, count, res) = match range {
        Range::Full => (0, len, base.status(StatusCode::OK)),
        Range::Part(a, b) => (a, b - a + 1, base.status(StatusCode::PARTIAL_CONTENT).header("content-range", format!("bytes {a}-{b}/{len}"))),
        Range::Unsatisfiable => {
            return base.status(StatusCode::RANGE_NOT_SATISFIABLE).header("content-range", format!("bytes */{len}")).body(Body::empty()).unwrap();
        }
    };
    let res = res.header("content-length", count);
    if head_only || count == 0 {
        return res.body(Body::empty()).unwrap();
    }
    if f.seek(SeekFrom::Start(from)).is_err() {
        return gone();
    }
    let (tx, rx) = mpsc::channel(2);
    rt.spawn(async move {
        let mut left = count;
        // Each read runs on a worker thread; while the player is paused nothing but this small task waits.
        while left > 0 && device.is_alive() {
            let n = CHUNK.min(left as usize);
            let read = tokio::task::spawn_blocking(move || {
                let mut b = vec![0u8; n];
                let r = f.read(&mut b);
                (f, b, r)
            })
            .await;
            let Ok((back, mut b, Ok(n))) = read else { break };
            if n == 0 {
                break;
            }
            f = back;
            b.truncate(n);
            left -= n as u64;
            active.store(acgnm_core::db::now(), Ordering::Relaxed);
            if tx.send(Ok(b.into())).await.is_err() {
                return; // the browser closed this request
            }
        }
        if left > 0 {
            let _ = tx.send(Err(std::io::Error::other("stopped"))).await;
        }
    });
    res.body(Body::File { rx, left: count }).unwrap()
}

pub fn poll(rx: &mut mpsc::Receiver<std::io::Result<Bytes>>, cx: &mut Context<'_>) -> Poll<Option<std::io::Result<Frame<Bytes>>>> {
    Pin::new(rx).poll_recv(cx).map(|o| o.map(|r| r.map(Frame::data)))
}

pub fn hint(left: u64) -> SizeHint {
    SizeHint::with_exact(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        let r = |s: &str| parse_range(Some(s), 1000);
        assert_eq!(parse_range(None, 1000), Range::Full);
        assert_eq!(r("bytes=0-"), Range::Part(0, 999));
        assert_eq!(r("bytes=100-199"), Range::Part(100, 199));
        assert_eq!(r("bytes=900-5000"), Range::Part(900, 999));
        assert_eq!(r("bytes=-100"), Range::Part(900, 999));
        assert_eq!(r("bytes=-5000"), Range::Part(0, 999));
        assert_eq!(r("bytes=1000-"), Range::Unsatisfiable);
        assert_eq!(r("bytes=-0"), Range::Unsatisfiable);
        assert_eq!(r("bytes=0-1,5-6"), Range::Full);
        assert_eq!(r("bytes=9-3"), Range::Full);
        assert_eq!(r("items=0-1"), Range::Full);
        assert_eq!(parse_range(Some("bytes=0-"), 0), Range::Unsatisfiable);
    }
}
