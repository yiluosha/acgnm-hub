use super::*;
use crate::parse::parse_filename;
use serde_json::Value;

pub struct YouTube {
    pub tools: Tools,
}

fn is_youtube(url: &str) -> bool {
    let u = url.to_ascii_lowercase();
    u.contains("youtube.com/") || u.contains("youtu.be/") || u.contains("music.youtube.com/")
}

impl Provider for YouTube {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "youtube".into(),
            name: "YouTube".into(),
            can_list: true,
            can_search: true,
            can_download: true,
            note: "透過 yt-dlp。播放清單 / 頻道可用來追蹤新集數。".into(),
        }
    }
    fn can_handle(&self, url: &str) -> bool {
        is_youtube(url)
    }
    fn resolve(&self, url: &str) -> Result<Playable> {
        // mpv's ytdl_hook resolves the stream itself; we only normalise the URL.
        Ok(Playable { uri: url.trim().into(), ..Default::default() })
    }
    fn list(&self, url: &str) -> Result<Vec<RemoteItem>> {
        ytdlp_list(&self.tools, url)
    }
    fn search(&self, query: &str) -> Result<Vec<RemoteItem>> {
        ytdlp_list(&self.tools, &format!("ytsearch20:{query}"))
    }
    fn download(&self, item: &RemoteItem, dir: &Path) -> Result<PathBuf> {
        ytdlp_download(&self.tools, &item.url, dir)
    }
}

fn entry_to_item(e: &Value) -> Option<RemoteItem> {
    let id = e.get("id")?.as_str()?.to_string();
    let title = e.get("title").and_then(Value::as_str).unwrap_or(&id).to_string();
    let url = e
        .get("webpage_url")
        .or_else(|| e.get("url"))
        .and_then(Value::as_str)
        .map(|u| if u.starts_with("http") { u.to_string() } else { format!("https://www.youtube.com/watch?v={u}") })
        .unwrap_or_else(|| format!("https://www.youtube.com/watch?v={id}"));
    let published = e
        .get("timestamp")
        .and_then(Value::as_i64)
        .or_else(|| e.get("release_timestamp").and_then(Value::as_i64))
        .or_else(|| e.get("upload_date").and_then(Value::as_str).and_then(parse_ymd));
    let parsed = parse_filename(&title, &[]);
    Some(RemoteItem {
        guid: id,
        title,
        url,
        download_url: None,
        episode: parsed.episode,
        season: parsed.season,
        published,
        duration: e.get("duration").and_then(Value::as_f64),
        thumbnail: e
            .get("thumbnails")
            .and_then(Value::as_array)
            .and_then(|t| t.last())
            .and_then(|t| t.get("url"))
            .and_then(Value::as_str)
            .or_else(|| e.get("thumbnail").and_then(Value::as_str))
            .map(String::from),
        single: false,
    })
}

fn parse_ymd(s: &str) -> Option<i64> {
    if s.len() != 8 {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[4..6].parse().ok()?;
    let d: i64 = s[6..8].parse().ok()?;
    // days from civil (Howard Hinnant)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400)
}

pub fn ytdlp_list(tools: &Tools, url: &str) -> Result<Vec<RemoteItem>> {
    let out = tools
        .ytdlp_command()
        .args(["-J", "--flat-playlist", "--no-warnings", "--ignore-no-formats-error", "--", url])
        .output()
        .map_err(|e| anyhow!("無法執行 yt-dlp（{}）：{e}", tools.ytdlp.display()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("yt-dlp 讀取失敗：{}", err.lines().last().unwrap_or("未知錯誤"));
    }
    Ok(parse_list(&serde_json::from_slice(&out.stdout)?))
}

fn parse_list(v: &Value) -> Vec<RemoteItem> {
    let mut items = vec![];
    match v.get("entries").and_then(Value::as_array) {
        Some(entries) => {
            for e in entries {
                // Channel pages nest tabs (Videos / Shorts) as playlists.
                if let Some(inner) = e.get("entries").and_then(Value::as_array) {
                    items.extend(inner.iter().filter_map(entry_to_item));
                } else if let Some(i) = entry_to_item(e) {
                    items.push(i);
                }
            }
        }
        None => items.extend(entry_to_item(v).map(|i| RemoteItem { single: true, ..i })),
    }
    items
}

fn download_args(tools: &Tools, url: &str, dir: &Path) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = ["--no-warnings", "--no-progress", "--no-playlist"].map(Into::into).into();
    match &tools.ffmpeg {
        Some(f) => {
            a.extend(["--ffmpeg-location".into(), f.into()]);
            a.extend(["-f", "bv*[height<=1080]+ba/b", "--merge-output-format", "mkv", "--embed-subs", "--sub-langs", "zh.*,ja,en"].map(Into::into));
        }
        // Without ffmpeg, separate streams would stay two files: take one that already has picture and sound.
        None => a.extend(["-f", "b[height<=1080]/b"].map(Into::into)),
    }
    a.extend(["--print", "after_move:filepath", "-o"].map(Into::into));
    a.push(dir.join("%(title).150B [%(id)s].%(ext)s").into());
    a.extend(["--", url].map(Into::into));
    a
}

pub fn ytdlp_download(tools: &Tools, url: &str, dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let out = tools
        .ytdlp_command()
        .args(download_args(tools, url, dir))
        .output()
        .map_err(|e| anyhow!("無法執行 yt-dlp：{e}"))?;
    if !out.status.success() {
        let hint = if tools.ffmpeg.is_none() { "（找不到 ffmpeg，只能下載影音合一的格式）" } else { "" };
        bail!("下載失敗：{}{hint}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let path = stdout.lines().map(str::trim).rfind(|l| !l.is_empty()).ok_or_else(|| anyhow!("下載完成但找不到檔案路徑"))?;
    if !Path::new(path).is_file() {
        bail!("下載完成但找不到檔案：{path}");
    }
    Ok(PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ymd() {
        assert_eq!(parse_ymd("20240101"), Some(1704067200));
    }
    #[test]
    fn entry() {
        let e: Value = serde_json::json!({"id":"abc","title":"【MAD】Frieren 第3話","url":"abc","duration":600.0,"upload_date":"20240101"});
        let i = entry_to_item(&e).unwrap();
        assert_eq!(i.url, "https://www.youtube.com/watch?v=abc");
        assert_eq!(i.episode, Some(3.0));
        assert_eq!(i.published, Some(1704067200));
    }
    #[test]
    fn list_or_single_video() {
        let e = serde_json::json!({"id":"abc","title":"Song"});
        assert!(parse_list(&e)[0].single);
        assert!(!parse_list(&serde_json::json!({ "entries": [e] }))[0].single, "a playlist with one video is a playlist");
    }

    #[test]
    fn one_file_without_ffmpeg() {
        let format = |ffmpeg: Option<PathBuf>| {
            let a = download_args(&Tools { ytdlp: "yt-dlp".into(), ffmpeg }, "https://x/1", Path::new("d"));
            let s: Vec<String> = a.iter().map(|x| x.to_string_lossy().into_owned()).collect();
            (s[s.iter().position(|x| x == "-f").unwrap() + 1].clone(), s.contains(&"--ffmpeg-location".to_string()))
        };
        let (f, located) = format(None);
        assert!(!f.contains('+') && !located, "{f}");
        let (f, located) = format(Some("bin/ffmpeg".into()));
        assert!(f.contains('+') && located, "{f}");
    }

    /// A stand-in for yt-dlp that prints `printed`.
    fn fake_ytdlp(dir: &Path, printed: &str) -> Tools {
        std::fs::write(dir.join("printed.txt"), printed).unwrap();
        let exe = dir.join(if cfg!(windows) { "fake.cmd" } else { "fake.sh" });
        std::fs::write(&exe, if cfg!(windows) { "@type \"%~dp0printed.txt\"\r\n" } else { "#!/bin/sh\ncat \"$(dirname \"$0\")/printed.txt\"\n" }).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        Tools { ytdlp: exe, ffmpeg: None }
    }

    #[test]
    fn download_returns_only_a_file_that_exists() {
        let dir = std::env::temp_dir().join(format!("acgnm-ytdlp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("葬送のフリーレン 第1話 [abc].mkv");
        let tools = fake_ytdlp(&dir, &format!("{}\n", file.display()));
        assert!(ytdlp_download(&tools, "https://x/1", &dir).is_err(), "never written");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(ytdlp_download(&tools, "https://x/1", &dir).unwrap(), file);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
