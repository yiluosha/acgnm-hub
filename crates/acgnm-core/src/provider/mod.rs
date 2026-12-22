//! Video source providers.
//!
//! Built in: `local`, `youtube` (yt-dlp), `url` (anything mpv / yt-dlp can open), `feed` (RSS/Atom),
//! `bahamut` (opens the official page only) and external `plugin:<id>` providers that speak JSON over stdio.

mod bahamut;
mod feed;
mod plugin;
mod youtube;

pub use feed::parse_feed;
pub use plugin::{PluginManifest, PluginProvider};

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// What the player should open.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playable {
    pub uri: String,
    pub title: String,
    /// HTTP headers mpv should send (e.g. Referer).
    pub headers: Vec<(String, String)>,
    /// Open in an in-app web window on the official site instead of mpv.
    pub external_page: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteItem {
    /// Stable id used to detect new items (video id, feed guid...).
    pub guid: String,
    pub title: String,
    /// Page / stream URL to play.
    pub url: String,
    /// Direct download link if different from `url` (feed enclosure, magnet...).
    pub download_url: Option<String>,
    pub episode: Option<f64>,
    pub season: Option<u32>,
    pub published: Option<i64>,
    pub duration: Option<f64>,
    pub thumbnail: Option<String>,
    /// The listed URL is this one video itself, not a playlist that contains it.
    #[serde(skip)]
    pub single: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub can_list: bool,
    pub can_search: bool,
    pub can_download: bool,
    pub note: String,
}

pub trait Provider: Send + Sync {
    fn info(&self) -> ProviderInfo;
    fn can_handle(&self, url: &str) -> bool;
    fn resolve(&self, url: &str) -> Result<Playable>;
    fn list(&self, _url: &str) -> Result<Vec<RemoteItem>> {
        bail!("{} 不支援讀取清單", self.info().name)
    }
    fn search(&self, _query: &str) -> Result<Vec<RemoteItem>> {
        bail!("{} 不支援搜尋", self.info().name)
    }
    /// Download to `dir`, return the saved file path.
    fn download(&self, _item: &RemoteItem, _dir: &Path) -> Result<PathBuf> {
        bail!("{} 不支援下載", self.info().name)
    }
}

/// External tools the providers use.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    pub ytdlp: PathBuf,
    /// Needed to join separate video and audio streams. None: only ready-made files can be downloaded.
    pub ffmpeg: Option<PathBuf>,
}

impl Tools {
    pub fn discover(bin_dir: Option<&Path>) -> Self {
        let exe = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
        let ytdlp = bin_dir.map(|d| d.join(exe)).filter(|p| p.exists()).unwrap_or_else(|| PathBuf::from(exe));
        let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        let on_path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
        let ffmpeg = bin_dir.map(Path::to_path_buf).into_iter().chain(on_path).map(|d| d.join(exe)).find(|p| p.is_file());
        Tools { ytdlp, ffmpeg }
    }

    /// yt-dlp with UTF-8 output: on Windows it otherwise writes to a pipe in the system code page.
    pub fn ytdlp_command(&self) -> Command {
        let mut c = quiet_command(&self.ytdlp);
        c.args(["--encoding", "utf-8"]);
        c
    }
}

/// A `Command` that doesn't flash a console window on Windows.
pub fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

pub fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(60))
        .user_agent(concat!("ACGNM-Hub/", env!("CARGO_PKG_VERSION")))
        .build()
}

struct LocalProvider;
impl Provider for LocalProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo { id: "local".into(), name: "本機檔案".into(), can_list: false, can_search: false, can_download: false, note: String::new() }
    }
    fn can_handle(&self, url: &str) -> bool {
        !url.contains("://") || url.starts_with("file://")
    }
    fn resolve(&self, url: &str) -> Result<Playable> {
        let p = file_path(url);
        if !Path::new(p).exists() {
            bail!("找不到檔案：{p}");
        }
        Ok(Playable { uri: p.into(), ..Default::default() })
    }
}

/// Generic URL: mpv plays it directly, its ytdl_hook covers the ~1800 sites yt-dlp supports.
struct UrlProvider {
    tools: Tools,
}
impl Provider for UrlProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "url".into(),
            name: "網址（yt-dlp 支援的網站、直連影片、串流）".into(),
            can_list: true,
            can_search: false,
            can_download: true,
            note: String::new(),
        }
    }
    fn can_handle(&self, url: &str) -> bool {
        url.contains("://")
    }
    fn resolve(&self, url: &str) -> Result<Playable> {
        Ok(Playable { uri: url.into(), ..Default::default() })
    }
    fn list(&self, url: &str) -> Result<Vec<RemoteItem>> {
        youtube::ytdlp_list(&self.tools, url)
    }
    fn download(&self, item: &RemoteItem, dir: &Path) -> Result<PathBuf> {
        let link = item.download_url.as_deref().unwrap_or(&item.url);
        if is_torrent(link) {
            bail!("BT 連結請用「交給系統程式開啟」動作，交給你自己的下載工具");
        }
        if looks_like_direct_media(link) {
            return feed::http_download(link, dir, &item.title);
        }
        youtube::ytdlp_download(&self.tools, link, dir)
    }
}

/// Links for a BitTorrent client: nothing here can play or download them.
pub fn is_torrent(link: &str) -> bool {
    link.starts_with("magnet:") || link.split(['?', '#']).next().unwrap_or(link).ends_with(".torrent")
}

/// The path in a `file://` URL, or the text itself.
fn file_path(input: &str) -> &str {
    let Some(p) = input.strip_prefix("file://") else { return input };
    // file:///C:/x: the slash before the drive isn't part of a Windows path.
    p.strip_prefix('/').filter(|r| r.as_bytes().get(1) == Some(&b':')).unwrap_or(p)
}

/// What was typed without the quotes Explorer's "copy as path" adds, and as a path if it is a `file://` URL.
pub(crate) fn typed_path(input: &str) -> &str {
    file_path(input.trim().trim_matches('"').trim())
}

/// What was typed, pasted or picked, as it goes into the library: a file that exists, in its one spelling, or
/// a URL. `www.youtube.com/watch?v=…` gets the https:// that browsers leave out.
pub fn normalize_input(input: &str) -> Result<String> {
    let s = input.trim().trim_matches('"').trim();
    if s.is_empty() {
        bail!("請輸入檔案或網址");
    }
    if s.contains("://") && !s.starts_with("file://") {
        return Ok(s.to_string());
    }
    let path = Path::new(file_path(s));
    if path.exists() {
        return Ok(crate::paths::canonical(path).to_string_lossy().into_owned());
    }
    if is_web_address(s) {
        return Ok(format!("https://{s}"));
    }
    bail!("找不到檔案：{s}")
}

/// `www.site.tv` or `site.tv/something`, without a scheme.
fn is_web_address(s: &str) -> bool {
    if s.contains(char::is_whitespace) || s.contains('\\') {
        return false;
    }
    let host = s.split(['/', '?', '#', ':']).next().unwrap_or("");
    let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-');
    let tld = host.rsplit('.').next().unwrap_or("");
    host.contains('.') && host.split('.').all(label) && tld.chars().count() >= 2 && tld.chars().all(char::is_alphabetic) && (s.starts_with("www.") || s.contains('/'))
}

pub fn looks_like_direct_media(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('.').next().map(crate::parse::is_video_ext).unwrap_or(false)
}

pub struct Providers {
    pub tools: Tools,
    list: Vec<Arc<dyn Provider>>,
}

impl Providers {
    pub fn new(tools: Tools, plugin_dirs: &[PathBuf]) -> Self {
        let mut list: Vec<Arc<dyn Provider>> = vec![
            Arc::new(LocalProvider),
            Arc::new(bahamut::Bahamut),
            Arc::new(youtube::YouTube { tools: tools.clone() }),
            Arc::new(feed::FeedProvider { tools: tools.clone() }),
        ];
        for dir in plugin_dirs {
            for p in plugin::load_plugins(dir) {
                list.push(Arc::new(p));
            }
        }
        list.push(Arc::new(UrlProvider { tools: tools.clone() }));
        Providers { tools, list }
    }

    pub fn infos(&self) -> Vec<ProviderInfo> {
        self.list.iter().map(|p| p.info()).collect()
    }

    pub fn get(&self, id: &str) -> Result<Arc<dyn Provider>> {
        self.list.iter().find(|p| p.info().id == id).cloned().ok_or_else(|| anyhow!("找不到片源 {id}"))
    }

    /// Pick a provider for a URL. Plugins and specific providers win over the generic URL provider.
    pub fn for_url(&self, url: &str) -> Result<Arc<dyn Provider>> {
        self.list
            .iter()
            .filter(|p| p.info().id != "feed")
            .find(|p| p.can_handle(url))
            .cloned()
            .ok_or_else(|| anyhow!("沒有片源能開啟 {url}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_addresses_and_files() {
        assert_eq!(normalize_input(" www.youtube.com/watch?v=abc ").unwrap(), "https://www.youtube.com/watch?v=abc");
        assert_eq!(normalize_input("youtu.be/abc").unwrap(), "https://youtu.be/abc");
        assert_eq!(normalize_input("example.org:8080/a.mp4").unwrap(), "https://example.org:8080/a.mp4");
        assert_eq!(normalize_input("https://example.org/a").unwrap(), "https://example.org/a");
        for missing in ["", "ep 01.mkv", "ep01.mkv", r"C:\nowhere\www.a.com\x.mkv", "C:/nowhere/x.mkv", "/nowhere/a.tv/x.mkv"] {
            assert!(normalize_input(missing).is_err(), "{missing}");
        }
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("ep01.mkv");
        std::fs::write(&f, b"x").unwrap();
        let want = crate::paths::canonical(&f).to_string_lossy().into_owned();
        assert_eq!(normalize_input(&f.to_string_lossy()).unwrap(), want);
        // Explorer's "copy as path" adds quotes.
        assert_eq!(normalize_input(&format!("\"{}\"", f.display())).unwrap(), want);
        #[cfg(windows)]
        assert_eq!(normalize_input(&format!("file:///{}", f.to_string_lossy().replace('\\', "/"))).unwrap(), want);
    }
}
