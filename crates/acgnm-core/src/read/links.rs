//! Saved links to official pages (Pixiv, X, Pinterest, bookshops…). Nothing is fetched from these sites:
//! opening a link shows the site itself in an in-app window or the tablet's browser, with the user's own login.

use crate::api::{arg, opt};
use crate::library::Store;
use anyhow::{anyhow, bail, Result};
use once_cell::sync::Lazy;
use regex::Regex;
use rusqlite::params;
use serde_json::{json, Value};

/// `media.source` of a saved page.
pub const SOURCE: &str = "web";

/// (host ending, name). For the badge and a sensible first title.
const SITES: &[(&str, &str)] = &[
    ("pixiv.net", "Pixiv"),
    ("x.com", "X"),
    ("twitter.com", "X"),
    ("pinterest.com", "Pinterest"),
    ("pin.it", "Pinterest"),
    ("bookwalker.com.tw", "BOOK☆WALKER"),
    ("bookwalker.jp", "BOOK☆WALKER"),
    ("webtoons.com", "WEBTOON"),
    ("shonenjumpplus.com", "少年ジャンプ+"),
    ("syosetu.com", "小説家になろう"),
    ("kakuyomu.jp", "カクヨム"),
];

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map(|x| x.1).unwrap_or(url);
    let h = rest.split(['/', '?', '#']).next().unwrap_or("");
    h.rsplit('@').next().unwrap_or(h).split(':').next().unwrap_or("")
}

pub fn site(url: &str) -> String {
    let h = host(url).to_ascii_lowercase();
    let known = SITES.iter().find(|(s, _)| h == *s || h.ends_with(&format!(".{s}")) || (*s == "pinterest.com" && (h.starts_with("pinterest.") || h.contains(".pinterest."))));
    known.map(|(_, n)| n.to_string()).unwrap_or_else(|| h.trim_start_matches("www.").to_string())
}

/// Sites whose links are pages to read, never something the video player can open.
pub fn is_reading_site(url: &str) -> bool {
    let s = site(url);
    s != "X" && SITES.iter().any(|(_, n)| *n == s)
}

static PIXIV_ART: Lazy<Regex> = Lazy::new(|| Regex::new(r"^/(?:[a-z]{2}/)?artworks/(\d+)").unwrap());
static PIXIV_OLD: Lazy<Regex> = Lazy::new(|| Regex::new(r"[?&]illust_id=(\d+)").unwrap());
static PIXIV_NOVEL: Lazy<Regex> = Lazy::new(|| Regex::new(r"/novel/(show\.php\?(?:.*&)?id=|series/)(\d+)").unwrap());
static X_POST: Lazy<Regex> = Lazy::new(|| Regex::new(r"^/([A-Za-z0-9_]{1,20})/status/(\d+)").unwrap());
static PIN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^/pin/(?:[^/]*--)?(\d+)").unwrap());

pub struct Link {
    /// One address per page, without tracking, so the same page is recognised again.
    pub url: String,
    pub title: String,
    /// illustration, comic or novel, if the address tells.
    pub kind: Option<&'static str>,
    /// Whose account it is on, if the address tells.
    pub author: Option<String>,
}

pub fn pixiv_url(id: u64) -> String {
    format!("https://www.pixiv.net/artworks/{id}")
}

pub fn parse(url: &str) -> Result<Link> {
    let url = url.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) || host(url).is_empty() || url.contains(char::is_whitespace) {
        bail!("請貼上 https:// 開頭的網址");
    }
    let name = site(url);
    let after = &url[url.find("://").unwrap() + 3..];
    let path = &after[after.find('/').unwrap_or(after.len())..];
    let link = |url: String, title: String, kind, author| Ok(Link { url, title, kind, author });
    match name.as_str() {
        "Pixiv" => {
            if let Some(c) = PIXIV_NOVEL.captures(path) {
                return link(format!("https://www.pixiv.net/novel/{}{}", if c[1].starts_with("series") { "series/" } else { "show.php?id=" }, &c[2]), format!("Pixiv 小說 {}", &c[2]), Some("novel"), None);
            }
            if let Some(c) = PIXIV_ART.captures(path).or_else(|| PIXIV_OLD.captures(path)) {
                return link(format!("https://www.pixiv.net/artworks/{}", &c[1]), format!("Pixiv {}", &c[1]), Some("illustration"), None);
            }
        }
        "X" => {
            if let Some(c) = X_POST.captures(path) {
                return link(format!("https://x.com/{}/status/{}", &c[1], &c[2]), format!("@{} 的貼文", &c[1]), Some("illustration"), Some(c[1].to_string()));
            }
        }
        "Pinterest" => {
            if let Some(c) = PIN.captures(path) {
                return link(format!("https://www.pinterest.com/pin/{}/", &c[1]), format!("Pinterest {}", &c[1]), Some("illustration"), None);
            }
        }
        _ => {}
    }
    // Other pages keep their address, minus the tracking part.
    let clean = match url.split_once('?') {
        Some((p, q)) => {
            let (q, frag) = q.split_once('#').map(|(q, f)| (q, format!("#{f}"))).unwrap_or((q, String::new()));
            let keep: Vec<&str> = q.split('&').filter(|kv| !kv.starts_with("utm_") && !kv.starts_with("fbclid=") && !kv.starts_with("gclid=")).collect();
            if keep.is_empty() { format!("{p}{frag}") } else { format!("{p}?{}{frag}", keep.join("&")) }
        }
        None => url.to_string(),
    };
    let kind = match name.as_str() {
        "小説家になろう" | "カクヨム" => Some("novel"),
        "WEBTOON" | "少年ジャンプ+" => Some("comic"),
        _ => None,
    };
    link(clean, name, kind, None)
}

/// Save a page: to an episode (`episodeId`), to a work (`workId`), or as a new work.
/// Returns { workId, mediaId, existing }.
pub fn add(s: &Store, a: &Value) -> Result<Value> {
    let l = parse(&arg::<String>(a, "url")?)?;
    let work_of = |media: i64| -> Result<Option<i64>> { Ok(s.play_context(media)?.work.map(|w| w.id)) };
    let given = opt::<String>(a, "title")?.filter(|t| !t.trim().is_empty());
    let target = (opt::<i64>(a, "episodeId")?, opt::<i64>(a, "workId")?);
    if let Some(m) = s.media_by_uri(&l.url)?.filter(|m| m.episode_id.is_some()) {
        if target.0.is_some_and(|e| m.episode_id != Some(e)) {
            bail!("這個連結已經存在作品庫的另一部作品裡");
        }
        return Ok(json!({ "workId": work_of(m.id)?, "mediaId": m.id, "existing": true }));
    }
    let tx = s.conn.unchecked_transaction()?;
    let episode = match target {
        (Some(e), _) => e,
        (None, Some(w)) => {
            let season = match s.seasons(w)?.first() {
                Some(x) => x.id,
                None => s.add_season(w, Some(1), "", season_kind(&s.get_work(w)?.kind))?.id,
            };
            s.add_episode(season, None, given.as_deref().unwrap_or(&l.title), "main")?.id
        }
        _ => {
            let kind = opt::<String>(a, "kind")?.or(l.kind.map(String::from)).unwrap_or("illustration".into());
            let w = s.create_work(&kind, given.as_deref().unwrap_or(&l.title))?;
            if let Some(name) = opt::<String>(a, "author")?.filter(|n| !n.trim().is_empty()).or(l.author) {
                s.add_work_creator(w.id, &name, if kind == "illustration" { "artist" } else { "original" })?;
            }
            let season = s.add_season(w.id, Some(1), "", season_kind(&w.kind))?;
            s.add_episode(season.id, None, "", "main")?.id
        }
    };
    let m = s.get_or_create_media(SOURCE, &l.url, given.as_deref().unwrap_or(&l.title))?;
    let format = match s.play_kind(episode)?.as_str() {
        "novel" => "text",
        "illustration" => "image",
        _ => "pages",
    };
    s.conn.execute("UPDATE media SET format=?2, source=?3, hidden=0 WHERE id=?1", params![m.id, format, SOURCE])?;
    s.attach_media(m.id, Some(episode))?;
    tx.commit()?;
    Ok(json!({ "workId": work_of(m.id)?, "mediaId": m.id, "existing": false }))
}

pub fn season_kind(work_kind: &str) -> &'static str {
    match work_kind {
        "illustration" => "art",
        "comic" | "novel" => "book",
        _ => "tv",
    }
}

impl Store {
    fn play_kind(&self, episode: i64) -> Result<String> {
        self.conn
            .query_row("SELECT w.kind FROM works w JOIN seasons s ON s.work_id=w.id JOIN episodes e ON e.season_id=s.id WHERE e.id=?1", [episode], |r| r.get(0))
            .map_err(|_| anyhow!("找不到集數 #{episode}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let u = |s: &str| parse(s).map(|l| (l.url, l.kind.unwrap_or("")));
        assert_eq!(u("https://www.pixiv.net/en/artworks/12345678?utm=1#x").unwrap(), ("https://www.pixiv.net/artworks/12345678".into(), "illustration"));
        assert_eq!(u("https://www.pixiv.net/member_illust.php?mode=medium&illust_id=555").unwrap().0, "https://www.pixiv.net/artworks/555");
        assert_eq!(u("https://www.pixiv.net/novel/show.php?id=987").unwrap(), ("https://www.pixiv.net/novel/show.php?id=987".into(), "novel"));
        assert_eq!(u("https://twitter.com/some_one/status/1234567890?s=20").unwrap().0, "https://x.com/some_one/status/1234567890");
        assert_eq!(u("https://jp.pinterest.com/pin/998877/").unwrap().0, "https://www.pinterest.com/pin/998877/");
        assert_eq!(u("https://ncode.syosetu.com/n1234ab/?utm_source=x").unwrap(), ("https://ncode.syosetu.com/n1234ab/".into(), "novel"));
        assert_eq!(u("https://example.com/a?id=1&utm_medium=z").unwrap().0, "https://example.com/a?id=1");
        for bad in ["javascript:alert(1)", "file:///etc/passwd", "https://", "pixiv.net/artworks/1", "https://a b"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(site("https://evilpixiv.net/artworks/1"), "evilpixiv.net");
        assert!(is_reading_site("https://www.pixiv.net/artworks/1") && !is_reading_site("https://x.com/a/status/1") && !is_reading_site("https://www.youtube.com/watch?v=1"));
    }
}
