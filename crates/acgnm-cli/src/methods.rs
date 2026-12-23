//! What the command line offers, and how `help` describes it. Most of it is the app's own API
//! (`acgnm_core::api`); a method that isn't listed here can't be called.

pub struct Method {
    pub name: &'static str,
    /// Changes the library: needs `--write`.
    pub writes: bool,
    pub args: &'static str,
    pub about: &'static str,
}

const fn r(name: &'static str, args: &'static str, about: &'static str) -> Method {
    Method { name, writes: false, args, about }
}
const fn w(name: &'static str, args: &'static str, about: &'static str) -> Method {
    Method { name, writes: true, args, about }
}

pub fn find(name: &str) -> Option<&'static Method> {
    METHODS.iter().find(|m| m.name == name)
}

/// `?` = optional.
pub const METHODS: &[Method] = &[
    r("info", "", "作品庫的位置、版本、作品數"),
    r("sql", "q", "唯讀 SQL（只收 SELECT / WITH）；也可以直接寫 sql \"SELECT …\"。表格定義：SELECT sql FROM sqlite_master"),
    r("parse", "name, dirs?: [最近的上層資料夾, …]", "檔名會被解析成什麼（不碰作品庫）"),
    r("settings.get", "", "和作品庫有關的設定"),
    // works
    r("search", "q", "找作品、創作者、tag"),
    r("works.list", "filter?: {kind, notKinds, watchStatus, tagIds, tagMode: all|any, query, minScore, favorite, doujin, creatorId, sort: title|year|score|recent|added|updated, desc, limit, offset}", "列出作品"),
    r("works.get", "id", "一部作品的全部資料：季、集、檔案、tag、關聯、創作者"),
    w("works.create", "title, kind?: anime|movie|comic|novel|illustration|game|other", "新增作品"),
    w("works.update", "id, patch: {kind, title, titleNative, titleAlt: [], year, synopsis, watchStatus: none|inbox|plan|watching|completed|on_hold|dropped, favorite, externalIds}", "改作品資料；沒寫的欄位不變。titleAlt、externalIds 會整個取代"),
    w("works.bulk", "ids: [], addTag?, watchStatus?, creator?, role?", "一次改很多部"),
    w("works.merge", "into, from", "把 from 併進 into"),
    w("works.delete", "id", "從作品庫移除（不刪檔案）"),
    w("works.setUniverse", "id, name", "設定世界觀；name 空白 = 清除"),
    w("works.setCoverUrl", "id, url", "從網址抓封面"),
    w("works.addTag", "workId, name", "加 tag，沒有就新增"),
    w("works.removeTag", "workId, tagId", ""),
    w("works.addCreator", "workId, name, role?: original|director|studio|music|script|character_design|other", ""),
    w("works.removeCreator", "workId, creatorId, role", ""),
    // seasons, episodes, files
    w("seasons.add", "workId, number?, title?, kind?: tv|movie|ova|ona|special", ""),
    w("seasons.update", "id, patch: {number, title, kind, year, sortOrder}", ""),
    w("seasons.delete", "id", "連同裡面的集數從作品庫移除（不刪檔案）"),
    w("episodes.add", "seasonId, number?, title?, kind?: main|sp|op|ed|pv", ""),
    w("episodes.update", "id, number?, title?, kind?, seasonId?", "seasonId 可以是別部作品的季：把一集搬過去"),
    w("episodes.delete", "id", "從作品庫移除（不刪檔案）"),
    w("media.attach", "id, episodeId", "把檔案移到另一集；原本的集或作品空了會一起移除"),
    // tags, people, links between works
    r("tags.list", "", ""),
    w("tags.create", "name, color?, group?", ""),
    w("tags.update", "id, name?, color?, group?", "改成已存在的名字會合併"),
    w("tags.merge", "into, from", ""),
    w("tags.delete", "id", ""),
    r("creators.list", "q?", ""),
    r("creators.get", "id", ""),
    w("creators.update", "id, name?, nameNative?, kind?, note?", ""),
    w("relations.set", "from, to, kind: sequel|prequel|side_story|spin_off|parent|source|adaptation|alternative|same_universe|summary|full_story|other", "to 是 from 的 kind；反向自動推導"),
    w("relations.remove", "a, b", ""),
    r("universes.list", "", ""),
    w("doujin.set", "id, on", "標記為同人作品"),
    w("doujin.add", "workId, 以下擇一：originId | universeId | name", "加同人原作"),
    // what you thought of it
    r("ratings.get", "type: work|season|episode|creator, id", ""),
    w("ratings.set", "type, id, score: 0.0–10.0 或 null", ""),
    w("watched.set", "type: work|season|episode, id, watched", "標記看過 / 沒看過"),
    r("comments.list", "type, id, children?", ""),
    w("comments.add", "type, id, body, parentId?", "內文可用 @12:34、@p12、@段120"),
    // AniList
    r("meta.search", "q, kind?", "搜尋 AniList"),
    w("meta.apply", "workId, anilistId, genres?", "用 AniList 補資料、封面、tag、關聯；回傳還沒在作品庫的關聯作品"),
    w("meta.addRelated", "workId, anilistId, kind?, title, relation", "新增一部關聯作品並連起來"),
    // online sources and tracking
    r("providers.list", "", "可用的片源"),
    r("online.list", "url, provider?", "讀出播放清單的內容"),
    r("online.search", "provider, query", ""),
    w("online.import", "url, title?, kind?", "把播放清單變成一部作品並追蹤"),
    r("tracker.list", "workId?", "追蹤來源"),
    r("tracker.preview", "url, provider?, includePattern?, excludePattern?", "試讀來源（最多 50 項）；matched = 會不會被規則留下"),
    w("tracker.save", "sub: {id?, workId, seasonId, provider: youtube|feed|url|plugin:<id>, url, includePattern, excludePattern, action: notify|add|download|open, targetDir, enabled}", "新增追蹤；有 id 就是修改，沒寫的欄位不變。檢查和下載由 app 做"),
    w("tracker.delete", "id", ""),
    r("tracker.items", "status?, limit?", "找到過的新集數"),
    // folders
    w("library.addFolder", "path", "加入影片資料夾並掃描"),
    w("read.addFolder", "path, kind: comic|novel|illustration, group?: image|folder, sub?: artist|tag（後兩個只用於插畫）", "加入漫畫、小說、插畫資料夾並掃描"),
    w("library.scan", "markNew?", "重新掃描全部資料夾"),
];
