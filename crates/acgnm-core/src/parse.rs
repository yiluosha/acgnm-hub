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
static RE_EP_WORD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:ep?|episode|#)\s?\.?\s?(\d{1,4}(?:\.\d)?)(?:v(\d))?\b").unwrap()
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
    let digit = |c: char| "零一二三四五六七八九".chars().position(|d| d == c).map(|p| p as u32);
    let chars: Vec<char> = s.chars().collect();
    match chars.as_slice() {
        [c] if *c == '十' => Some(10),
        [c] => digit(*c),
        ['十', c] => digit(*c).map(|d| 10 + d),
        [c, '十'] => digit(*c).map(|d| d * 10),
        [a, '十', b] => Some(digit(*a)? * 10 + digit(*b)?),
        _ => None,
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

/// Parse a filename (with or without extension). `hint_dirs` are parent folder names,
/// nearest first, used for season/title hints.
pub fn parse_filename(name: &str, hint_dirs: &[&str]) -> ParsedName {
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
            if let Some(c) = RE_SPECIAL.captures(t) {
                if c.get(0).unwrap().as_str().len() == t.len() {
                    out.episode_kind = special_kind(&c[1]);
                    out.episode = c.get(2).and_then(|v| v.as_str().parse().ok());
                    continue;
                }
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
    if let Some(c) = RE_SXXEYY.captures(&s) {
        out.season = c[1].parse().ok();
        if out.episode.is_none() {
            out.episode = c[2].parse().ok();
        }
        out.version = out.version.or(c.get(3).and_then(|v| v.as_str().parse().ok()));
        let start = c.get(0).unwrap().start();
        s.truncate(start);
    }
    if let Some(c) = RE_CJK_EP.captures(&s) {
        if out.episode.is_none() {
            out.episode = c[1].parse().ok();
        }
        let r = c.get(0).unwrap().range();
        s.replace_range(r, " ");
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
            let st = c.get(0).unwrap().start();
            s.truncate(st);
        }
    }
    if out.episode_kind == "main" {
        if let Some(c) = RE_SPECIAL.captures(&s) {
            out.episode_kind = special_kind(&c[1]);
            if out.episode.is_none() {
                out.episode = c.get(2).and_then(|v| v.as_str().parse().ok());
            }
            let st = c.get(0).unwrap().start();
            if st > 0 {
                s.truncate(st);
            }
        }
    }
    // Strip trailing tech words left outside brackets (scene names).
    let mut words: Vec<&str> = s.split_whitespace().collect();
    if let Some(cut) = words.iter().position(|w| is_tech(w) && !w.chars().all(|c| c.is_ascii_digit())) {
        if cut > 0 {
            words.truncate(cut);
        }
    }
    s = words.join(" ");
    if out.episode.is_none() {
        if let Some(c) = RE_NUM_ONLY.captures(s.trim()) {
            out.episode = c[1].parse().ok();
            out.version = c.get(2).and_then(|v| v.as_str().parse().ok());
            s.clear();
        }
    }
    if out.episode.is_none() {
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
        if out.title.is_empty() {
            out.title = clean_title(&parse_folder_title(d));
        }
        break;
    }
    if out.episode.is_none() && out.episode_kind == "main" {
        out.episode_kind = "movie".into();
    }
    out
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

fn folder_season(d: &str) -> Option<u32> {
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
    #[test]
    fn keys() {
        assert_eq!(title_key("Sousou no Frieren!"), title_key("sousou  NO frieren"));
        assert_eq!(cn_num("十二"), Some(12));
        assert_eq!(cn_num("二十"), Some(20));
    }
}
