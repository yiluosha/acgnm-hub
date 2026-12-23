# 命令列（acgnm-cli）

給腳本和 AI agent 操作作品庫用的小程式。JSON 進、JSON 出，方法和 app 內部的 API 是同一套。適合大量整理、查詢、匯入；播放、下載、檢查新集數仍由 app 做。

位置：免安裝版和安裝版都在程式資料夾的 `bin\acgnm-cli.exe`，會自動找到同一份作品庫。開發時用 `cargo run -p acgnm-cli -- <參數>`。

## 用法

```powershell
acgnm-cli help                                         # 全部方法和參數
acgnm-cli info                                         # 用的是哪一份作品庫
acgnm-cli works.list '{"filter":{"watchStatus":"inbox"}}'
acgnm-cli sql "SELECT id, title FROM works LIMIT 5"
acgnm-cli --write works.addTag '{"workId":12,"name":"百合"}'
acgnm-cli --write batch ops.jsonl                      # 每行 {"method":"…","args":{…}}
```

- **預設唯讀**。會修改的方法（`help` 裡有 `*`）要加 `--write`。
- **先備份再修改**。備份在資料夾 `cli-backups\`（和 `library.db` 同一層），保留最近 20 份；10 分鐘內的連續修改共用同一份，也就是這一串修改之前的樣子。要還原：關閉 app，照 README「從舊版升級」退回舊版的步驟，把備份換成 `library.db`。
- **app 不用關**。開著的頁面會在幾秒內自動重新整理；正在播放、閱讀、打字或開著對話框時不會打斷你，之後按 `F5` 或換頁就會看到。
- 參數寫 `-` 從 stdin 讀，可以避開 shell 的引號規則。Windows PowerShell 5.1 會吃掉 JSON 的引號，請用 stdin、`batch` 檔案或 PowerShell 7。
- PowerShell 接收輸出時若中文變亂碼，先執行 `[Console]::OutputEncoding = [Text.Encoding]::UTF8`。
- 成功時 exit code 是 0。`batch` 會先檢查每一行的格式和方法，都對才開始；執行中遇到錯誤就停（`--keep-going` 會繼續），前面成功的會保留。
- `--data <資料夾>` 指定別份作品庫。測試時用它，不要動到平常那份；和 `--write` 一起用時，資料夾裡沒有作品庫就會建立新的。
- 第一次加入很大的資料夾請在 app 裡做：掃描時會占住作品庫，app 同時要存的東西可能等太久而失敗。

## 給 agent 的做法

1. 先 `info` 確認是哪一份作品庫，再用 `sql` 或 `works.list` 了解現況。
2. 合併、刪除之前，把清單給使用者確認。
3. 多筆修改寫成一個 `batch` 檔，不要一筆一筆呼叫。後面要用到新作品的 id 時分兩批：先 `works.create`，再用回傳的 id。
4. 做完再查一次，確認結果。

| 想做的事 | 方法 |
|---|---|
| 清「待整理」、補資料 | `works.list` → `meta.search` → `meta.apply`（原文名、年份、封面、tag、關聯）→ `works.update`。`meta.apply` 會改作品類型，套用前先核對標題和年份 |
| 修正歸檔 | 整部併進去 `works.merge`；搬一集 `episodes.update`（`seasonId`）；只搬檔案 `media.attach` |
| 匯入 MAL／AniList 紀錄 | `search` 找已有的，沒有才 `works.create`；再 `ratings.set`、`works.update`（`watchStatus`） |
| 設定追蹤 | `tracker.preview` 試規則 → `tracker.save`。第一次檢查時，已有的項目只記錄 |
| 看檔名怎麼解析 | `parse '{"name":"…","dirs":["上層資料夾"]}'` |
| 測試掃描 | `--data <暫存資料夾> --write library.addFolder '{"path":"…"}'` |

## 查詢範例

評 8 分以上、續作還沒看完的（`ratings.score` 是 0–100；`relations` 只存一個方向，所以兩邊都要查）：

```sql
SELECT w.title, r.score / 10.0 AS score, n.id AS sequelId, n.title AS sequel, n.watch_status
FROM (SELECT from_work AS a, to_work AS b FROM relations WHERE kind = 'sequel'
      UNION SELECT to_work, from_work FROM relations WHERE kind = 'prequel') x
JOIN works w ON w.id = x.a JOIN works n ON n.id = x.b
JOIN ratings r ON r.target_type = 'work' AND r.target_id = w.id
WHERE r.score >= 80 AND n.watch_status NOT IN ('completed', 'dropped')
```

可能重複的作品（同類型，有相同的名稱或別名）：

```sql
SELECT DISTINCT a.id AS id1, a.title AS title1, b.id AS id2, b.title AS title2, a.kind
FROM work_keys x JOIN work_keys y ON y.key = x.key AND y.work_id > x.work_id
JOIN works a ON a.id = x.work_id JOIN works b ON b.id = y.work_id AND b.kind = a.kind
```
