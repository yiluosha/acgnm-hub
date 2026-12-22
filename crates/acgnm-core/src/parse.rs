//! Anime / video filename parser.
//!
//! Handles the common release naming styles:
//!   `[SubsPlease] Sousou no Frieren - 05 (1080p) [ABCD1234].mkv`
//!   `[Nekomoe kissaten][Frieren][05][1080p][CHS].mp4`
//!   `Frieren.S01E05.1080p.WEB.mkv`
//!   `葬送的芙莉蓮 第二季 第05話.mp4`
//!   `[Group] Kimi no Na wa (2016) [BD 1080p].mkv`   (no episode → movie)

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedName {
    pub title: String,
    /// Other titles found in the name (e.g. `中文名 / Romaji`).
    pub alt_titles: Vec<String>,
    pub season: Option<u32>,
    pub episode: Option<f64>,
    /// main | sp | ova | op | ed | pv | movie
    pub episode_kind: String,
    pub version: Option<u32>,
    pub group: Option<String>,
    pub year: Option<u32>,
    pub resolution: Option<String>,
}

static TECH: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?ix)^(
        \d{3,4}p | \d{3,4}x\d{3,4} | 4k | 2160p | uhd | fhd | hd |
        x26[45] | h\.?26[45] | hevc | avc | av1 | vp9 | 10\s?bits? | 8\s?bits? | hi10p? | ma10p |
        aac(\s?\d\.\d)? | flac | opus | ac3 | e-?ac-?3 | dts(-hd)? | truehd | mp3 | ddp?\d?\.?\d? | dual[\s-]?audio |
        web(-?dl|rip)? | bd(rip|mv)? | blu-?ray | dvd(rip)? | tv(rip)? | hdtv | remux | baha | cr | amzn | nf | dsnp | b-global | viutv | abema |
        chs | cht | gb | big5 | jpsc | jptc | sc | tc | eng?(sub)? | multi(-?subs?)? | 简体 | 繁體 | 繁体 | 简繁(内封|外挂)? | 简日 | 繁日 | 内封 | 内嵌 | 外挂 | 字幕 |
        mp4 | mkv | ass | srt | v\d | 修正版? | 合集 | batch | uncensored | 無修 | 无修 |
        [0-9a-f]{8}
    )$").unwrap()
});

static RE_SXXEYY: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\bS(\d{1,2})\s?E(\d{1,4}(?:\.\d)?)(?:v(\d))?\b").unwrap());
static RE_SEASON_WORD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:\b(?:season|s)\s?(\d{1,2})\b|\b(\d{1,2})(?:st|nd|rd|th)\s+season\b|第\s*([0-9一二三四五六七八九十]+)\s*[季期部]|([0-9一二三四五六七八九十]+)\s*期\b)").unwrap()
});
static RE_CJK_EP: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"第\s*(\d{1,4}(?:\.\d)?)\s*[話话集回]").unwrap());
/// The same in Chinese numerals, only as a word of its own: "第一回戦" and "第四集團" are parts of a title.
static RE_CN_EP: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(第\s*([零〇一二三四五六七八九十百千]{1,8})\s*[話话集回])(?:$|[^\p{Alphabetic}\p{N}])").unwrap());
/// "預告", "WEB予告", "次回予告編": the preview of an episode.
static RE_PREVIEW: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^(?:web版?|次回|次集|下回|下集|先行|本編|本篇)?(?:預告|预告|予告)(?:編|篇|片|動画|動畫|影片|映像|pv)?\d{0,2}$").unwrap());
static RE_EP_WORD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:\b(?:ep?|episode)\s?\.?|[#＃])\s?(\d{1,4}(?:\.\d)?)(?:v(\d))?\b").unwrap()
});
static RE_SPECIAL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(NCOP|NCED|OP|ED|PV|CM|SP|OVA|OAD|ONA|OAV|Special|Menu|Preview|Trailer|Teaser)\s?(\d{0,3})\b").unwrap()
});
static RE_DASH_EP: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\s[-–—]\s+(\d{1,4}(?:\.\d)?)(?:v(\d))?(?:\s|$|\(|\[|【)").unwrap()
});
static RE_TRAILING_EP: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\s(\d{1,3}(?:\.\d)?)(?:v(\d))?$").unwrap());
static RE_YEAR: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\(\[]((?:19|20)\d{2})[\)\]]").unwrap());
static RE_RES: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(\d{3,4}p|4k|2160p|\d{3,4}x(\d{3,4}))\b").unwrap());
static RE_BRACKET: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\[([^\]]*)\]|【([^】]*)】|\(([^)]*)\)|（([^）]*)）").unwrap());
static RE_NUM_ONLY: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(\d{1,4}(?:\.\d)?)(?:v(\d))?(?:\s?(?:END|FIN|完))?$").unwrap());
static RE_SPACES: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s{2,}").unwrap());

pub const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "webm", "mov", "wmv", "flv", "ts", "m2ts", "mts", "rmvb", "ogm", "mpg",
    "mpeg", "3gp",
];

pub fn is_video_ext(ext: &str) -> bool {
    VIDEO_EXTS.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

pub fn cn_num(s: &str) -> Option<u32> {
    if let Ok(n) = s.parse::<u32>() {
        return Some(n);
    }
    let (mut total, mut digits, mut last_unit) = (0u32, None::<u32>, u32::MAX);
    for c in s.chars() {
        if let Some(d) = "零一二三四五六七八九".chars().position(|d| d == if c == '〇' { '零' } else { c }) {
            // Digit after digit: "一二三" as 123, "百零五" as 105, but nothing like "百二三".
            if last_unit != u32::MAX && digits.is_some_and(|n| n != 0) {
                return None;
            }
            digits = Some(digits.unwrap_or(0).checked_mul(10)?.checked_add(d as u32)?);
            continue;
        }
        let unit = match c {
            '十' => 10,
            '百' => 100,
            '千' => 1000,
            _ => return None,
        };
        if unit >= last_unit || digits.is_some_and(|n| n > 9) {
            return None;
        }
        total += digits.take().filter(|n| *n > 0).unwrap_or(1) * unit;
        last_unit = unit;
    }
    match digits {
        Some(d) => total.checked_add(d),
        None => (last_unit != u32::MAX).then_some(total),
    }
}

fn strip_ext(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if name.len() - i <= 6 && is_video_ext(&name[i + 1..]) => &name[..i],
        _ => name,
    }
}

fn is_tech(tok: &str) -> bool {
    let t = tok.trim();
    if t.is_empty() {
        return true;
    }
    if TECH.is_match(t) {
        return true;
    }
    // multi-token tech blocks like "1080p AVC AAC" or "WEB-DL 1080p"
    let parts: Vec<&str> = t.split(|c: char| c == ' ' || c == '_' || c == '+' || c == '&' || c == ',').filter(|p| !p.is_empty()).collect();
    parts.len() > 1 && parts.iter().all(|p| TECH.is_match(p))
}

/// Folders that hold all kinds of videos, so their name is no show's: "Anime", "2024年4月新番", "1080p".
pub(crate) fn is_generic_folder(name: &str) -> bool {
    const WORDS: &[&str] = &[
        "anime", "animes", "animation", "動畫", "动画", "動漫", "动漫", "アニメ", "新番", "番組", "番组", "video", "videos", "影片", "视频", "視頻", "影音", "movie", "movies", "film",
        "films", "電影", "电影", "映画", "劇場版", "剧场版", "tv", "tv shows", "tv series", "shows", "series", "media", "torrent", "torrents", "complete", "completed", "temp", "tmp",
        "weekly", "airing", "ongoing", "seasonal", "追番", "music", "音樂", "音乐", "drama", "dramas", "ドラマ", "電視劇", "电视剧", "綜藝", "综艺", "documentary", "紀錄片", "纪录片",
    ];
    // A broadcast season is made of nothing but these, and at least one that says so.
    static AIRED: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:19|20)\d{2}|新番|番[組组劇剧]|\d月|[春夏秋冬]番").unwrap());
    static AIRED_WORDS: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)(?:19|20)\d{2}年?|(?:\d{1,2}|[一二三四五六七八九十]{1,2})月|q[1-4]|新番|番[組组劇剧]|動[畫画漫]|动[画漫]|アニメ|anime|spring|summer|autumn|fall|winter|season|[春夏秋冬季期番]|\b\d{1,2}\b").unwrap()
    });
    let n = name.trim().to_lowercase();
    crate::read::names::is_generic(&n) || WORDS.contains(&n.as_str()) || is_tech(&n) || AIRED.is_match(&n) && !AIRED_WORDS.replace_all(&n, " ").contains(char::is_alphanumeric)
}

/// Folders beside a show's episodes that hold its extras.
pub(crate) fn is_extras_folder(name: &str) -> bool {
    static RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)^(?:sps?|specials?|extras?|bonus|ovas?|oads?|onas?|pvs?|cms?|ncop|nced|nc|ncop\s?[&+]\s?nced|op\s?[&+]\s?ed|menus?|previews?|trailers?|特典(?:映像)?|映像特典|特別篇|特别篇|番外篇?)$").unwrap()
    });
    RE.is_match(name.trim())
}

/// An OP/PV/SP… tag in what is left of a name.
struct Special {
    kind: String,
    number: Option<f64>,
    start: usize,
    /// Nothing but the tag.
    whole: bool,
}

/// The same letters are words of titles too ("Trailer Park Boys", "Special A", "Ed Edd n Eddy").
/// `numbered`: the episode is known already, so a tag counts right before its number ("Show OVA - 02"), and further
/// ahead only if it can't be a word ("Show OVA Darkness - 01"). `sxxeyy`: the name states a regular season and episode.
fn find_special(s: &str, numbered: bool, sxxeyy: bool) -> Option<Special> {
    RE_SPECIAL.captures_iter(s).find_map(|c| {
        let m = c.get(0).unwrap();
        let (tag, digits) = (c[1].to_string(), &c[2]);
        let (before, rest) = (s[..m.start()].trim(), s[m.end()..].trim());
        let last = rest.split_whitespace().all(is_tech);
        let dashed = before.ends_with(['-', '–', '—']);
        let upper = tag.to_uppercase();
        let word = matches!(upper.as_str(), "SPECIAL" | "MENU" | "PREVIEW" | "TRAILER" | "TEASER");
        let clear = matches!(upper.as_str(), "NCOP" | "NCED" | "OVA" | "OAD" | "OAV");
        if !word && !clear {
            // "Ed" and "Op" are names unless something marks them as a tag.
            let mixed = matches!(tag.as_str(), "Ed" | "Op");
            let attached = !digits.is_empty() && !m.as_str().contains(char::is_whitespace);
            if mixed && !dashed && !attached || tag != upper && before.is_empty() && !last && digits.is_empty() {
                return None;
            }
        }
        if word && matches!(before.to_lowercase().as_str(), "the" | "a" | "an") {
            return None; // "The Menu"
        }
        let ok = if numbered {
            // Capitals stand out unless the whole name is in capitals.
            let loud = !word && tag == upper && before.contains(|c: char| c.is_alphabetic() && !c.is_uppercase());
            !before.is_empty() && (clear || last && !(upper == "MENU" && sxxeyy) || loud && !sxxeyy)
        } else if word {
            let next = rest.split_whitespace().next().unwrap_or("");
            let ends = last || is_tech(next) || !next.starts_with(char::is_alphanumeric);
            !digits.is_empty() || ends || !before.is_empty() && (!matches!(upper.as_str(), "SPECIAL" | "MENU") || matches!(next.to_lowercase().as_str(), "ep" | "episode"))
        } else {
            true
        };
        ok.then(|| Special { kind: special_kind(&tag), number: digits.parse().ok(), start: m.start(), whole: before.is_empty() && last })
    })
}

/// The tag when `t` is one and nothing else.
fn only_special(t: &str) -> Option<(String, Option<f64>)> {
    RE_SPECIAL.captures(t).filter(|c| c[0].len() == t.len()).map(|c| (special_kind(&c[1]), c[2].parse().ok()))
}

/// Parse a filename (with or without extension). `hint_dirs` are parent folder names,
/// nearest first, used for season/title hints.
pub fn parse_filename(name: &str, hint_dirs: &[&str]) -> ParsedName {
    read_name(name, hint_dirs).0
}

/// For a name that starts with its number ("第05話 …"): that number, and the text after it as a key. The text is
/// the episode's title or the show's, which only the files beside it can tell.
pub(crate) fn leading_text(name: &str) -> Option<(String, String)> {
    let (p, leading) = read_name(name, &[]);
    let key = title_key(&p.title);
    (leading && p.episode_kind == "main" && !key.is_empty()).then(|| (format!("{:?} {:?}", p.season, p.episode), key))
}

/// Also whether the title is only what stands after the episode's number.
fn read_name(name: &str, hint_dirs: &[&str]) -> (ParsedName, bool) {
    let mut out = ParsedName { episode_kind: "main".into(), ..Default::default() };
    let base = strip_ext(name);

    // Normalise separators: dots/underscores used as spaces in scene names.
    let dotted = !base.contains(' ') && base.matches('.').count() >= 2;
    let mut s: String = if dotted || (!base.contains(' ') && base.contains('_')) {
        base.replace(['.', '_'], " ")
    } else {
        base.to_string()
    };
    if dotted {
        // restore decimal episode numbers such as "12 5"? keep as is (rare).
    }

    if let Some(c) = RE_RES.captures(&s) {
        out.resolution = Some(c[1].to_lowercase());
    }
    if let Some(c) = RE_YEAR.captures(&s) {
        out.year = c[1].parse().ok();
    }

    // Collect bracket groups; first leading bracket is usually the release group.
    let mut brackets: Vec<(usize, usize, String)> = Vec::new();
    for m in RE_BRACKET.captures_iter(&s) {
        let whole = m.get(0).unwrap();
        let inner = (1..=4).find_map(|i| m.get(i)).map(|g| g.as_str().to_string()).unwrap_or_default();
        brackets.push((whole.start(), whole.end(), inner));
    }
    let leading_group = brackets.first().filter(|b| b.0 == 0).map(|b| b.2.clone());

    // Bracket-only style: [Group][Title][05][1080p]
    let outside: String = {
        let mut o = String::new();
        let mut last = 0;
        for (st, en, _) in &brackets {
            o.push_str(&s[last..*st]);
            o.push(' ');
            last = *en;
        }
        o.push_str(&s[last..]);
        o.trim().to_string()
    };

    // "[Group] Show [NCOP][1080p]"
    let mut tag: Option<(String, Option<f64>)> = None;
    if outside.trim().is_empty() || outside.chars().all(|c| !c.is_alphanumeric()) {
        let mut title: Option<String> = None;
        for (i, (_, _, inner)) in brackets.iter().enumerate() {
            let t = inner.trim();
            if i == 0 && brackets.len() > 2 {
                out.group = Some(t.to_string());
                continue;
            }
            if let Some(c) = RE_NUM_ONLY.captures(t) {
                if out.episode.is_none() {
                    out.episode = c[1].parse().ok();
                    out.version = c.get(2).and_then(|v| v.as_str().parse().ok());
                }
                continue;
            }
            if let Some((kind, n)) = only_special(t) {
                out.episode_kind = kind;
                out.episode = out.episode.or(n);
                continue;
            }
            if is_tech(t) || RE_YEAR.is_match(&format!("({t})")) {
                continue;
            }
            if title.is_none() {
                title = Some(t.to_string());
            }
        }
        s = title.unwrap_or_default();
    } else {
        out.group = leading_group.filter(|g| !is_tech(g));
        // Remove brackets that are tech tags / group; keep bracketed numbers as episode candidates.
        let mut rebuilt = String::new();
        let mut last = 0;
        for (i, (st, en, inner)) in brackets.iter().enumerate() {
            rebuilt.push_str(&s[last..*st]);
            let t = inner.trim();
            let is_year = t.len() == 4 && (t.starts_with("19") || t.starts_with("20"));
            if let (Some(c), false) = (RE_NUM_ONLY.captures(t), is_year) {
                if out.episode.is_none() && *st > 0 {
                    out.episode = c[1].parse().ok();
                    out.version = c.get(2).and_then(|v| v.as_str().parse().ok());
                }
            } else if i == 0 && *st == 0 {
                // group, drop
            } else if let Some(t) = only_special(t) {
                tag = tag.or(Some(t));
            } else if !is_tech(t) && RE_YEAR.find(&s[*st..*en]).is_none() && out.episode.is_none() && last <= *st {
                // Bracketed text after the title (e.g. alt title) — keep as alt title.
                if t.chars().any(|c| c.is_alphabetic()) && t.chars().count() > 1 && !RE_SPECIAL.is_match(t) {
                    out.alt_titles.push(t.to_string());
                }
            }
            rebuilt.push(' ');
            last = *en;
        }
        rebuilt.push_str(&s[last..]);
        s = rebuilt;
    }

    // Season + episode.
    let bracket_ep = out.episode.is_some();
    let mut sxxeyy = false;
    // Nothing but the episode stands before the text that is left: it is the episode's own title when a folder
    // names the show, and the show otherwise.
    let mut leading = false;
    if let Some(c) = RE_SXXEYY.captures(&s) {
        out.season = c[1].parse().ok();
        if out.episode.is_none() {
            out.episode = c[2].parse().ok();
        }
        out.version = out.version.or(c.get(3).and_then(|v| v.as_str().parse().ok()));
        sxxeyy = out.season != Some(0);
        let start = c.get(0).unwrap().start();
        s.truncate(start);
    }
    if let Some(c) = RE_CJK_EP.captures(&s).filter(|c| !is_part(&s, c.get(0).unwrap().range())) {
        if out.episode.is_none() {
            out.episode = c[1].parse().ok();
        }
        let r = c.get(0).unwrap().range();
        if s[r.clone()].ends_with('回') && s[r.end..].starts_with(char::is_alphanumeric) {
            s.replace_range(r, " "); // "第72回紅白歌合戦" is the show, not an episode's title
        } else {
            leading = cut_episode(&mut s, r, &mut out.episode_kind);
        }
    } else if let Some((n, r)) = cn_episode(&s).filter(|_| out.episode.is_none()) {
        out.episode = Some(n);
        leading = cut_episode(&mut s, r, &mut out.episode_kind);
    }
    if let Some(c) = RE_SEASON_WORD.captures(&s) {
        let n = (1..=4).find_map(|i| c.get(i)).and_then(|m| cn_num(m.as_str()));
        if out.season.is_none() {
            out.season = n;
        }
        let r = c.get(0).unwrap().range();
        s.replace_range(r, " ");
    }
    if out.episode.is_none() {
        if let Some(c) = RE_DASH_EP.captures(&format!("{s} ")) {
            out.episode = c[1].parse().ok();
            out.version = c.get(2).and_then(|v| v.as_str().parse().ok());
            let st = c.get(0).unwrap().start();
            s.truncate(st.min(s.len()));
        }
    }
    if out.episode.is_none() {
        if let Some(c) = RE_EP_WORD.captures(&s) {
            out.episode = c[1].parse().ok();
            out.version = c.get(2).and_then(|v| v.as_str().parse().ok());
            let r = c.get(0).unwrap().range();
            if s[r.clone()].starts_with(['#', '＃']) {
                leading = cut_episode(&mut s, r, &mut out.episode_kind);
            } else {
                s.truncate(r.start);
            }
        }
    }
    if out.episode_kind == "main" {
        if let Some(t) = find_special(&s, out.episode.is_some(), sxxeyy) {
            out.episode_kind = t.kind;
            out.episode = out.episode.or(t.number);
            leading |= t.whole;
            if t.start > 0 {
                s.truncate(t.start);
            }
        }
    }
    let tag = tag.filter(|_| out.episode_kind == "main" && (bracket_ep || out.episode.is_none()));
    let tagged = tag.is_some();
    if let Some((kind, n)) = tag {
        out.episode_kind = kind;
        out.episode = out.episode.or(n);
    }
    // Strip trailing tech words left outside brackets (scene names).
    let mut words: Vec<&str> = s.split_whitespace().collect();
    if let Some(cut) = words.iter().position(|w| is_tech(w) && !w.chars().all(|c| c.is_ascii_digit())) {
        if cut > 0 {
            words.truncate(cut);
        }
    }
    s = words.join(" ");
    if out.episode.is_none() && !tagged {
        if let Some(c) = RE_NUM_ONLY.captures(s.trim()) {
            out.episode = c[1].parse().ok();
            out.version = c.get(2).and_then(|v| v.as_str().parse().ok());
            s.clear();
        }
    }
    if out.episode.is_none() && !tagged {
        if let Some(c) = RE_TRAILING_EP.captures(&s) {
            let n: f64 = c[1].parse().unwrap_or(0.0);
            // Avoid eating titles like "86" or "Mob Psycho 100" — require more title text before.
            if s.len() > c.get(0).unwrap().as_str().len() + 2 && n < 2000.0 {
                out.episode = Some(n);
                let st = c.get(0).unwrap().start();
                s.truncate(st);
            }
        }
    }
    if let Some(y) = out.year {
        s = s.replace(&format!("({y})"), " ").replace(&format!("[{y}]"), " ");
    }

    // Title: split "中文名 / Romaji" style.
    let cleaned = clean_title(&s);
    let mut parts: Vec<String> = cleaned
        .split(" / ")
        .flat_map(|p| p.split('／'))
        .map(clean_title)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        parts.push(String::new());
    }
    out.title = parts.remove(0);
    for p in parts {
        if !out.alt_titles.contains(&p) {
            out.alt_titles.insert(0, p);
        }
    }
    out.alt_titles.retain(|a| !is_tech(a) && a != &out.title);

    // Folder hints.
    for d in hint_dirs {
        let dp = folder_season(d);
        if out.season.is_none() {
            if let Some(n) = dp {
                out.season = Some(n);
                continue;
            }
        }
        if dp.is_some() {
            continue;
        }
        if leading && !out.title.is_empty() && is_tech(d) {
            continue; // "Show/1080p/第05話 ….mkv"
        }
        if out.title.is_empty() || leading && !is_generic_folder(d) {
            // "Show/SP/01.mkv"
            if is_extras_folder(d) {
                if out.episode_kind == "main" {
                    out.episode_kind = "sp".into();
                }
                continue;
            }
            let folder = parse_filename(&format!("{d}.mkv"), &[]);
            if out.title.is_empty() || !folder.title.is_empty() {
                out.title = folder.title;
                out.alt_titles.clear();
                out.season = out.season.or(folder.season);
            }
        }
        break;
    }
    if out.episode.is_none() && out.episode_kind == "main" {
        out.episode_kind = "movie".into();
    }
    (out, leading)
}

/// "進撃 第2集 - 05", "第4集團 - 05": not the episode, which comes after it.
fn is_part(s: &str, number: std::ops::Range<usize>) -> bool {
    let after = &s[number.end..];
    let rest = after.split_whitespace().filter(|w| !is_tech(w)).collect::<Vec<_>>().join(" ");
    s[number].ends_with(['集', '回'])
        && RE_DASH_EP.is_match(&format!("{after} "))
        && (after.starts_with(char::is_alphanumeric) || RE_NUM_ONLY.is_match(rest.trim_start_matches(['-', '–', '—', ' '])))
}

/// An episode in Chinese numerals, unless another number says it: "進撃 第二集 - 05" is episode 5 of part two.
fn cn_episode(s: &str) -> Option<(f64, std::ops::Range<usize>)> {
    let c = RE_CN_EP.captures(s)?;
    let r = c.get(1)?.range();
    let after = s[r.end..].split_whitespace().filter(|w| !is_tech(w)).collect::<Vec<_>>().join(" ");
    let other = RE_DASH_EP.is_match(&format!("{s} ")) || RE_EP_WORD.is_match(s) || RE_NUM_ONLY.is_match(&after);
    Some((cn_num(&c[2]).filter(|_| !other)?.into(), r))
}

/// Cut the episode number and the episode's title after it, which may also say that this is its PV or preview.
/// When nothing before the number names a show, the text after it may, so it is kept (returns true).
fn cut_episode(s: &mut String, number: std::ops::Range<usize>, kind: &mut String) -> bool {
    let mut after: Vec<&str> = s[number.end..].split_whitespace().collect();
    while after.last().is_some_and(|w| is_tech(w)) {
        after.pop();
    }
    if let Some((k, _)) = after.first().and_then(|w| only_special(w)).filter(|_| after.len() == 1) {
        *kind = k;
        after.clear();
    } else if let Some(i) = [0, after.len().saturating_sub(1)].into_iter().find(|i| after.get(*i).is_some_and(|w| RE_PREVIEW.is_match(w))) {
        *kind = "pv".into();
        after.remove(i);
    }
    let after = after.join(" ");
    s.truncate(number.start);
    if RE_SEASON_WORD.find(&after).is_some_and(|m| m.len() == after.len()) {
        *s = format!("{s} {after}"); // "作品 第05話 第二季"
        return false;
    }
    let before = clean_title(&RE_SEASON_WORD.replace_all(s, " "));
    let special = only_special(&before);
    let leading = before.is_empty() || special.is_some() || is_generic_folder(&before);
    if leading {
        if let Some((k, _)) = special.filter(|_| kind == "main") {
            *kind = k; // "SP 第01話 …"
        }
        *s = format!("{s} {after}");
    }
    leading
}

fn special_kind(tag: &str) -> String {
    match tag.to_ascii_uppercase().as_str() {
        "NCOP" | "OP" => "op",
        "NCED" | "ED" => "ed",
        "PV" | "CM" | "PREVIEW" | "TRAILER" | "TEASER" | "MENU" => "pv",
        "OVA" | "OAD" | "ONA" | "OAV" => "ova",
        _ => "sp",
    }
    .into()
}

pub(crate) fn folder_season(d: &str) -> Option<u32> {
    let t = d.trim();
    static RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)^(?:season\s?(\d{1,2})|s(\d{1,2})|第\s*([0-9一二三四五六七八九十]+)\s*[季期部]|(\d{1,2})(?:st|nd|rd|th) season)$").unwrap()
    });
    RE.captures(t).and_then(|c| (1..=4).find_map(|i| c.get(i)).and_then(|m| cn_num(m.as_str())))
}

/// Title from a folder name such as `[Group] Frieren [BDRip 1080p]` or `Frieren (2023)`.
pub fn parse_folder_title(d: &str) -> String {
    let p = parse_filename(&format!("{d}.mkv"), &[]);
    p.title
}

pub fn clean_title(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if matches!(c, '[' | ']' | '【' | '】' | '_' ) { ' ' } else { c })
        .collect();
    let t = RE_SPACES.replace_all(t.trim(), " ");
    t.trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—' | '·' | ':' | '|' | '~' | ',' | '.' | '(' | ')'))
        .trim()
        .to_string()
}

/// Key used to match titles across files and works (case/width/punctuation-insensitive).
pub fn title_key(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfkc()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: &str) -> ParsedName {
        parse_filename(n, &[])
    }

    #[test]
    fn subsplease() {
        let r = p("[SubsPlease] Sousou no Frieren - 05 (1080p) [ABCD1234].mkv");
        assert_eq!(r.title, "Sousou no Frieren");
        assert_eq!(r.episode, Some(5.0));
        assert_eq!(r.group.as_deref(), Some("SubsPlease"));
        assert_eq!(r.resolution.as_deref(), Some("1080p"));
    }
    #[test]
    fn bracket_only() {
        let r = p("[Nekomoe kissaten][Sousou no Frieren][05][1080p][CHS].mp4");
        assert_eq!(r.title, "Sousou no Frieren");
        assert_eq!(r.episode, Some(5.0));
    }
    #[test]
    fn bilingual() {
        let r = p("[Lilith-Raws] 葬送的芙莉蓮 / Sousou no Frieren - 05 [Baha][WEB-DL][1080p][AVC AAC][CHT][MP4].mp4");
        assert_eq!(r.title, "葬送的芙莉蓮");
        assert_eq!(r.alt_titles, vec!["Sousou no Frieren"]);
        assert_eq!(r.episode, Some(5.0));
    }
    #[test]
    fn scene() {
        let r = p("Frieren.Beyond.Journeys.End.S01E05.1080p.WEB.H264.mkv");
        assert_eq!(r.title, "Frieren Beyond Journeys End");
        assert_eq!(r.season, Some(1));
        assert_eq!(r.episode, Some(5.0));
    }
    #[test]
    fn season_words() {
        let r = p("[Group] Kaguya-sama wa Kokurasetai 2nd Season - 03 [720p].mkv");
        assert_eq!(r.title, "Kaguya-sama wa Kokurasetai");
        assert_eq!(r.season, Some(2));
        assert_eq!(r.episode, Some(3.0));
        let r = p("[Group] Oshi no Ko S2 - 11v2 [1080p].mkv");
        assert_eq!(r.title, "Oshi no Ko");
        assert_eq!(r.season, Some(2));
        assert_eq!(r.episode, Some(11.0));
        assert_eq!(r.version, Some(2));
    }
    #[test]
    fn cjk() {
        let r = p("葬送的芙莉蓮 第二季 第05話.mp4");
        assert_eq!(r.title, "葬送的芙莉蓮");
        assert_eq!(r.season, Some(2));
        assert_eq!(r.episode, Some(5.0));
    }
    #[test]
    fn half_and_special() {
        let r = p("[Group] Show Name - 12.5 [1080p].mkv");
        assert_eq!(r.episode, Some(12.5));
        let r = p("[Group] Show Name - NCOP1 [1080p].mkv");
        assert_eq!(r.episode_kind, "op");
        assert_eq!(r.title, "Show Name");
    }
    #[test]
    fn movie() {
        let r = p("[Group] Kimi no Na wa (2016) [BD 1080p].mkv");
        assert_eq!(r.title, "Kimi no Na wa");
        assert_eq!(r.year, Some(2016));
        assert_eq!(r.episode, None);
        assert_eq!(r.episode_kind, "movie");
    }
    #[test]
    fn number_titles_kept() {
        let r = p("86 - 03.mkv");
        assert_eq!(r.title, "86");
        assert_eq!(r.episode, Some(3.0));
        let r = p("Mob Psycho 100 - 03.mkv");
        assert_eq!(r.title, "Mob Psycho 100");
    }
    #[test]
    fn folder_hints() {
        let r = parse_filename("05.mkv", &["Season 2", "Frieren"]);
        assert_eq!(r.title, "Frieren");
        assert_eq!(r.season, Some(2));
        assert_eq!(r.episode, Some(5.0));
        let r = parse_filename("EP05.mkv", &["[VCB-Studio] Frieren [Ma10p_1080p]"]);
        assert_eq!(r.title, "Frieren");
        assert_eq!(r.episode, Some(5.0));
    }
    /// (name, title, season, episode, kind)
    #[test]
    fn real_world_names() {
        #[rustfmt::skip]
        let table: &[(&str, &str, Option<u32>, Option<f64>, &str)] = &[
            ("[SubsPlease] Sousou no Frieren - 05 (1080p) [ABCD1234].mkv", "Sousou no Frieren", None, Some(5.0), "main"),
            ("[Nekomoe kissaten][Frieren][05][1080p][CHS].mp4", "Frieren", None, Some(5.0), "main"),
            ("[Nekomoe kissaten][Sousou no Frieren][05v2][1080p][CHS].mp4", "Sousou no Frieren", None, Some(5.0), "main"),
            ("[Lilith-Raws] 葬送的芙莉蓮 / Sousou no Frieren - 05 [Baha][WEB-DL][1080p][AVC AAC][CHT][MP4].mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("Frieren.S01E05.1080p.WEB.mkv", "Frieren", Some(1), Some(5.0), "main"),
            ("Frieren.Beyond.Journeys.End.S01E05.The.Hero.1080p.WEB.H264.mkv", "Frieren Beyond Journeys End", Some(1), Some(5.0), "main"),
            ("Frieren S01E05v2 [1080p].mkv", "Frieren", Some(1), Some(5.0), "main"),
            ("Frieren S00E01.mkv", "Frieren", Some(0), Some(1.0), "main"),
            ("葬送的芙莉蓮 第05話 旅立ち.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("葬送的芙莉蓮 第05話.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("葬送的芙莉蓮 第二季 第05話 旅立ち [1080p].mp4", "葬送的芙莉蓮", Some(2), Some(5.0), "main"),
            ("葬送的芙莉蓮 - 第05話「旅立ち」.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("葬送的芙莉蓮第05集.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("葬送的芙莉蓮 第五話 旅立ち.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("海賊王 第一百話.mp4", "海賊王", None, Some(100.0), "main"),
            ("海賊王 第1100集 1080p.mp4", "海賊王", None, Some(1100.0), "main"),
            ("第05話 葬送的芙莉蓮.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("第05話.mp4", "", None, Some(5.0), "main"),
            ("葬送的芙莉蓮 第05話 PV.mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("葬送的芙莉蓮 第05話 PV 1080p.mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("Show 第05話v2.mp4", "Show", None, Some(5.0), "main"),
            ("Show SP 第01話 開始.mp4", "Show", None, Some(1.0), "sp"),
            ("Yuru Camp #01.mkv", "Yuru Camp", None, Some(1.0), "main"),
            ("Yuru Camp #01 ふじさん.mkv", "Yuru Camp", None, Some(1.0), "main"),
            ("Yuru Camp#02.mkv", "Yuru Camp", None, Some(2.0), "main"),
            ("[Group] Yuru Camp #03 [1080p].mkv", "Yuru Camp", None, Some(3.0), "main"),
            ("Yuru Camp #04v2.mkv", "Yuru Camp", None, Some(4.0), "main"),
            ("Yuru Camp ＃05.mkv", "Yuru Camp", None, Some(5.0), "main"),
            ("#06.mkv", "", None, Some(6.0), "main"),
            ("#07 ふじさん.mkv", "ふじさん", None, Some(7.0), "main"),
            ("Trailer Park Boys S01E01.mkv", "Trailer Park Boys", Some(1), Some(1.0), "main"),
            ("Trailer Park Boys S02E01.mkv", "Trailer Park Boys", Some(2), Some(1.0), "main"),
            ("Trailer.Park.Boys.S01E01.1080p.mkv", "Trailer Park Boys", Some(1), Some(1.0), "main"),
            ("Trailer Park Boys 05.mkv", "Trailer Park Boys", None, Some(5.0), "main"),
            ("Special A - 05.mkv", "Special A", None, Some(5.0), "main"),
            ("[Group][Special A][05][1080p].mkv", "Special A", None, Some(5.0), "main"),
            ("Special A 05.mkv", "Special A", None, Some(5.0), "main"),
            ("[HorribleSubs] Special 7 - 03 [1080p].mkv", "Special 7", None, Some(3.0), "main"),
            ("Ed Edd n Eddy S01E02.mkv", "Ed Edd n Eddy", Some(1), Some(2.0), "main"),
            ("Ed Edd n Eddy - 02.mkv", "Ed Edd n Eddy", None, Some(2.0), "main"),
            ("Mister Ed S01E01.mkv", "Mister Ed", Some(1), Some(1.0), "main"),
            ("Mister Ed 05.mkv", "Mister Ed", None, Some(5.0), "main"),
            ("Ed Wood (1994).mkv", "Ed Wood", None, None, "movie"),
            ("Op Center S01E02.mkv", "Op Center", Some(1), Some(2.0), "main"),
            ("The Menu (2022).mkv", "The Menu", None, None, "movie"),
            ("Special A.mkv", "Special A", None, None, "movie"),
            ("The Special One.mkv", "The Special One", None, None, "movie"),
            ("Ghost in the Shell Special Edition.mkv", "Ghost in the Shell Special Edition", None, None, "movie"),
            ("Trailer Park Boys The Movie.mkv", "Trailer Park Boys The Movie", None, None, "movie"),
            ("Frieren Trailer.mkv", "Frieren", None, None, "pv"),
            ("Frieren - Trailer 2.mkv", "Frieren", None, Some(2.0), "pv"),
            ("Frieren Trailer 1080p.mkv", "Frieren", None, None, "pv"),
            ("Frieren Special 1.mkv", "Frieren", None, Some(1.0), "sp"),
            ("Frieren Special.mkv", "Frieren", None, None, "sp"),
            ("Frieren Special - 02.mkv", "Frieren", None, Some(2.0), "sp"),
            ("Frieren Special Episode.mkv", "Frieren", None, None, "sp"),
            ("[Group] Show Name - NCOP1 [1080p].mkv", "Show Name", None, Some(1.0), "op"),
            ("[Group] Show Name - NCED [1080p].mkv", "Show Name", None, None, "ed"),
            ("[Group] Show Name - OP1 [1080p].mkv", "Show Name", None, Some(1.0), "op"),
            ("[Group] Show Name - ED [1080p].mkv", "Show Name", None, None, "ed"),
            ("[Group] Show Name ED2 [1080p].mkv", "Show Name", None, Some(2.0), "ed"),
            ("[Group] Show Name - PV [1080p].mkv", "Show Name", None, None, "pv"),
            ("[Group] Show Name PV2 [1080p].mkv", "Show Name", None, Some(2.0), "pv"),
            ("[Group] Show Name - SP [1080p].mkv", "Show Name", None, None, "sp"),
            ("[Group] Show Name - SP2 [1080p].mkv", "Show Name", None, Some(2.0), "sp"),
            ("[Group] Show Name SP 03 [1080p].mkv", "Show Name", None, Some(3.0), "sp"),
            ("[Group] Show Name - OVA [1080p].mkv", "Show Name", None, None, "ova"),
            ("[Group] Show Name OVA - 02 [1080p].mkv", "Show Name", None, Some(2.0), "ova"),
            ("[Group] Show Name OVA2 [1080p].mkv", "Show Name", None, Some(2.0), "ova"),
            ("[Group] Show Name - Ed 1 [1080p].mkv", "Show Name", None, Some(1.0), "ed"),
            ("[Group] Show Name OAD [01][1080p].mkv", "Show Name", None, Some(1.0), "ova"),
            ("[Group][Show Name][SP][1080p].mkv", "Show Name", None, None, "sp"),
            ("[Group][Show Name][OVA1][1080p].mkv", "Show Name", None, Some(1.0), "ova"),
            ("[Group][Show Name][01][SP][1080p].mkv", "Show Name", None, Some(1.0), "sp"),
            ("[VCB-Studio] Frieren [NCOP][Ma10p_1080p][x265_flac].mkv", "Frieren", None, None, "op"),
            ("[VCB-Studio] Frieren [NCED2][Ma10p_1080p][x265_flac].mkv", "Frieren", None, Some(2.0), "ed"),
            ("[VCB-Studio] Frieren [PV01][Ma10p_1080p][x265_flac].mkv", "Frieren", None, Some(1.0), "pv"),
            ("[VCB-Studio] Frieren [Menu01][Ma10p_1080p][x265_flac].mkv", "Frieren", None, Some(1.0), "pv"),
            ("[VCB-Studio] Frieren [05][Ma10p_1080p][x265_flac].mkv", "Frieren", None, Some(5.0), "main"),
            ("Show.OVA.S01E02.mkv", "Show", Some(1), Some(2.0), "ova"),
            ("Show.S01.NCOP1.1080p.mkv", "Show", Some(1), Some(1.0), "op"),
            ("show ova 2.mkv", "show", None, Some(2.0), "ova"),
            ("NCOP1.mkv", "NCOP1", None, Some(1.0), "op"),
            ("NCED.mkv", "NCED", None, None, "ed"),
            ("SP01.mkv", "SP01", None, Some(1.0), "sp"),
            ("OVA.mkv", "OVA", None, None, "ova"),
            ("PV1 Frieren.mkv", "PV1 Frieren", None, Some(1.0), "pv"),
            ("PV 葬送的芙莉蓮.mkv", "PV 葬送的芙莉蓮", None, None, "pv"),
            ("Trailer - Frieren.mkv", "Trailer - Frieren", None, None, "pv"),
            ("01.mkv", "", None, Some(1.0), "main"),
            ("05v2.mkv", "", None, Some(5.0), "main"),
            ("12.5.mkv", "", None, Some(12.5), "main"),
            ("EP05.mkv", "", None, Some(5.0), "main"),
            ("E05.mkv", "", None, Some(5.0), "main"),
            ("S01E05.mkv", "", Some(1), Some(5.0), "main"),
            ("Frieren EP05.mkv", "Frieren", None, Some(5.0), "main"),
            ("Frieren Episode 5.mkv", "Frieren", None, Some(5.0), "main"),
            ("Frieren 05.mkv", "Frieren", None, Some(5.0), "main"),
            ("Frieren_-_05_[1080p].mkv", "Frieren", None, Some(5.0), "main"),
            ("[Group] Show Name - 12.5 [1080p].mkv", "Show Name", None, Some(12.5), "main"),
            ("[Group] Kaguya-sama wa Kokurasetai 2nd Season - 03 [720p].mkv", "Kaguya-sama wa Kokurasetai", Some(2), Some(3.0), "main"),
            ("[Group] Oshi no Ko S2 - 11v2 [1080p].mkv", "Oshi no Ko", Some(2), Some(11.0), "main"),
            ("[Group] Oshi no Ko Season 2 - 11 [1080p].mkv", "Oshi no Ko", Some(2), Some(11.0), "main"),
            ("[Group] Kimi no Na wa (2016) [BD 1080p].mkv", "Kimi no Na wa", None, None, "movie"),
            ("[Group] Blade Runner 2049 (2017) [1080p].mkv", "Blade Runner 2049", None, None, "movie"),
            ("Blade.Runner.2049.2017.1080p.BluRay.mkv", "Blade Runner 2049 2017", None, None, "movie"),
            ("2001 A Space Odyssey (1968).mkv", "2001 A Space Odyssey", None, None, "movie"),
            ("86 - 03.mkv", "86", None, Some(3.0), "main"),
            ("86.mkv", "", None, Some(86.0), "main"),
            ("[Group] 86 - Eighty Six - 03 [1080p].mkv", "86 - Eighty Six", None, Some(3.0), "main"),
            ("Mob Psycho 100 - 03.mkv", "Mob Psycho 100", None, Some(3.0), "main"),
            ("Mob Psycho 100 III - 03.mkv", "Mob Psycho 100 III", None, Some(3.0), "main"),
            ("Mob Psycho 100 S02E03.mkv", "Mob Psycho 100", Some(2), Some(3.0), "main"),
            ("One Piece - 1100 [1080p].mkv", "One Piece", None, Some(1100.0), "main"),
            ("Steins;Gate 0 - 05.mkv", "Steins;Gate 0", None, Some(5.0), "main"),
            ("Evangelion 3.0+1.0 (2021) [1080p].mkv", "Evangelion 3.0+1.0", None, None, "movie"),
            ("Kimetsu no Yaiba - Mugen Ressha-hen (2020).mkv", "Kimetsu no Yaiba - Mugen Ressha-hen", None, None, "movie"),
            ("JOJO的奇妙冒險 第五部 第05話 標題.mkv", "JOJO的奇妙冒險", Some(5), Some(5.0), "main"),
            ("一期一會 第03話 二期.mkv", "一期一會", Some(2), Some(3.0), "main"),
            ("Opus.COLORs - 03.mkv", "Opus.COLORs", None, Some(3.0), "main"),
            ("Edens Zero - 05.mkv", "Edens Zero", None, Some(5.0), "main"),
            ("Spy x Family - 05.mkv", "Spy x Family", None, Some(5.0), "main"),
            ("Pop Team Epic S2 - 05.mkv", "Pop Team Epic", Some(2), Some(5.0), "main"),
            ("[G] Show - 05 [SP].mkv", "Show", None, Some(5.0), "main"),
            ("[G] Show SP - 05 [1080p].mkv", "Show", None, Some(5.0), "sp"),
            ("Show CM Collection 01.mkv", "Show", None, None, "pv"),
            ("Preview of Love S01E03.mkv", "Preview of Love", Some(1), Some(3.0), "main"),
            ("Teaser Girl 03.mkv", "Teaser Girl", None, Some(3.0), "main"),
            // A tag with words before the number.
            ("To Love-Ru OVA Darkness - 01.mkv", "To Love-Ru", None, Some(1.0), "ova"),
            ("To Love-Ru OVA Darkness S01E01.mkv", "To Love-Ru", Some(1), Some(1.0), "ova"),
            ("Show Ova Darkness - 01.mkv", "Show", None, Some(1.0), "ova"),
            ("Show OVA II - 01.mkv", "Show", None, Some(1.0), "ova"),
            ("Show OVA Vol 1 - 01.mkv", "Show", None, Some(1.0), "ova"),
            ("Show OVA2 The Return - 02.mkv", "Show", None, Some(2.0), "ova"),
            ("[G] Show NCOP Ver 2 - 01.mkv", "Show", None, Some(1.0), "op"),
            ("Show OP Ver 2 - 01.mkv", "Show", None, Some(1.0), "op"),
            ("Show SP Disc - 01.mkv", "Show", None, Some(1.0), "sp"),
            ("[Group] Show CM Collection [01].mkv", "Show", None, Some(1.0), "pv"),
            ("Show Special S01E01.mkv", "Show", Some(1), Some(1.0), "sp"),
            ("Show Sp 01.mkv", "Show", None, Some(1.0), "sp"),
            ("Show Ona 01.mkv", "Show", None, Some(1.0), "ova"),
            ("SWORD ART OP ONLINE - 03.mkv", "SWORD ART OP ONLINE", None, Some(3.0), "main"),
            ("The Special Unit - 05.mkv", "The Special Unit", None, Some(5.0), "main"),
            ("Secret Menu S01E01.mkv", "Secret Menu", Some(1), Some(1.0), "main"),
            ("SP×FAMILY - 01.mkv", "SP×FAMILY", None, Some(1.0), "main"),
            // Nothing that names a show before the number.
            ("第二季 第05話 葬送的芙莉蓮.mp4", "葬送的芙莉蓮", Some(2), Some(5.0), "main"),
            ("第2期 第05話 葬送的芙莉蓮 [1080p].mp4", "葬送的芙莉蓮", Some(2), Some(5.0), "main"),
            ("S2 第05話 葬送的芙莉蓮.mp4", "葬送的芙莉蓮", Some(2), Some(5.0), "main"),
            ("第一季 第一集 西遊記.mp4", "西遊記", Some(1), Some(1.0), "main"),
            ("動畫 第05話 葬送的芙莉蓮.mp4", "動畫 葬送的芙莉蓮", None, Some(5.0), "main"),
            ("SP 第01話 葬送的芙莉蓮.mp4", "SP 葬送的芙莉蓮", None, Some(1.0), "sp"),
            ("第05話 1080p.mp4", "", None, Some(5.0), "main"),
            ("Show 第05話 第二季.mp4", "Show", Some(2), Some(5.0), "main"),
            // Chinese numerals, and parts that aren't the episode.
            ("進撃の巨人 第二集 - 05.mkv", "進撃の巨人 第二集", None, Some(5.0), "main"),
            ("進撃 第二集 05 [1080p].mkv", "進撃 第二集", None, Some(5.0), "main"),
            ("[G] 進撃 第二集 [05][1080p].mkv", "進撃 第二集", None, Some(5.0), "main"),
            ("進撃 第二集 EP05.mkv", "進撃 第二集", None, Some(5.0), "main"),
            ("進撃 第二集 S01E05.mkv", "進撃 第二集", Some(1), Some(5.0), "main"),
            ("進撃 第二集 第05話 標題.mkv", "進撃 第二集", None, Some(5.0), "main"),
            ("進撃 第2集 - 05 [1080p].mkv", "進撃 第2集", None, Some(5.0), "main"),
            ("銀河英雄傳說 第四集團 - 05.mkv", "銀河英雄傳說 第四集團", None, Some(5.0), "main"),
            ("銀河英雄傳說 第4集團 - 05.mkv", "銀河英雄傳說 第4集團", None, Some(5.0), "main"),
            ("天下第一話劇團.mp4", "天下第一話劇團", None, None, "movie"),
            ("はじめの一歩 第一回戦 - 03.mkv", "はじめの一歩 第一回戦", None, Some(3.0), "main"),
            ("NHK 第72回紅白歌合戦.mp4", "NHK 紅白歌合戦", None, Some(72.0), "main"),
            ("西遊記 第1回 標題.mp4", "西遊記", None, Some(1.0), "main"),
            ("西遊記 第一回：標題.mp4", "西遊記", None, Some(1.0), "main"),
            ("葬送的芙莉蓮 第五話「旅立ち」.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("葬送的芙莉蓮 第五話 旅立ち 2.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            // Previews.
            ("葬送的芙莉蓮 第05話 預告.mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("葬送的芙莉蓮 第05話 予告編.mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("葬送的芙莉蓮 第05話 WEB予告 [1080p].mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("葬送的芙莉蓮 第05話 次回予告.mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("葬送的芙莉蓮 第05話 旅立ち 予告.mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("葬送的芙莉蓮 第五話 预告.mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("葬送的芙莉蓮 第05話 予告状.mp4", "葬送的芙莉蓮", None, Some(5.0), "main"),
            ("第05話 葬送的芙莉蓮 預告.mp4", "葬送的芙莉蓮", None, Some(5.0), "pv"),
            ("Yuru Camp #05 予告.mkv", "Yuru Camp", None, Some(5.0), "pv"),
        ];
        for (name, title, season, episode, kind) in table {
            let r = p(name);
            assert_eq!((r.title.as_str(), r.season, r.episode, r.episode_kind.as_str()), (*title, *season, *episode, *kind), "{name}");
        }
    }
    #[test]
    fn folders_name_the_show_or_are_shelves() {
        let own = "葬送的芙莉蓮";
        #[rustfmt::skip]
        let table: &[(&str, &[&str], &str)] = &[
            ("第01話 葬送的芙莉蓮.mp4", &["2024年4月新番"], own),
            ("第01話 葬送的芙莉蓮.mp4", &["四月新番"], own),
            ("第01話 葬送的芙莉蓮.mp4", &["2024年春季新番"], own),
            ("第01話 葬送的芙莉蓮.mp4", &["2024 Spring Anime"], own),
            ("第01話 葬送的芙莉蓮.mp4", &["2024-04"], own),
            ("第01話 葬送的芙莉蓮.mp4", &["Weekly"], own),
            ("第01話 葬送的芙莉蓮.mp4", &["1080p"], own),
            ("第二季 第01話 葬送的芙莉蓮.mp4", &["Anime"], own),
            ("第01話 旅立ち.mp4", &["1080p", "Frieren"], "Frieren"),
            ("第二季 第01話 旅立ち.mp4", &["Frieren"], "Frieren"),
            ("第01話 旅立ち.mp4", &["4月は君の嘘"], "4月は君の嘘"),
            ("第01話 旅立ち.mp4", &["BLEACH 2024"], "BLEACH 2024"),
            ("第01話 旅立ち.mp4", &["2.5次元の誘惑"], "2.5次元の誘惑"),
        ];
        for (name, dirs, title) in table {
            assert_eq!(parse_filename(name, dirs).title, *title, "{name} in {dirs:?}");
        }
    }
    #[test]
    fn keys() {
        assert_eq!(title_key("Sousou no Frieren!"), title_key("sousou  NO frieren"));
        assert_eq!(cn_num("十二"), Some(12));
        assert_eq!(cn_num("二十"), Some(20));
        for (t, n) in [("十", 10), ("九十九", 99), ("一百", 100), ("百", 100), ("一百零五", 105), ("一百二十三", 123), ("一〇五", 105), ("三千二百", 3200), ("零", 0), ("7", 7)] {
            assert_eq!(cn_num(t), Some(n), "{t}");
        }
        for t in ["", "十百", "十十", "一二十", "百合"] {
            assert_eq!(cn_num(t), None, "{t}");
        }
    }
}
