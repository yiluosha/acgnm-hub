//! RSS / Atom feeds as a source of new episodes.

use super::*;
use crate::parse::parse_filename;
use std::io::{Read, Write};

pub struct FeedProvider {
    pub tools: Tools,
}

impl Provider for FeedProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "feed".into(),
            name: "RSS / Atom feed".into(),
            can_list: true,
            can_search: false,
            can_download: true,
            note: "你自己選的 feed。直連影片可直接下載；BT 連結可交給系統預設程式開啟。".into(),
        }
    }
    fn can_handle(&self, url: &str) -> bool {
        url.starts_with("http")
    }
    fn resolve(&self, url: &str) -> Result<Playable> {
        Ok(Playable { uri: url.into(), ..Default::default() })
    }
    fn list(&self, url: &str) -> Result<Vec<RemoteItem>> {
        let body = http_agent().get(url).call().map_err(|e| anyhow!("讀取 feed 失敗：{e}"))?.into_string()?;
        parse_feed(&body)
    }
    fn download(&self, item: &RemoteItem, dir: &Path) -> Result<PathBuf> {
        let link = item.download_url.as_deref().unwrap_or(&item.url);
        if is_torrent(link) {
            bail!("BT 連結請用「交給系統程式開啟」動作");
        }
        if looks_like_direct_media(link) {
            http_download(link, dir, &item.title)
        } else {
            youtube::ytdlp_download(&self.tools, link, dir)
        }
    }
}

fn child_text<'a>(n: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name).and_then(|c| c.text()).map(str::trim)
}

pub fn parse_feed(xml: &str) -> Result<Vec<RemoteItem>> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| anyhow!("feed 格式錯誤：{e}"))?;
    let mut out = vec![];
    for n in doc.descendants().filter(|n| n.is_element() && matches!(n.tag_name().name(), "item" | "entry")) {
        let title = child_text(n, "title").unwrap_or("").to_string();
        let link = n
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "link")
            .and_then(|c| c.attribute("href").or_else(|| c.text()))
            .unwrap_or("")
            .trim()
            .to_string();
        let enclosure = n
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "enclosure" && !c.attribute("type").unwrap_or("").starts_with("image/"))
            .and_then(|c| c.attribute("url"))
            .map(String::from);
        let guid = child_text(n, "guid").or_else(|| child_text(n, "id")).map(String::from).unwrap_or_else(|| {
            if !link.is_empty() { link.clone() } else { title.clone() }
        });
        let published = child_text(n, "pubDate")
            .and_then(parse_rfc2822)
            .or_else(|| child_text(n, "published").or_else(|| child_text(n, "updated")).and_then(parse_iso8601));
        let parsed = parse_filename(&title, &[]);
        if title.is_empty() && link.is_empty() {
            continue;
        }
        out.push(RemoteItem {
            guid,
            title,
            url: if link.is_empty() { enclosure.clone().unwrap_or_default() } else { link },
            download_url: enclosure,
            episode: parsed.episode,
            season: parsed.season,
            published,
            duration: None,
            thumbnail: None,
            single: false,
        });
    }
    Ok(out)
}

fn month(m: &str) -> Option<i64> {
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|x| x.eq_ignore_ascii_case(m)).map(|p| p as i64 + 1)
}

fn epoch(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60 + s
}

fn tz_offset(z: &str) -> i64 {
    let z = z.trim();
    if z.len() == 5 && (z.starts_with('+') || z.starts_with('-')) {
        let sign = if z.starts_with('-') { -1 } else { 1 };
        let h: i64 = z[1..3].parse().unwrap_or(0);
        let m: i64 = z[3..5].parse().unwrap_or(0);
        sign * (h * 3600 + m * 60)
    } else {
        0
    }
}

/// "Tue, 05 Mar 2024 12:00:00 +0900"
pub fn parse_rfc2822(s: &str) -> Option<i64> {
    let s = s.split_once(',').map(|x| x.1).unwrap_or(s).trim();
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() < 4 {
        return None;
    }
    let t: Vec<i64> = p[3].split(':').filter_map(|x| x.parse().ok()).collect();
    let base = epoch(p[2].parse().ok()?, month(p[1])?, p[0].parse().ok()?, *t.first()?, *t.get(1)?, *t.get(2).unwrap_or(&0));
    Some(base - p.get(4).map(|z| tz_offset(z)).unwrap_or(0))
}

/// "2024-03-05T12:00:00+09:00" / "...Z"
pub fn parse_iso8601(s: &str) -> Option<i64> {
    let (date, rest) = s.split_once('T')?;
    let d: Vec<i64> = date.split('-').filter_map(|x| x.parse().ok()).collect();
    let (time, tz) = match rest.find(['+', '-', 'Z']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let t: Vec<i64> = time.split(['.', ':']).take(3).filter_map(|x| x.parse().ok()).collect();
    let off = if tz.len() >= 6 { tz_offset(&tz.replace(':', "")[..5]) } else { 0 };
    Some(epoch(*d.first()?, *d.get(1)?, *d.get(2)?, *t.first()?, *t.get(1)?, *t.get(2).unwrap_or(&0)) - off)
}

pub fn http_download(url: &str, dir: &Path, title: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path_part = url.split(['?', '#']).next().unwrap_or(url);
    let ext = path_part.rsplit('.').next().filter(|e| crate::parse::is_video_ext(e)).unwrap_or("mp4");
    let stem: String = title.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).take(150).collect();
    let stem = if stem.trim().is_empty() { "download" } else { stem.trim() };
    // Named after the address too: another item of the same title may be downloading.
    let id = url.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let tmp = dir.join(format!("{stem}.{id:016x}.part"));
    let resp = http_agent().get(url).call().map_err(|e| anyhow!("下載失敗：{e}"))?;
    let mut reader = resp.into_reader();
    let mut f = std::fs::File::create(&tmp)?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
    }
    drop(f);
    keep_download(&tmp, dir, stem, ext)
}

/// Give a finished download its name. Another file of that name stays; the same file again takes its place.
fn keep_download(tmp: &Path, dir: &Path, stem: &str, ext: &str) -> Result<PathBuf> {
    for n in 1.. {
        let target = dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") });
        // Taking the name first: two downloads may end at the same moment.
        match std::fs::File::create_new(&target) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if !same_content(tmp, &target).unwrap_or(false) {
                    continue;
                }
            }
            Err(e) => return Err(e.into()),
        }
        std::fs::rename(tmp, &target)?;
        return Ok(target);
    }
    unreachable!()
}

fn same_content(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let len = a.metadata()?.len();
    if len != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut x, mut y) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    let mut left = len;
    while left > 0 {
        let n = left.min(1 << 16) as usize;
        a.read_exact(&mut x[..n])?;
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
        left -= n as u64;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers every request with its path as the body.
    fn echo_server() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut head = vec![];
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                    head.push(b[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let path = head.split(' ').nth(1).unwrap_or("");
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{path}", path.len());
            }
        });
        base
    }

    #[test]
    fn downloads_of_one_title_keep_their_own_files() {
        let (base, dir) = (echo_server(), tempfile::tempdir().unwrap());
        let get = |f: &str| http_download(&format!("{base}/{f}"), dir.path(), "Interview").unwrap();
        let (a, b) = (get("a.mp4"), get("b.mp4"));
        assert_eq!((std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap()), (b"/a.mp4".to_vec(), b"/b.mp4".to_vec()));
        assert_eq!((get("a.mp4"), get("b.mp4")), (a, b), "the same file again is not another one");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn rss_and_atom() {
        let rss = r#"<?xml version="1.0"?><rss><channel><title>x</title>
          <item><title>[Group] Show - 05 [1080p].mkv</title><link>https://example.com/5</link><guid>g5</guid>
            <pubDate>Tue, 05 Mar 2024 12:00:00 +0900</pubDate><enclosure url="https://example.com/5.mkv" type="video/x-matroska"/></item>
          <item><title>[Group] Show - 06 [1080p].mkv</title><link>magnet:?xt=urn:btih:abc</link><enclosure url="https://example.com/6.jpg" type="image/jpeg"/></item>
        </channel></rss>"#;
        let items = parse_feed(rss).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].episode, Some(5.0));
        assert_eq!(items[0].guid, "g5");
        assert_eq!(items[0].download_url.as_deref(), Some("https://example.com/5.mkv"));
        assert_eq!(items[0].published, Some(1709607600));
        assert_eq!(items[1].guid, "magnet:?xt=urn:btih:abc");
        assert_eq!(items[1].download_url, None, "a cover picture is not the video");
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><title>EP07</title><id>tag:7</id>
           <link href="https://example.com/7"/><published>2024-03-05T03:00:00Z</published></entry></feed>"#;
        let items = parse_feed(atom).unwrap();
        assert_eq!(items[0].episode, Some(7.0));
        assert_eq!(items[0].published, Some(1709607600));
    }
}
