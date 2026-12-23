# ACGNM Hub — 架構設計

> 版本 0.1（2026-12-21）。目標：Windows 上輕量、快速、好看、為 anime 特化的 video player，並能擴充成 Anime / Comic / Game / Novel / Movie 的整套 app。

## 1. 結論先講

**一個共用核心（core）＋ 多個模組（module），不是兩個獨立 app。**

| 層 | 內容 | 技術 |
|---|---|---|
| Playback engine | 解碼、渲染、字幕、音軌、hwdec | **mpv**（獨立 process，JSON IPC 控制） |
| App shell | 視窗、檔案系統、DB、背景排程 | **Tauri v2（Rust）**，UI 用系統內建 **WebView2** |
| Core（`acgnm-core` crate） | 作品庫資料模型、掃描、續播、評分、留言、tag、關聯、追蹤新集數 | Rust + SQLite（`rusqlite`，bundled） |
| Providers | 片源：local / YouTube / 任意 URL / 外部 plugin / 巴哈（僅開官方頁） | Rust trait + stdio JSON plugin 協定 |
| UI modules | Library、Player、Reader | 純 HTML/CSS/ES modules，無 framework、無 bundler |

「通用 video player」和「anime player」是**同一個 app 的兩種用法**：直接開任何影片檔就是通用 player（照樣記續播、可評分留言）；放進 library 就多了季、集數、關聯作品等 anime 功能。Movie 與 Anime 共用同一個 player module 和資料模型（`works.kind = movie`，一部電影 = 一個 work、一季、一集）。Comic / Novel / Illustration 由 Reader module 負責（[`READER.md`](READER.md)），共用同一個 library DB、tag、評分、留言、關聯（所以 anime → 原作漫畫/小說可以直接連過去）。

## 2. 為什麼選這套技術

**目標排序：快 > 輕 > 好看 > 好維護。**

- **mpv**：目前最強的開源播放核心。d3d11 + hwdec 硬解，啟動 < 200 ms，所有格式、ASS 特效字幕（anime 必要）、章節、`scaletempo2` 變速不變調、內建 `ytdl_hook`（YouTube 等上千個網站靠 yt-dlp）、GLSL shader（可接 Anime4K）。自己寫 player 引擎沒有意義。
- **Tauri v2 而不是 Electron**：Electron 每個 app 自帶一份 Chromium（~150 MB、RAM 200 MB+）；Tauri 用 Windows 10/11 內建的 WebView2，執行檔約 5–10 MB，閒置 RAM 約 30–60 MB。後端 Rust，掃描、DB、IPC 都很快。
- **UI 用 Web 技術**：最容易做到「簡潔又美觀」（動畫、模糊、排版、深色主題），也最容易模組化。無 framework、無 build step，啟動直接載入靜態檔。
- **mpv 嵌入方式**：mpv.exe 以 `--wid=<主視窗 HWND>` 畫在 Tauri 主視窗裡，WebView 設成透明蓋在上面當控制列（OSC）。這是 `tauri-plugin-mpv` 在 Windows 上驗證過的做法。若某台機器嵌入失敗，設定裡可切成「獨立視窗模式」（mpv 自己開窗，用我們的 input.conf / 設定），功能不變。
- **為什麼 mpv 用獨立 process 而非 libmpv**：crash 隔離、升級 mpv 只要換 exe、不需要 C 綁定；IPC 延遲 < 1 ms，對 player 控制沒有差別。之後要換 libmpv 只要換 `acgnm-mpv` crate 的實作。

考慮過但沒選：Qt/QML + libmpv（體積 40 MB+、外觀客製成本高）、WPF/WinUI（只能在 Windows 開發）、Electron（太重）、純 mpv + Lua（library UI 做不好）。

## 3. 模組切分

```
acgnm-hub/
├─ crates/
│  ├─ acgnm-core/      資料模型 + SQLite + 業務邏輯（與 UI 無關，可單獨測試）
│  │   ├─ db.rs          migrations、連線
│  │   ├─ model.rs       Work / Season / Episode / Media / Creator / Tag / Comment …
│  │   ├─ library.rs     CRUD、查詢、關聯（含反向關係自動推導）
│  │   ├─ parse.rs       anime 檔名解析：[字幕組] 標題 S2 - 05v2 [1080p].mkv
│  │   ├─ scan.rs        掃描資料夾 → 自動建立 work/season/episode
│  │   ├─ anchors.rs     留言裡的 @時間 解析
│  │   ├─ provider/      片源介面 + local / youtube / url / plugin / bahamut
│  │   └─ tracker.rs     自動抓新集數（追蹤、偵測、下載）
│  │   ├─ api.rs         不需要視窗的 API method：資料庫、線上片源、AniList（桌面版、區網分享、命令列共用）
│  │   ├─ folders.rs     設定裡的資料夾與全部重新掃描
│  │   ├─ meta.rs        AniList
│  │   ├─ sync.rs        多裝置同步：trigger 記錄變更、匯出、合併
│  │   ├─ read/          Reader：開檔、整理、日中對齊（第 10 節）
│  │   └─ probe.rs       讀 MKV/MP4 的軌道、codec、章節、文字字幕（給瀏覽器播放用）
│  ├─ acgnm-share/     區網分享：HTTP server、配對、Range 串流（與 Tauri 無關）
│  ├─ acgnm-mpv/       mpv process + JSON IPC（Windows named pipe / Unix socket）
│  └─ acgnm-cli/       命令列（CLI.md）：core API 的 JSON 介面，給腳本和 agent
├─ app/
│  ├─ src-tauri/        Tauri 指令層（薄薄一層，把 core 暴露給 UI）
│  └─ ui/               前端：每個功能一個 ES module
│      ├─ modules/player/   播放控制列、快捷鍵、速度/音量、時間戳留言
│      ├─ modules/library/  首頁、作品列表、作品頁、作者頁、tag 管理
│      ├─ modules/reader/   index（外框、設定、面板）、pages（漫畫與插畫）、novel（小說）
│      ├─ modules/shelf.js  漫畫、小說、插畫的資料夾、存連結、插畫牆
│      ├─ modules/tracker/  追蹤與新集數
│      ├─ modules/settings/
│      └─ remote/           平板頁面專用的檔案；其他頁面和桌面版共用
├─ player/              mpv.conf、input.conf（獨立視窗模式用）
├─ plugins/             外部片源 plugin 範例
└─ scripts/             Windows 取得 mpv / yt-dlp、打包
```

**模組原則**：UI 每個 module 只透過 `api.js`（呼叫 Rust command）和 `bus.js`（事件）溝通，不互相 import 內部。新增 Reader module 時只要加一個資料夾並在 `modules/index.js` 註冊路由。Rust 端每個功能一個檔案，Tauri command 只做參數轉換。

## 4. 資料模型（SQLite）

```
works         作品：kind(anime|movie|comic|novel|illustration|game|other)、title、title_native、title_alt、
              year、synopsis、cover、watch_status(plan|watching|completed|on_hold|dropped)、universe_id、
              reader（這部作品的閱讀方式，JSON）
seasons       季／篇章：work_id、number、title、kind(tv|movie|ova|ona|special)
episodes      集：season_id、number(REAL，可 12.5)、title、kind(main|sp|op|ed|pv)、
              watched（沒有片源時手動標記看過；有片源的記在 progress）
media         實際可播放的來源：episode_id(可空)、source(local|youtube|url|plugin:x|bahamut|web)、uri、title、duration、
              format(空=影片|pages|text|image)、lang、align（手動指定的日中對齊，同一卷的每個對照版本各一組）、hidden（移除過，掃描時不再加回）
progress      續播：media_id、position、duration、finished、play_count、updated_at（Reader 存的是頁或段的序號與總數）
bookmarks     書籤：media_id、position、label
universes     世界觀／系列（同世界觀的作品群）
doujin_origins 同人作品 → 原作（可多筆）：origin_work_id、universe_id 或只有 name。見下方
relations     作品間關係：sequel / prequel / side_story / spin_off / adaptation / source(原作) /
              alternative / same_universe / summary / other。只存一個方向，反向自動推導
creators      作者、監督、studio、社團
work_creators 作品-創作者-角色(original|director|studio|music|script|character_design|other)
tags / work_tags   tag 可隨時新增、改名、改色、合併、刪除
ratings       target_type + target_id → score（0.0–10.0，以整數 0–100 儲存，保證一位小數）
comments      target_type + target_id + body，可回覆(parent_id)
comment_anchors   留言中的 @時間段：start_ms / end_ms（例：@12:34、@1:02:03-1:03:10）；unit = ms、page 或 para（@p12、@段120）
subscriptions 追蹤：work/season、provider、url、episode 規則、動作(notify|add|download|open)
feed_items    抓到的新集數：狀態 new / added / downloaded / ignored
settings      key → JSON（各裝置自己的，不同步）
share_devices 配對過的平板（只存 token 的雜湊）
sync_state / sync_log / sync_alias   多裝置同步（第 9 節）
```

會同步的表都有 `uid`（隨機、跨裝置不變）；整數 id 只在這台有效。

**同人作品**：`works.doujin` 是作品的屬性，不是 tag 也不是 `kind`（同人誌仍是 comic、同人動畫仍是 anime）。原作記在 `doujin_origins`，和官方的 `relations`（原作／改編）分開，所以同人不會混進「關聯作品」「同世界觀」。一部同人可以有多個原作，每個原作可以是作品庫裡的作品、整個世界觀，或先只記名稱；同名作品之後加入時會提示一鍵連上。原作頁的「同人作品」由反向查詢得到，不另外存。

**評分與留言的對象（target_type）**：`media`（單支影片）、`episode`、`season`、`work`、`creator`、`universe`、`tag`。介面先開放 episode / season / work / creator；其他都已在資料層支援，之後 UI 直接加。

**續播**：以 `media` 為單位記錄（每支影片各自記），寫入時機：每 5 秒、暫停、切集、關閉。看到 ≥ 92% 或剩不到 90 秒自動標記看完，下次從頭。不在 library 裡的檔案也照記（播放時自動建立 media 紀錄）。

## 5. Player 功能

- 速度 0.1×–4.0×，每 0.1 一格（`Shift+.` / `Shift+,`），`Shift+0` 或 Backspace 回 1.0×，滑桿與常用預設檔位。音高保持（scaletempo2）。
- 音量 0–100%（`volume-max=100`），↑↓ 每格 5%，Ctrl+↑↓ 每格 1%，滾輪 2%。
- 快捷鍵參考 YouTube（見 `docs/SHORTCUTS.md`），全部可在設定改。
- 續播、自動下一集、片頭片尾跳過（依章節名 OP/ED 或手動標記秒數）、A-B 循環、截圖、字幕/音軌切換、外掛字幕、畫面比例、逐格。
- 時間軸上顯示「有留言的時間段」標記，點一下跳過去；按 `N` 在目前時間留言（自動帶入 @時間）。

## 6. 片源 Provider 介面

```rust
trait Provider {
    fn id(&self) -> &str;
    fn can_handle(&self, url: &str) -> bool;
    fn resolve(&self, url: &str) -> Result<Playable>;           // 給 mpv 的 URI、標題、headers
    fn list(&self, url: &str) -> Result<Vec<RemoteItem>>;       // 播放清單 / 系列集數
    fn search(&self, q: &str) -> Result<Vec<RemoteItem>>;       // 選用
    fn download(&self, item: &RemoteItem, dir: &Path) -> Result<PathBuf>; // 選用
}
```

- **local**：本機檔案。
- **youtube**：yt-dlp（`-J --flat-playlist` 讀清單，播放走 mpv 的 ytdl_hook，下載走 yt-dlp，影像和聲音由內附的 ffmpeg 合併；沒有 ffmpeg 時改抓影音合一的格式）。
- **url**：任何 yt-dlp / mpv 支援的網址（直接串流）。
- **plugin**：「任意 online 片源」的接口。`plugins/<id>/plugin.json` 宣告一個可執行檔，App 以 stdin/stdout 一行一個 JSON-RPC 呼叫（`info` / `can_handle` / `resolve` / `list` / `search`）。任何語言都能寫，範例在 `plugins/example-python/`。
- **bahamut（巴哈姆特動畫瘋）**：動畫瘋的影片要看廣告、串流有加密與裝置驗證，用第三方 player 抓流等於繞過它的保護與廣告機制，很可能違反其服務條款，所以**不做抓流**。做法：作品可以掛動畫瘋的網址，點播放就用內建的獨立視窗開官方頁面播放（廣告照看），集數與續播進度、評分、留言照樣在本 app 記錄。

## 7. 自動抓新集數（自動補貨＝自動抓新集數，Karl 已確認）

在作品頁「追蹤」設定一個或多個來源。檢查只在程式開著時進行（`tracker.mode`：`startup` 開啟時一次〔預設〕、`interval` 每 N 分鐘、`manual` 只在使用者按的時候），關閉程式後不會常駐背景。作品庫資料夾掃描會列出每個資料夾，但先把已知的本機 media 讀進記憶體，已認得的檔案只做一次查表、不再解析或查 DB；新檔案以「還不認得」判斷，不依賴資料夾修改時間（Windows/NTFS 與網路磁碟上不可靠）；檔案不見時只把 media 標成 missing，不刪作品與紀錄。每次檢查：

| 來源 | 怎麼偵測 | 有新集數時能做什麼 |
|---|---|---|
| 本機資料夾 | 重新掃描 library 資料夾 | 自動加入對應作品/季，首頁顯示「新」 |
| YouTube 播放清單／頻道 | yt-dlp 讀清單 | 加入 library（串流）或用 yt-dlp 下載 |
| RSS / Atom feed（你自己選的來源） | 讀 feed，依標題規則（關鍵字、regex）比對集數 | 加入 library、下載直連影片、或把連結交給系統預設程式（例如你的下載工具） |
| Plugin | plugin 的 `list` | 同上 |

規則：標題比對 + 從標題解析集數，已看過/已存在的集數不重複處理。第一次**成功**的檢查是 baseline，那時已有的項目只記錄；換了來源網址或標題規則後，下一次檢查重新算 baseline。標題沒有集數的項目各自成一集，不會併在一起。抓到的項目先進「新集數」收件匣，可設定自動處理或手動確認。

## 8. UI ↔ 核心的介面

UI 只有一個入口：`invoke('api', { method, args })`，method 依模組分命名空間（`works.*`、`seasons.*`、`episodes.*`、`tags.*`、`ratings.*`、`comments.*`、`creators.*`、`relations.*`、`player.*`、`online.*`、`tracker.*`、`meta.*`、`settings.*`、`window.*`）。mpv 的狀態變化以事件 `mpv` 推給 UI（時間位置約每秒 8 次，UI 端內插成流暢的進度條），追蹤結果以事件 `tracker` 推送。Reader 的命名空間是 `read.*`、`bookmarks.*`、`links.*`。新模組只要加自己的命名空間與 UI 資料夾。

## 9. 多裝置：同步與區網分享

兩件事分開做，因為需求不同：

- **區網分享**（已可使用）：平板的瀏覽器直接用筆電的作品庫，只有一份資料，沒有衝突問題。見 [`SHARING.md`](SHARING.md)。
- **同步**（核心與測試完成，還沒接到任何畫面）：兩台各有自己的 SQLite，之後的 Android app 離線也能用，連上時合併。

**同步怎麼運作**（`acgnm-core/src/sync.rs`）

- SQLite trigger 記錄每一次變更，所以業務邏輯不用知道同步的存在，新功能也不會忘記記錄。
- 每一列有一個時鐘，建立之後改過的欄位各自再有一個。時鐘是「毫秒時間，但絕不倒退」，同時就比裝置 id，所以每台裝置會得到同一個結果。
- **衝突以欄位為單位**：一台改標題、一台改狀態，兩個都保留；同一欄位都改了，後改的贏。
- **刪除留下 tombstone**，舊裝置不會把刪掉的東西帶回來；刪除之後才做的編輯會讓它回來。使用者連同檔案一起移除的，tombstone 另外帶 `removed` 標記，其他裝置在它底下的檔案也會設成 `hidden`；合併或清除已刪除檔案留下的沒有這個標記，不影響其他裝置還在的檔案。
- 兩台各自建立的同名 tag、創作者、世界觀，以及同一個線上網址會自動合併。作品不自動合併（同名不一定是同一部），用既有的「合併作品」處理。
- **筆電的檔案路徑不會傳出去**。其他裝置看到的是 `source = peer`、`uri = peer:<裝置>/<uid>`，評分和進度照樣掛在上面。
- 不同步：設定、追蹤來源、封面圖檔、配對資料。
- 一份 `library.db` 就是一台裝置。不要把它複製到第二台再互相同步；要搬家就只留一份。

介面是 `Store::sync_export(since)` 和 `Store::sync_apply(batch)`，JSON 格式。HTTP 端點刻意還沒開，等 Android app 有了自己的權限等級再加。

**升級**：開啟舊版作品庫時，先用 `VACUUM INTO` 備份成 `library-backup-v<版本>.db`，再於單一 transaction 內升級；失敗就整個復原。備份裡的作品還在用的封面圖檔不會刪。Migration 只往後加，不改舊的。

## 10. Reader

核心在 `acgnm-core/src/read/`，桌面版和區網分享用同一份（`Shelf`），畫面也是同一份檔案（`app/ui/js/modules/reader/`）。

| 檔案 | 做什麼 |
|---|---|
| `names.rs` | 檔名與資料夾名稱 → 作品、作者、卷、話、語言 |
| `scan.rs` | 掃描資料夾。看檔案內容時不鎖住作品庫，每 32 件存一次，第一次匯入幾千件時程式照常能用 |
| `pages.rs` | 圖片：資料夾、zip／cbz（直接讀），rar／7z／tar（交給系統的 bsdtar 解到 `cache\`） |
| `epub.rs`、`html.rs`、`text.rs` | 小說 → 章節與段落。只留文字、振假名、標題和圖片 |
| `align.rs` | 日中段落對齊 |
| `links.rs` | Pixiv 等官方頁的網址整理 |
| `mod.rs` | `Shelf`：最近開過的幾本留在記憶體、縮圖、`read.*` API |

**圖片的網址**：`thumb/<uid>/<n>`（480 px JPEG，存在 `cache\`）和 `read/<media id>/page/<n>`。桌面版走 `acgnm://`，平板走 HTTP，路徑相同。只用編號，不收檔案路徑。

**對齊**（`align.rs`）：先配章節，再配章節裡的段落。每一對段落依長度比、共同漢字（日文、繁體、簡體先摺成同一個字）、數字、是否對話、句尾標點、標題與圖片評分，動態規劃找總分最好的排法，允許 1:1、1:2、2:1、1:3、3:1、2:2 和單邊缺漏；每列只留最好的一段範圍（beam），所以幾千段也很快。手動指定的一對是固定點，前後各自重排。結果不存檔，只存手動指定的部分。

**不信任檔案內容**：壓縮檔裡的檔名只當標籤用，不會拿來當寫入路徑；解壓縮有單檔、總量、數量和時間上限；epub／html 只轉成文字節點，script、樣式、外部資源和連結都丟掉；圖片回傳時固定 Content-Type。

**平板的權限**：讀（`read.open`、`read.chapter`、`read.search`）和寫（進度、書籤、閱讀方式、對齊）在 `remote.rs` 的白名單；加資料夾、開檔案、清暫存只有桌面版能做。

## 11. 之後的擴充（已在設計裡預留）

- **Android app**：`acgnm-core` 是純 Rust，可以直接用在 Tauri mobile 或以 UniFFI 接 Kotlin。串流用 `acgnm-share` 現有的端點，離線資料用 `sync_*`。播放改用 libmpv 或 ExoPlayer。
- **Reader**：PDF、接翻譯 plugin 產生譯文。
- **Game**：作品頁＋啟動器（記遊玩時數）。
- **Metadata provider**：從 AniList / Bangumi 自動補作品資料、季、關聯、staff（已預留 provider 介面）。

## 12. 效能預算

- 冷啟動到可操作 < 500 ms（WebView2 已常駐於系統）。
- 主程式 < 15 MB（不含 mpv ~30 MB、yt-dlp ~15 MB）。
- library 1 萬集：列表查詢 < 20 ms（索引 + 分頁）。
- 掃描：只看檔名與大小/修改時間，不解碼影片。
