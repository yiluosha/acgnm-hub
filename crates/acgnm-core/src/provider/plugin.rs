//! External provider plugins — the "接任意 online 片源" interface.
//!
//! A plugin is a folder with `plugin.json`:
//! ```json
//! { "id": "mysite", "name": "My Site", "command": ["python", "main.py"],
//!   "handles": ["^https?://(www\\.)?mysite\\.tv/"], "capabilities": ["resolve", "list", "search", "download"] }
//! ```
//! For each call the app runs `command` in the plugin folder, writes one JSON request line to stdin
//! (`{"method":"resolve","params":{"url":"..."}}`) and reads one JSON line from stdout:
//! `{"result": ...}` or `{"error": "message"}`. See `plugins/example-python`.

use super::*;
use regex::Regex;
use serde_json::{json, Value};
use std::io::Write;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub handles: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub note: String,
}

pub struct PluginProvider {
    pub manifest: PluginManifest,
    pub dir: PathBuf,
    patterns: Vec<Regex>,
}

pub fn load_plugins(root: &Path) -> Vec<PluginProvider> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(root) else { return out };
    for e in rd.flatten() {
        let mf = e.path().join("plugin.json");
        let Ok(text) = std::fs::read_to_string(&mf) else { continue };
        match serde_json::from_str::<PluginManifest>(&text) {
            Ok(m) if !m.command.is_empty() => {
                let patterns = m.handles.iter().filter_map(|p| Regex::new(p).ok()).collect();
                out.push(PluginProvider { manifest: m, dir: e.path(), patterns });
            }
            Ok(_) => log::warn!("plugin {} has no command", mf.display()),
            Err(err) => log::warn!("bad plugin manifest {}: {err}", mf.display()),
        }
    }
    out
}

impl PluginProvider {
    fn has(&self, cap: &str) -> bool {
        self.manifest.capabilities.iter().any(|c| c == cap)
    }

    /// The program to run: a file in the plugin folder first (the system only searches PATH), then PATH.
    fn program(&self) -> PathBuf {
        let name = &self.manifest.command[0];
        let own = self.dir.join(name);
        [own.clone(), self.dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))].into_iter().find(|p| p.is_file()).unwrap_or_else(|| PathBuf::from(name))
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Value> {
        let mut cmd = quiet_command(self.program());
        cmd.args(&self.manifest.command[1..])
            .current_dir(&self.dir)
            // Both ends of the protocol are UTF-8; Python on Windows would use the system code page.
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| anyhow!("無法啟動 plugin {}：{e}", self.manifest.id))?;
        {
            let mut stdin = child.stdin.take().unwrap();
            writeln!(stdin, "{}", json!({ "method": method, "params": params }))?;
        }
        let out = child.wait_with_output()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let line = stdout.lines().rev().find(|l| l.trim_start().starts_with('{')).ok_or_else(|| {
            anyhow!("plugin {} 沒有回應：{}", self.manifest.id, String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""))
        })?;
        let v: Value = serde_json::from_str(line)?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            bail!("plugin {}：{}", self.manifest.id, e.as_str().map(String::from).unwrap_or_else(|| e.to_string()));
        }
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }
}

impl Provider for PluginProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: format!("plugin:{}", self.manifest.id),
            name: self.manifest.name.clone(),
            can_list: self.has("list"),
            can_search: self.has("search"),
            can_download: self.has("download"),
            note: self.manifest.note.clone(),
        }
    }
    fn can_handle(&self, url: &str) -> bool {
        self.patterns.iter().any(|p| p.is_match(url))
    }
    fn resolve(&self, url: &str) -> Result<Playable> {
        Ok(serde_json::from_value(self.call("resolve", json!({ "url": url }))?)?)
    }
    fn list(&self, url: &str) -> Result<Vec<RemoteItem>> {
        let mut items: Vec<RemoteItem> = serde_json::from_value(self.call("list", json!({ "url": url }))?)?;
        for i in &mut items {
            let parsed = crate::parse::parse_filename(&i.title, &[]);
            i.episode = i.episode.or(parsed.episode);
            i.season = i.season.or(parsed.season);
        }
        Ok(items)
    }
    fn search(&self, query: &str) -> Result<Vec<RemoteItem>> {
        Ok(serde_json::from_value(self.call("search", json!({ "query": query }))?)?)
    }
    fn download(&self, item: &RemoteItem, dir: &Path) -> Result<PathBuf> {
        let v = self.call("download", json!({ "item": item, "dir": dir }))?;
        let path = self.dir.join(v.as_str().ok_or_else(|| anyhow!("plugin 沒有回傳檔案路徑"))?);
        if !path.is_file() {
            bail!("下載完成但找不到檔案：{}", path.display());
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_plugin_roundtrip() {
        let python = if cfg!(windows) { "python" } else { "python3" };
        if !quiet_command(python).arg("--version").output().map(|o| o.status.success()).unwrap_or(false) {
            return; // no working Python here
        }
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let mut plugins = load_plugins(&dir);
        let p = plugins.iter_mut().find(|p| p.manifest.id == "example").expect("example plugin");
        p.manifest.command[0] = python.into();
        assert!(p.can_handle("https://example.org/show"));
        assert!(!p.can_handle("https://other.site/"));
        let items = p.list("https://example.org/show").unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[1].episode, Some(2.0));
        let r = p.resolve("https://example.org/watch/1").unwrap();
        assert_eq!(r.headers[0].0, "Referer");
        assert!(p.download(&items[0], Path::new("/tmp")).is_err());
        // Text outside the Windows code page survives both directions.
        assert_eq!(p.search("葬送 第 5 集 한국 🎬").unwrap()[0].title, "Result for 葬送 第 5 集 한국 🎬");
        // Also from a plugin that knows nothing about encodings. (Echoing the query would hide two wrong conversions.)
        let plain = r#"import json; print(json.dumps({"result":[{"title":"\u7b2c 5 \u96c6 \U0001f3ac"}]}, ensure_ascii=False))"#;
        p.manifest.command = vec![python.into(), "-c".into(), plain.into()];
        assert_eq!(p.search("x").unwrap()[0].title, "第 5 集 🎬");
    }

    #[test]
    fn program_in_the_plugin_folder() {
        let dir = std::env::temp_dir().join(format!("acgnm-plugin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("reply.json"), r#"{"result":[{"guid":"1","title":"Show S2 - 05"},{"guid":"2","title":"Show S2 - 06","episode":18},{"guid":"3","title":"Show S2 - 07","season":3}]}"#).unwrap();
        let name = if cfg!(windows) { "mysite.cmd" } else { "mysite.sh" };
        std::fs::write(dir.join(name), if cfg!(windows) { "@type reply.json\r\n" } else { "#!/bin/sh\ncat reply.json\n" }).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(dir.join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let manifest = PluginManifest { id: "mysite".into(), name: "My Site".into(), command: vec![name.into()], handles: vec![], capabilities: vec!["list".into()], note: String::new() };
        let p = PluginProvider { manifest, dir: dir.clone(), patterns: vec![] };
        let items = p.list("https://mysite.tv/").unwrap();
        let read: Vec<_> = items.iter().map(|i| (i.season, i.episode)).collect();
        assert_eq!(read, [(Some(2), Some(5.0)), (Some(2), Some(18.0)), (Some(3), Some(7.0))], "what the plugin leaves out is read from the title");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
