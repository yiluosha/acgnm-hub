# ACGNM Hub

看動畫、電影、漫畫、小說和插畫的輕量 Windows app，全部放在同一個作品庫。播放核心是 **mpv**，外殼是 **Tauri（Rust + WebView2）**，作品庫存在本機 **SQLite**。漫畫、小說、插畫的 Reader 在同一個程式裡，共用作品庫、tag、評分、留言與關聯；Game 模組之後再加。

架構與設計理由：[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)　·　Reader：[`docs/READER.md`](docs/READER.md)　·　平板與區網分享：[`docs/SHARING.md`](docs/SHARING.md)

## 功能

**播放**
- 本機檔案、YouTube 與 yt-dlp 支援的上千個網站、直連影片與串流；拖曳檔案進視窗就能播
- 速度 0.1×–4.0×，每 0.1 一格（Shift+. / Shift+,），變速不變調；音量 0–100%
- 「開啟檔案」一次選多支影片會依檔名排好，用上一集／下一集切換，各自記錄進度
- 每支影片各自記住播放位置（每 5 秒、暫停、切集、關閉時存），看到 92%（可調）或片尾剩不到 90 秒自動算看完
- 自動播放下一集（預設關閉，打開後倒數可取消）、跳過片頭／片尾（偵測 OP/ED 章節，或整季設定一次時間）
- 行為類的功能都有開關（設定 → 播放）：續播、自動下一集、自動跳片頭、換集保留速度、進度條上的留言標記、控制列自動隱藏、點畫面暫停、雙擊全螢幕、滾輪調音量
- 字幕／音軌切換、外掛字幕、字幕與音訊延遲微調、A-B 循環、單集循環、截圖、逐格、章節跳轉
- 快捷鍵參考 YouTube，全部可在設定中改（見 [`docs/SHORTCUTS.md`](docs/SHORTCUTS.md)）
- 預設深色主題，簡潔的浮動控制列，滑鼠不動會自動隱藏

**作品庫（anime 特化）**
- 加入資料夾後依檔名自動整理成 作品 → 季 → 集（支援 `[字幕組] 標題 - 05`、`S02E05`、`第二季 第05話`、`[標題][05][1080p]`、SP/OVA/NCOP/NCED、`12.5` 等）
- 關聯作品：前作、續作、外傳、衍生、原作、改編、總集篇……雙向自動推導（設「A 的原作是漫畫 B」，B 那邊自動顯示「改編：A」）
- 同世界觀、同作者的其他作品自動列出
- **同人作品**：作品自己的欄位，和 tag、官方關聯分開。作品頁「⋯ → 標記為同人作品」可連到一部或多部原作、整個系列，或先記名稱等之後加入再一鍵連上；原作頁會多一區「同人作品」，作品庫可以篩選只看或不看同人
- Tag 隨時新增、改名（改成已存在的名字會自動合併）、改色、分組、刪除
- 評分 0.0–10.0（一位小數），可評單集、季、整部作品、創作者
- 留言：可針對單集、整季、整部作品、創作者；用 `@12:34` 或 `@12:34-13:05` 標記片段，進度條上會出現標記，點一下就跳過去；可回覆、編輯
- 觀看狀態（待整理／想看／觀看中／看完／暫停／棄坑）、最愛、合併重複作品。開始看自動變「觀看中」、正篇全部看完自動變「看完」（可關；暫停、棄坑不會被改）。掃描到的新作品預設放進「待整理」，首頁會列出來，可在設定改成別的狀態
- 本機檔案被刪掉時不會移除作品：該集標成「檔案已刪除」，作品資料、評分、留言、看過紀錄都保留，點那一集可以改接線上片源；作品頁有「清除沒看過的」按鈕，只清掉沒看過、沒留言、沒評分的集數（也可在設定開成自動）
- 從 AniList 一鍵補資料：原文標題、別名、年份、簡介、封面、類型 tag、製作公司、原作者，並連結作品庫裡已有的前後作與原作（其餘可一鍵加入）

**自動抓新集數**
- 只在程式開著時檢查，關掉程式後不會在背景執行。預設「每次開啟時檢查一次」，可改成「開著時每 N 分鐘」或「只在我按的時候」
- 檢查內容：掃描作品庫資料夾 + 每部作品的追蹤來源。重新掃描時已經認得的檔案不會再分析，只找新增、刪除和移回來的檔案，也不讀影片內容
- 追蹤來源：YouTube 播放清單／頻道、RSS / Atom feed、任何 yt-dlp 能讀的清單、plugin 片源
- 有新集數時可以：只通知、自動加入作品庫（串流播放）、自動下載（yt-dlp / 直連）、交給系統預設程式（例如你自己的下載工具）
- 標題包含／排除規則（regex）、預覽來源、第一次檢查時既有項目只記錄不下載

**Reader：漫畫、小說、插畫**（見 [`docs/READER.md`](docs/READER.md)）
- 漫畫：cbz／zip／cbr／rar／7z 或圖片資料夾；單頁、雙頁、上下捲動，右到左或左到右，縮放，頁面縮圖，書籤
- 小說：epub／txt／html；**日中雙語對照**（並排、上下、點了才顯示，段落自動對齊，可以手動修正），直排，振假名，字級與底色，全文搜尋
- 插畫：圖片牆，一次選多張加 tag 或設同人原作
- 依檔名自動整理成 作品 → 卷／話；讀到哪裡、評分、留言（`@p12`、`@段120`）、關聯作品和動畫是同一套
- Pixiv、X、Pinterest 和書店的官方頁可以存成連結，在程式裡開官方頁面；不會自動抓圖或抓文章

**平板與區網分享**（預設關閉，見 [`docs/SHARING.md`](docs/SHARING.md)）
- 設定 → 平板與區網分享 → 打開 → 「配對新裝置」，用平板掃 QR code。同一個 Wi-Fi 裡就能用瀏覽器看作品庫、播放筆電的影片、讀漫畫和小說，進度、評分、留言是同一份
- 觸控播放器：點兩下快轉、速度每格 0.1×、字幕（含 ASS 的位置與顏色）、章節、留言標記、跳過片頭；斷線會自動重連並補送進度
- 瀏覽器播不了的格式（例如 10-bit H.264、AC-3／DTS 音訊、圖片字幕）會提示改用平板上的 mpv 或 VLC 開啟
- 只收同一個私人網段的連線，一定要配對，可隨時移除裝置；連線是沒有加密的 http，請只在信任的 Wi-Fi 開啟

**片源介面**
- 任意線上片源都能用 plugin 接：一個資料夾、一個 `plugin.json`、一支任何語言寫的程式（stdin/stdout JSON），見 [`docs/PLUGINS.md`](docs/PLUGINS.md)
- 巴哈姆特動畫瘋：用內建的官方網頁視窗播放（廣告照看），不抓串流；集數、評分、留言照樣記錄

## 在 Windows 上建置

需要：Windows 10/11、[Rust](https://rustup.rs)（含 Visual Studio C++ Build Tools）。

在專案資料夾裡**雙擊 `build.cmd`**，或在終端機執行：

```powershell
.\build.cmd
```

`build.cmd` 只對這一次執行用 `-ExecutionPolicy Bypass` 呼叫 PowerShell 腳本，所以從 zip 解壓縮出來的檔案也能直接跑，不用改系統的執行原則。想直接跑 `.ps1` 的話：

```powershell
Get-ChildItem -Recurse *.ps1 | Unblock-File   # 解除「從網路下載」的標記，只需一次
.\scripts\build-windows.ps1
```

腳本會：下載 mpv 與 yt-dlp 到 `dist-bin\`、安裝 tauri-cli（第一次）、跑核心測試、編譯，最後在 `dist\` 產出：
- `ACGNM Hub_0.1.0_x64-setup.exe`：安裝程式（裝在使用者資料夾，不需要系統管理員）
- `ACGNM-Hub-portable.zip`：免安裝版，資料存在程式旁的 `data\`
- `ACGNM-Hub-portable\`：同一份免安裝版，已解壓縮

**更新免安裝版**：重新建置時，`dist\ACGNM-Hub-portable\` 只會覆蓋程式檔（exe、`bin\`、`plugins\`），裡面的 `data\` 不會被刪除或取代；zip 永遠不含 `data\`。如果你把免安裝版放在別處，更新時把新 zip 解壓縮覆蓋過去即可，`data\` 會保留。整個免安裝版資料夾可以隨意搬移，作品庫跟著 `data\` 走（但作品庫裡記的影片路徑不會跟著變）。

**從 ACGNM Player（舊名）換過來**：程式以前叫 ACGNM Player，現在的 exe、免安裝版資料夾和安裝檔都改名了，作品庫的格式和內容不受影響。

1. 建置新版，得到 `dist\ACGNM-Hub-portable\`。先不要開啟。
2. **關閉舊程式**（舊的還開著時，開新的只會跳回舊視窗）。
3. 把舊的 `ACGNM-Player-portable\data\` 整個資料夾複製到 `ACGNM-Hub-portable\` 裡。
4. 開 `ACGNM Hub.exe`，確認作品庫和進度都在。舊資料夾先留著，確認沒問題再刪。

- exe 換了名字，有開區網分享的話，Windows 防火牆會再問一次，一樣允許「私人網路」。舊的捷徑和「用這個程式開啟」也要重新設定。
- 官方網頁的登入（巴哈姆特動畫瘋等）會保留：內部代號 `app.acgnm.player` 刻意沒有改，因為登入資料和安裝版的作品庫都放在用它命名的資料夾。
- 用安裝版的話，新版會讀到同一份作品庫，不必搬。新舊兩個程式會同時出現在「已安裝的應用程式」，請先確認新版正常，再移除舊的 ACGNM Player；移除時**不要勾「刪除應用程式資料」**，那會把兩版共用的作品庫一起刪掉。

也可以把 repo 推上 GitHub，`.github/workflows/windows.yml` 會在 Windows runner 自動建置並上傳這兩個檔案。

開發時：`cd app\src-tauri; cargo tauri dev`（UI 是純 HTML/CSS/JS，改完重新整理即可）。

## 資料位置

專案資料夾（`acgnm-hub\`）以外會用到的位置。標「通常」的是工具或 WebView2 的預設位置，尚未在 Windows 上實際確認。

**使用 app 時**

| 內容 | 安裝版 | 免安裝版 |
|---|---|---|
| 作品庫（`library.db`：進度、評分、留言、tag、設定）、封面、自訂 plugin、Reader 的縮圖暫存（`cache\`，可以隨時刪） | `%APPDATA%\app.acgnm.player\` | 程式旁的 `data\` |
| 介面快取與網頁登入（WebView2，巴哈等官方網頁視窗的 cookie 也在這裡） | 通常在 `%LOCALAPPDATA%\app.acgnm.player\EBWebView\` | 同左 |
| 截圖 | 「圖片」裡的 `ACGNM Screenshots\` | 同左 |
| 自動下載的新集數（可在設定改） | 「影片」裡的 `ACGNM\` | 同左 |

- **從舊版升級**：第一次開啟時會自動升級作品庫，升級前先在同一個資料夾留一份備份，檔名是舊版的版本號，例如 `library-backup-v5.db`。升級後不要再用舊版程式開同一份作品庫；要退回舊版：先關閉 app，把現在的 `library.db` 移到別的資料夾；如果旁邊還有 `library.db-wal` 和 `library.db-shm`（當機或強制結束後會留下），也一起移走，再把備份檔改名成 `library.db`。舊的 `-wal` 留在新的 `library.db` 旁邊會讓作品庫打不開。
- 備份：先關閉 app，再複製作品庫那個資料夾（`cache\` 可以不用）。正常關閉後 `library.db` 一個檔案就是完整的作品庫；如果旁邊有 `library.db-wal`，表示上次沒有正常關閉，要一起複製，或先開啟再關閉一次 app。影片、漫畫和小說的檔案本身不在裡面。
- 內附的 plugin 在程式旁的 `plugins\`。
- 官方網頁視窗（巴哈姆特動畫瘋等）和主視窗共用同一個 WebView2 設定檔，登入一次後，只要網站本身會記住登入，下次開啟就不必再登入。刪掉 `EBWebView\` 會清掉所有登入。

**只有建置時**

| 內容 | 位置 |
|---|---|
| Rust toolchain、下載的 crates、`tauri-cli` | `%USERPROFILE%\.rustup\`、`%USERPROFILE%\.cargo\` |
| Visual Studio C++ Build Tools、Windows SDK | Visual Studio 的安裝位置 |
| Tauri 打包工具（NSIS） | 通常在 `%LOCALAPPDATA%\tauri\` |

mpv 與 yt-dlp（`dist-bin\`）、編譯中間檔（`target\`，會很大，可用 `cargo clean` 清掉）和成品（`dist\`）都在專案資料夾裡。

## 專案結構

```
crates/acgnm-core   作品庫、檔名解析、掃描、評分留言、片源、追蹤新集數；`src/read/` 是 Reader 的核心（與 UI 無關，有單元測試）
crates/acgnm-share  區網分享：HTTP server、配對、串流（與 UI 無關，有測試）
crates/acgnm-mpv    mpv process + JSON IPC
app/src-tauri       Tauri 指令層
app/ui              介面：js/modules/ 每個功能一個模組；remote/ 是平板頁面專用的檔案
player/input.conf   mpv 獨立視窗模式用的快捷鍵
plugins/            plugin 範例
scripts/            Windows 建置腳本
```

## 授權

本專案程式碼 MIT。mpv（GPL/LGPL）與 yt-dlp（Unlicense）是以獨立程式方式呼叫，各自依其授權。
