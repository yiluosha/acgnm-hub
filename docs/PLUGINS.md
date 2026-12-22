# 片源 Plugin

任何線上片源都能接成 plugin。Plugin 是一個資料夾，放在以下任一位置（設定 → 片源與 Plugin 可以看到實際路徑）：

- `%APPDATA%\app.acgnm.player\plugins\<你的 plugin>\`
- 程式旁的 `plugins\<你的 plugin>\`

## plugin.json

```json
{
  "id": "mysite",
  "name": "My Site",
  "command": ["python", "main.py"],
  "handles": ["^https?://(www\\.)?mysite\\.tv/"],
  "capabilities": ["resolve", "list", "search", "download"],
  "note": "顯示在設定頁的說明"
}
```

- `command`：在 plugin 資料夾裡執行的指令。執行檔先在 plugin 資料夾裡找，沒有才用 PATH 裡的。可以是 `["mysite.exe"]`、`["node", "index.js"]`、`["python", "main.py"]`（Windows 上若 `python` 指到 Microsoft Store，改用 `["py", "-3", "main.py"]`）。
- `handles`：符合這些 regex 的網址會交給這個 plugin。plugin 比內建的通用網址片源優先。
- `capabilities`：支援哪些方法。

## 協定

每次呼叫，App 會啟動 `command`，寫一行 JSON 到 stdin，讀 stdout 的最後一行 JSON：

```
→ {"method": "resolve", "params": {"url": "https://mysite.tv/watch/123"}}
← {"result": {"uri": "https://cdn.mysite.tv/123.m3u8", "title": "第 5 集", "headers": [["Referer", "https://mysite.tv/"]], "externalPage": false}}
```

輸入和輸出都是 UTF-8。Python 不必另外設定，App 會替它設好 `PYTHONUTF8` 和 `PYTHONIOENCODING`；其他語言在 Windows 上可能預設用系統字碼頁，請自己指定 UTF-8，否則中日文標題會變成亂碼。

錯誤時回 `{"error": "說明"}`。

| method | params | result |
|---|---|---|
| `resolve` | `{url}` | `{uri, title, headers, externalPage}` — `uri` 給 mpv 播放；`externalPage: true` 表示改用 App 內的網頁視窗開 `uri` |
| `list` | `{url}` | `RemoteItem[]` — 系列／播放清單的集數，「追蹤新集數」用這個偵測新集 |
| `search` | `{query}` | `RemoteItem[]` |
| `download` | `{item, dir}` | 下載後檔案的完整路徑（字串）；檔案不存在會當成下載失敗 |

`RemoteItem`：

```json
{ "guid": "穩定不變的 id", "title": "標題", "url": "播放用網址", "downloadUrl": null,
  "episode": 5, "season": 2, "published": 1734000000, "duration": 1440, "thumbnail": null }
```

`guid` 用來判斷是不是新集數，同一集每次都要回一樣的值。`episode`、`season` 沒填的，App 會各自試著從標題解析。

完整範例：[`plugins/example-python`](../plugins/example-python)。

## 規範

只接你有權使用的來源。不要繞過 DRM、付費牆、地區限制或廣告機制。
