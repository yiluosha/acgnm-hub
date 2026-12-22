//! What a file or folder name says about a comic or novel: title, author, volume, chapter, language.

use crate::parse::cn_num;
use once_cell::sync::Lazy;
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookName {
    /// The work, as far as this name tells: what stands before the number.
    pub title: String,
    /// What stands after it: the title of this volume or chapter.
    pub part: String,
    pub author: Option<String>,
    pub volume: Option<f64>,
    pub chapter: Option<f64>,
    /// The volume is only a number at the end ("作品 03", "03"), which in a volume's folder is a chapter.
    pub bare: bool,
    /// "ja", "zh-Hant", "zh-Hans", "zh", "en".
    pub lang: Option<&'static str>,
}

const NUM: &str = r"(\d{1,4}(?:\.\d{1,2})?|[零〇一二三四五六七八九十百千]{1,8})";

static VOL: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        format!(r"第\s*{NUM}\s*(?:巻|卷|冊|册|集|部)"),
        r"(?i)(?:^|[\s_\-\[(])vol(?:ume)?s?[\s._\-]*(\d{1,4}(?:\.\d{1,2})?)".into(),
        r"(?i)(?:^|[\s_\-\[(])v(\d{1,3}(?:\.\d{1,2})?)(?:$|[\s_\-\])])".into(),
        r"(\d{1,3})\s*(?:巻|卷|冊|册)".into(),
        r"(?:巻|卷)[\s_]*(\d{1,3})".into(),
    ]
    .iter()
    .map(|r| Regex::new(r).unwrap())
    .collect()
});
static CH: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        format!(r"第\s*{NUM}\s*(?:話|话|回|章|幕|篇)"),
        r"(?i)(?:^|[\s_\-\[(])(?:ch(?:apter|ap)?|ep(?:isode)?)[\s._\-]*(\d{1,4}(?:\.\d{1,2})?)".into(),
        r"(?i)(?:^|[\s_\-\[(])c(\d{2,4}(?:\.\d{1,2})?)(?:$|[\s_\-\])])".into(),
        r"(\d{1,4}(?:\.\d)?)\s*(?:話|话|回)".into(),
        r"[#＃](\d{1,4}(?:\.\d)?)".into(),
    ]
    .iter()
    .map(|r| Regex::new(r).unwrap())
    .collect()
});
/// "03 The beginning", "03 - …"
static LEAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\d{1,4}(?:\.\d{1,2})?)(?:\s*[-_.、]\s*|\s+)(\S.*)$").unwrap());
/// "Title 03", "Title - 03", or nothing but a number.
static TAIL: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:^|[\s_\-~]+)(\d{1,3}(?:\.\d{1,2})?)$").unwrap());
static PART: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\s_\-(（\[【]*([上中下])\s*(?:巻|卷|冊|册)?[)）\]】]*$").unwrap());
static BRACKET: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\[【]([^\]】]*)[\]】]").unwrap());
static PAREN: Lazy<Regex> = Lazy::new(|| Regex::new(r"[(（]([^)）]*)[)）]").unwrap());
/// "(C102) [社團 (作者)] …": the event in front of the circle.
static EVENT: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*\([^)]{1,24}\)\s*\[").unwrap());
static LANG_WORD: Lazy<Vec<(Regex, &'static str)>> = Lazy::new(|| {
    [
        (r"(?i)(^|[^a-z])(zh[-_]?hant|zh[-_]?tw|cht|tc|big5)($|[^a-z])|繁體|繁体|繁中|正體|台版|臺版|港版", "zh-Hant"),
        (r"(?i)(^|[^a-z])(zh[-_]?hans|zh[-_]?cn|chs|sc|gbk?)($|[^a-z])|簡體|简体|簡中|简中", "zh-Hans"),
        (r"(?i)(^|[^a-z])(zh|chi|chinese)($|[^a-z])|中文|中譯|中译|漢化|汉化|翻譯|翻译|譯文|译文", "zh"),
        (r"(?i)(^|[^a-z])(ja|jp|jpn|japanese|raw)($|[^a-z])|日文|日語|日语|日本語|原文|原版|生肉", "ja"),
        (r"(?i)(^|[^a-z])(en|eng|english)($|[^a-z])|英文|英語|英语", "en"),
    ]
    .iter()
    .map(|(r, l)| (Regex::new(r).unwrap(), *l))
    .collect()
});
static NOISE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(?:dl版?|digital|raw|webp?|jpg|png|epub|txt|完|完結|全|全巻|全卷|單行本|单行本|連載|连载|漫畫|漫画|小說|小说|コミック|ライトノベル|一般コミック|\d{3,4}p|\d{4}|c\d{2,3}|[\d.\-~\s]+)$").unwrap()
});

pub fn lang_of(s: &str) -> Option<&'static str> {
    LANG_WORD.iter().find(|(r, _)| r.is_match(s)).map(|(_, l)| *l)
}

fn number(s: &str) -> Option<f64> {
    s.parse().ok().or_else(|| cn_num(s).map(f64::from))
}

/// Stands where a number was cut out.
const CUT: char = '\u{1}';

/// Cut the first match out of `s` and return its number.
fn take(s: &mut String, res: &[Regex]) -> Option<f64> {
    for r in res {
        let Some(c) = r.captures(s) else { continue };
        let Some(n) = number(&c[1]) else { continue };
        let m = c.get(0).unwrap().range();
        s.replace_range(m, &format!(" {CUT} "));
        return Some(n);
    }
    None
}

/// `name` without extension. `numbered` = a bare number at the end is a volume or chapter; for a work's own
/// folder it is part of the title ("Eighty Six", "20世紀少年" are kept either way).
pub fn parse(name: &str, numbered: bool) -> BookName {
    let mut out = BookName::default();
    // Full-width digits, brackets and spaces come out as ordinary ones.
    let mut s: String = name.nfkc().collect::<String>().replace('_', " ");

    if let Some(m) = EVENT.find(&s) {
        s = s[m.end() - 1..].to_string();
    }

    // Brackets: a language, noise like [DL版], or the author when it is the first thing in the name.
    let first = BRACKET.captures(s.trim_start()).filter(|c| c.get(0).unwrap().start() == 0).map(|c| c[1].trim().to_string());
    let mut kept_brackets = vec![];
    for c in BRACKET.captures_iter(&s.clone()) {
        let inner = c[1].trim().to_string();
        let has_number = VOL.iter().chain(CH.iter()).any(|r| r.is_match(&inner)) || inner.parse::<f64>().is_ok_and(|n| n < 1000.0);
        if let Some(l) = lang_of(&inner) {
            out.lang = out.lang.or(Some(l));
        } else if has_number {
            s = s.replacen(&c[0], &format!(" {inner} "), 1);
            continue;
        } else if !inner.is_empty() && !NOISE.is_match(&inner) {
            kept_brackets.push(inner);
        }
        s = s.replacen(&c[0], " ", 1);
    }
    for c in PAREN.captures_iter(&s.clone()) {
        let inner = c[1].trim();
        if let Some(l) = lang_of(inner) {
            out.lang = out.lang.or(Some(l));
            s = s.replacen(&c[0], " ", 1);
        } else if inner.is_empty() || NOISE.is_match(inner) && !matches!(inner, "上" | "中" | "下") {
            s = s.replacen(&c[0], " ", 1);
        }
    }
    if out.lang.is_none() {
        // "作品 日文版", "book.ja", "01 JP"
        let words: Vec<&str> = s.split([' ', '.', '-']).filter(|w| !w.is_empty()).collect();
        if let Some(l) = words.iter().skip(if words.len() > 1 { 1 } else { 0 }).find_map(|w| (w.chars().count() <= 8).then(|| lang_of(w)).flatten()) {
            out.lang = Some(l);
            let w = words.iter().rev().find(|w| lang_of(w) == Some(l)).unwrap().to_string();
            if words.len() > 1 {
                s = s.replacen(&w, " ", 1);
            }
        }
    }

    out.volume = take(&mut s, &VOL);
    out.chapter = take(&mut s, &CH);
    if let Some((before, after)) = s.clone().split_once(CUT) {
        out.part = tidy(after.rsplit(CUT).next().unwrap_or(""));
        s = before.to_string();
    }
    let mut t = tidy(&s);
    if out.volume.is_none() && out.chapter.is_none() && numbered {
        if let Some(c) = PART.captures(&t) {
            let rest = t[..c.get(0).unwrap().start()].trim().to_string();
            let sep = t[rest.len()..].chars().next().is_some_and(|c| !"上中下".contains(c));
            // "作品 上", "(下)" or just "上", but not "天上" or "地下".
            if rest.is_empty() || sep || t.ends_with(['巻', '卷', '冊', '册']) {
                out.volume = Some(match &c[1] { "上" => 1.0, "中" => 2.0, _ => 3.0 });
                t = rest;
            }
        } else if let Some(c) = TAIL.captures(&t) {
            let n = number(&c[1]);
            let rest = t[..c.get(0).unwrap().start()].trim_end_matches([' ', '-', '~', '.']).to_string();
            out.volume = n;
            out.bare = true;
            t = rest;
        }
    }
    out.title = tidy(&t);
    let author = first.filter(|f| kept_brackets.contains(f));
    if out.title.is_empty() {
        // Everything was in brackets: "[作者][作品][01]".
        let mut b = kept_brackets.into_iter();
        let (a, t) = (b.next(), b.next());
        match (a, t) {
            (Some(a), Some(t)) => (out.author, out.title) = (Some(a), t),
            (Some(t), None) => out.title = t,
            _ => {}
        }
    } else {
        out.author = author;
    }
    // "[社團 (作者)]" → the person, as doujinshi are commonly named.
    if let Some(a) = &out.author {
        if let Some(c) = PAREN.captures(a) {
            if c[1].trim().chars().count() >= 2 {
                out.author = Some(c[1].trim().to_string());
            }
        }
    }
    out
}

/// Which volume a folder holds: "第二卷", "作品名 Vol.2", "2巻", but not "第1-10巻" or "全10巻".
static FOLDER_VOL: Lazy<Vec<Regex>> = Lazy::new(|| {
    let mut v = VOL[..3].to_vec();
    v.push(Regex::new(r"^\s*(\d{1,3})\s*(?:巻|卷|冊|册)").unwrap());
    v
});
/// Several volumes: "第1-10巻", "v01-v10", "第一卷～第三卷", "第1卷至第3卷", "全10巻".
static MANY: Lazy<Regex> = Lazy::new(|| {
    let n = "[\\d零〇一二三四五六七八九十百千]";
    let mut any = vec![r"\d\s*[-~〜–～]\s*(?:第|vol\.?|v)?\s*\d|[全共]\s*\d".to_string()];
    // The same unit on both sides: "第二部 - 第一卷" is one volume.
    any.extend(["[巻卷冊册]", "集", "部"].map(|unit| format!(r"{n}\s*{unit}?\s*(?:[-~〜–—、&+至到]|\bto\s)\s*(?:第|vol(?:ume)?\.?|v)?\s*{n}+\s*(?:{unit}|$|[^\w\s.])")));
    Regex::new(&format!("(?i){}", any.join("|"))).unwrap()
});
static HALF: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\s*[上中下](?:巻|卷|冊|册|集|部|篇)\s*$").unwrap());

/// A folder for a part of the story or a run that has volumes of its own: "第三部", "Batman v2", "Batman Vol. 2 (2011)".
pub fn is_arc(folder: &str) -> bool {
    static RE: Lazy<Regex> = Lazy::new(|| Regex::new(&format!(r"(?i)第\s*{NUM}\s*[部集]|(?:^|[\s_\-\[(])(?:v\d{{1,3}}(?:$|[\s_\-\])])|vol(?:ume)?[\s._]*\d{{1,3}}\s*\((?:19|20)\d{{2}})")).unwrap());
    RE.is_match(folder)
}

/// A folder's name. `volume` is set only when everything in it belongs to that one volume.
pub fn folder(name: &str) -> BookName {
    if HALF.is_match(name) {
        let n = if name.contains('上') { 1.0 } else if name.contains('中') { 2.0 } else { 3.0 };
        return BookName { volume: Some(n), ..Default::default() };
    }
    let mut b = parse(name, false);
    let mut s: String = name.nfkc().collect::<String>().replace('_', " ");
    b.volume = if b.chapter.is_some() || MANY.is_match(&s) { None } else { take(&mut s, &FOLDER_VOL) };
    b
}

fn tidy(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.trim_matches(|c: char| c.is_whitespace() || "-_~.,、·:|".contains(c)).to_string()
}

impl BookName {
    pub fn numbered(&self) -> bool {
        self.volume.is_some() || self.chapter.is_some()
    }
    /// Inside a work's own folder, "01 The beginning" is chapter 1, not a work called that.
    pub fn leading_number(mut self) -> Self {
        if !self.numbered() {
            if let Some(c) = LEAD.captures(&self.title.clone()) {
                self.chapter = number(&c[1]);
                self.part = tidy(&c[2]);
                self.title.clear();
            }
        }
        self
    }
    /// Says only which volume or which language ("第1巻", "日文"), not which work.
    pub fn says_nothing(&self) -> bool {
        self.title.is_empty() || is_generic(&self.title) || self.lang.is_some() && only_lang(&self.title)
    }
}

/// "日文版", "中文翻譯": a language and nothing else.
fn only_lang(s: &str) -> bool {
    let rest = LANG_WORD.iter().fold(s.to_string(), |s, (r, _)| r.replace_all(&s, " ").into_owned());
    lang_of(s).is_some() && rest.chars().all(|c| c.is_whitespace() || "版本譯译文語语-_.()[]".contains(c))
}

/// Names of shelves, not of works.
pub fn is_generic(s: &str) -> bool {
    const WORDS: &[&str] = &[
        "漫畫", "漫画", "まんが", "マンガ", "コミック", "comic", "comics", "manga", "小說", "小说", "小説", "輕小說", "轻小说", "ライトノベル", "ラノベ", "novel", "novels", "light novel",
        "light novels", "book", "books", "ebook", "ebooks", "電子書", "电子书", "書", "书籍", "書籍", "epub", "txt", "cbz", "zip", "download", "downloads", "下載", "下载", "桌面", "desktop",
        "documents", "文件", "pictures", "圖片", "图片", "插畫", "插画", "同人", "同人誌", "同人志", "raw", "raws", "new folder", "新增資料夾", "新建文件夹", "reading", "library", "acgnm", "acgn",
        "單行本", "单行本", "單話", "单话", "連載", "连载", "完結", "完结", "volumes", "chapters", "其他", "other", "misc",
    ];
    let s = s.trim().to_lowercase();
    WORDS.contains(&s.as_str())
}

/// Order "2" before "10", and otherwise like the file explorer.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering::Equal;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().filter(|c| c.is_ascii_digit()) {
                        s.push(*c);
                        it.next();
                    }
                    let t = s.trim_start_matches('0').to_string();
                    (t.len(), t)
                };
                match run(&mut x).cmp(&run(&mut y)) {
                    Equal => {}
                    o => return o,
                }
            }
            (Some(c), Some(d)) => {
                // Separators before letters, so "01.jpg" < "01b.jpg" and "p1/…" < "p1a/…".
                let rank = |c: char| (c.is_alphanumeric(), c.to_lowercase().next().unwrap_or(c));
                match rank(c).cmp(&rank(d)) {
                    Equal => {
                        x.next();
                        y.next();
                    }
                    o => return o,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> (String, Option<f64>, Option<f64>) {
        let b = parse(s, true);
        (b.title, b.volume, b.chapter)
    }
    fn t(a: &str, v: Option<f64>, c: Option<f64>) -> (String, Option<f64>, Option<f64>) {
        (a.into(), v, c)
    }

    #[test]
    fn volumes_and_chapters() {
        assert_eq!(p("葬送のフリーレン 第03巻"), t("葬送のフリーレン", Some(3.0), None));
        assert_eq!(p("[山田鐘人×アベツカサ] 葬送のフリーレン 第12巻 [DL版]"), t("葬送のフリーレン", Some(12.0), None));
        assert_eq!(p("One Piece v105 (2023) (Digital)"), t("One Piece", Some(105.0), None));
        assert_eq!(p("Yotsuba&! Vol. 02"), t("Yotsuba&!", Some(2.0), None));
        assert_eq!(p("海賊王 第1100話"), t("海賊王", None, Some(1100.0)));
        assert_eq!(p("海賊王 第九十九話"), t("海賊王", None, Some(99.0)));
        assert_eq!(p("海賊王 第一百話"), t("海賊王", None, Some(100.0)));
        assert_eq!(p("第一百二十三章"), t("", None, Some(123.0)));
        assert_eq!(p("海賊王 第一千一百二十三話"), t("海賊王", None, Some(1123.0)));
        assert_eq!(p("Chapter 12.5"), t("", None, Some(12.5)));
        assert_eq!(p("第十二卷"), t("", Some(12.0), None));
        assert_eq!(p("第１巻"), t("", Some(1.0), None));
        assert_eq!(p("Vol.01 Ch.003"), t("", Some(1.0), Some(3.0)));
        assert_eq!(p("ソードアート・オンライン 07"), t("ソードアート・オンライン", Some(7.0), None));
        assert_eq!(p("よつばと! 上"), t("よつばと!", Some(1.0), None));
        assert_eq!(p("下巻"), t("", Some(3.0), None));
        assert_eq!(p("天上"), t("天上", None, None));
        assert_eq!(p("20世紀少年"), t("20世紀少年", None, None));
        let b = parse("第01話 冒險的開始", true);
        assert_eq!((b.title.as_str(), b.part.as_str(), b.chapter), ("", "冒險的開始", Some(1.0)));
        let b = parse("03 - 出發", true);
        assert!(!b.numbered());
        let b = b.leading_number();
        assert_eq!((b.title.as_str(), b.part.as_str(), b.chapter), ("", "出發", Some(3.0)));
        assert!(parse("日文", false).says_nothing(), "{:?}", parse("日文", false));
        assert!(parse("第1巻", false).says_nothing());
        assert!(!parse("日文補習班", false).says_nothing(), "{:?}", parse("日文補習班", false));
        assert_eq!(p("[作品名][03]"), t("作品名", Some(3.0), None));
    }

    #[test]
    fn folders_of_one_volume() {
        for (name, volume) in [
            ("第二卷", Some(2.0)),
            ("作品名 第十二卷", Some(12.0)),
            ("Vol.02", Some(2.0)),
            ("2巻", Some(2.0)),
            ("上卷", Some(1.0)),
            ("下巻", Some(3.0)),
            ("第1-10巻", None),
            ("作品名 v01-v10", None),
            ("全10巻", None),
            ("作品名 10巻", None),
            ("第12話", None),
            ("20世紀少年", None),
            ("第一卷～第三卷", None),
            ("第一~三卷", None),
            ("作品 第01巻-第10巻", None),
            ("作品 [第1巻-第10巻]", None),
            ("作品 第1卷~第10卷", None),
            ("第1卷至第3卷", None),
            ("作品 第一卷至第十卷", None),
            ("第1至10巻", None),
            ("第1卷、第2卷", None),
            ("Vol.1 - Vol.10", None),
            ("Vol. 1 to Vol. 5", None),
            ("第3巻 - 10年後", Some(3.0)),
            ("第3巻 - 2.5次元", Some(3.0)),
            ("第二卷 一個開始", Some(2.0)),
        ] {
            assert_eq!(folder(name).volume, volume, "{name}");
        }
        for (name, arc) in [("JOJO 第三部", true), ("Batman v2 (2011)", true), ("Batman Vol. 2 (2011)", true), ("作品 Vol.02", false), ("作品 第二卷 (2011)", false)] {
            assert_eq!(is_arc(name), arc, "{name}");
        }
        assert!(folder("上卷").says_nothing());
        assert_eq!(folder("作品名 第二卷").title, "作品名");
    }

    #[test]
    fn authors_and_languages() {
        let b = parse("(C102) [サークル名 (作者名)] 本のタイトル (ブルーアーカイブ) [中国翻訳]", true);
        assert_eq!(b.author.as_deref(), Some("作者名"));
        assert!(b.title.starts_with("本のタイトル"), "{b:?}");
        assert_eq!(parse("魔女之旅 01 [日文]", true).lang, Some("ja"));
        assert_eq!(parse("魔女之旅 01 (繁體)", true).lang, Some("zh-Hant"));
        let b = parse("魔女之旅 01.zh", true);
        assert_eq!((b.lang, b.volume, b.title.as_str()), (Some("zh"), Some(1.0), "魔女之旅"));
        let b = parse("日文", false);
        assert_eq!((b.lang, b.title.as_str()), (Some("ja"), "日文"));
        assert_eq!(parse("86", false).title, "86");
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["p10.jpg", "p2.jpg", "p1b.jpg", "p01.jpg", "P3.jpg", "cover.jpg"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["cover.jpg", "p01.jpg", "p1b.jpg", "p2.jpg", "P3.jpg", "p10.jpg"]);
    }
}
