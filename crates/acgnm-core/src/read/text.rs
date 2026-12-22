//! Novels: txt, HTML and epub as one list of blocks (paragraphs, headings, pictures) with chapters.

use super::pages::{ext, mime, read_capped};
use super::{epub, html};
use anyhow::{anyhow, bail, Result};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const TEXT_EXTS: &[&str] = &["epub", "txt", "html", "htm", "xhtml", "md"];
const MAX_TEXT: u64 = 64 << 20;
/// A text without recognisable chapters is cut into parts of this many paragraphs.
const PART: usize = 400;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Para,
    Heading(u8),
    Image(usize),
    Rule,
}

/// A piece of text in one style; `rt` = furigana above it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Run {
    pub t: String,
    pub rt: Option<String>,
    pub b: bool,
    pub i: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub kind: Kind,
    pub runs: Vec<Run>,
}

impl Block {
    pub fn para(t: &str) -> Self {
        Block { kind: Kind::Para, runs: vec![Run { t: t.into(), ..Default::default() }] }
    }
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.t.as_str()).collect()
    }
    /// For the Reader: a bare string for an ordinary paragraph, otherwise an object.
    pub fn json(&self) -> Value {
        let plain = |r: &Run| r.rt.is_none() && !r.b && !r.i;
        let runs = || {
            Value::Array(
                self.runs
                    .iter()
                    .map(|r| {
                        if plain(r) {
                            return json!(r.t);
                        }
                        let mut o = json!({ "t": r.t });
                        if let Some(rt) = &r.rt {
                            o["r"] = json!(rt);
                        }
                        if r.b {
                            o["b"] = json!(1);
                        }
                        if r.i {
                            o["i"] = json!(1);
                        }
                        o
                    })
                    .collect(),
            )
        };
        match &self.kind {
            Kind::Para if self.runs.iter().all(plain) => json!(self.text()),
            Kind::Para => json!({ "k": "p", "r": runs() }),
            Kind::Heading(l) => json!({ "k": "h", "l": l, "r": runs() }),
            Kind::Image(n) => json!({ "k": "img", "n": n }),
            Kind::Rule => json!({ "k": "hr" }),
        }
    }
}

/// Drop the indentation written as spaces; the Reader indents by itself.
pub fn trim_runs(runs: &mut Vec<Run>) {
    let blank = |c: char| c.is_whitespace() || c == '\u{feff}' || c == '\u{200b}';
    while let Some(r) = runs.first_mut() {
        r.t = r.t.trim_start_matches(blank).to_string();
        if !r.t.is_empty() {
            break;
        }
        runs.remove(0);
    }
    while let Some(r) = runs.last_mut() {
        r.t = r.t.trim_end_matches(blank).to_string();
        if !r.t.is_empty() {
            break;
        }
        runs.pop();
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Chapter {
    pub title: String,
    /// First block, and how many.
    pub start: usize,
    pub len: usize,
    pub level: u8,
}

#[derive(Debug, Default)]
pub struct TextBook {
    pub path: PathBuf,
    pub title: String,
    pub author: String,
    pub lang: String,
    pub series: String,
    pub volume: Option<f64>,
    /// Text written from right to left in columns (Japanese books).
    pub vertical: bool,
    pub blocks: Vec<Block>,
    pub chapters: Vec<Chapter>,
    /// Names inside the epub.
    pub images: Vec<String>,
    pub cover: Option<String>,
    /// Japanese and Chinese paragraphs alternate in this one file.
    pub mixed: bool,
}

impl TextBook {
    pub fn open(path: &Path) -> Result<Self> {
        let e = ext(path);
        let mut book = match e.as_str() {
            "epub" => epub::open(path)?,
            "txt" | "md" | "html" | "htm" | "xhtml" => {
                let len = std::fs::metadata(path).map_err(|e| anyhow!("檔案讀不到：{e}"))?.len();
                if len > MAX_TEXT {
                    bail!("文字檔太大（{} MB）", len >> 20);
                }
                let s = decode(&std::fs::read(path)?);
                if e == "txt" || e == "md" { from_txt(&s) } else { from_html(&s) }
            }
            _ => bail!("不支援的格式：{e}"),
        };
        if book.blocks.is_empty() {
            bail!("裡面沒有找到文字");
        }
        let (lang, mixed) = detect(&book.blocks);
        // What the text itself looks like beats a label: many files are marked wrongly or not at all.
        if !lang.is_empty() {
            book.lang = lang.into();
        }
        book.mixed = mixed;
        book.path = path.to_path_buf();
        Ok(book)
    }

    pub fn image(&self, n: usize) -> Result<(Vec<u8>, &'static str)> {
        let name = self.images.get(n).ok_or_else(|| anyhow!("找不到圖片"))?;
        self.resource(name)
    }
    pub fn cover(&self) -> Result<(Vec<u8>, &'static str)> {
        self.resource(self.cover.as_deref().ok_or_else(|| anyhow!("沒有封面"))?)
    }
    fn resource(&self, name: &str) -> Result<(Vec<u8>, &'static str)> {
        if !super::pages::is_image(name) {
            bail!("不是圖片");
        }
        let mut z = super::pages::open_zip(&self.path)?;
        let b = read_capped(z.by_name(name)?)?;
        Ok((b, mime(name)))
    }

    /// Everything but the text.
    pub fn outline(&self) -> Value {
        json!({ "title": self.title, "author": self.author, "lang": self.lang, "chapters": self.chapters, "total": self.blocks.len(), "mixed": self.mixed, "vertical": self.vertical })
    }

    pub fn chapter_of(&self, block: usize) -> usize {
        self.chapters.partition_point(|c| c.start <= block).saturating_sub(1)
    }

    pub fn search(&self, q: &str, limit: usize) -> Vec<Value> {
        let q = q.trim().to_lowercase();
        if q.is_empty() {
            return vec![];
        }
        let mut out = vec![];
        for (i, b) in self.blocks.iter().enumerate() {
            let t = b.text();
            let low = t.to_lowercase();
            if let Some(p) = low.find(&q) {
                // Same number of characters before it, though lowercasing may have changed the bytes.
                let at = low[..p].chars().count();
                let from = at.saturating_sub(16);
                let snip: String = t.chars().skip(from).take(q.chars().count() + 48).collect();
                out.push(json!({ "block": i, "chapter": self.chapter_of(i), "text": format!("{}{snip}", if from > 0 { "…" } else { "" }) }));
                if out.len() >= limit {
                    break;
                }
            }
        }
        out
    }
}

/// Fill in chapters from their first blocks; what comes before the first one becomes its own part.
pub fn chapters_from(starts: Vec<(usize, String, u8)>, total: usize) -> Vec<Chapter> {
    let mut starts: Vec<_> = starts.into_iter().filter(|s| s.0 < total).collect();
    starts.sort_by_key(|s| s.0);
    starts.dedup_by_key(|s| s.0);
    if starts.first().is_none_or(|s| s.0 > 0) {
        starts.insert(0, (0, if starts.is_empty() { String::new() } else { "開頭".into() }, 1));
    }
    let ends: Vec<usize> = starts.iter().skip(1).map(|s| s.0).chain([total]).collect();
    starts.into_iter().zip(ends).map(|((start, title, level), end)| Chapter { title, start, len: end - start, level }).collect()
}

/// Cut a long text without chapters into parts, so a screen never holds all of it.
fn split_long(chapters: Vec<Chapter>, blocks: &[Block]) -> Vec<Chapter> {
    let mut out = vec![];
    for c in chapters {
        if c.len <= PART * 4 {
            out.push(c);
            continue;
        }
        let parts = c.len.div_ceil(PART);
        for p in 0..parts {
            let start = c.start + p * PART;
            let len = PART.min(c.start + c.len - start);
            let title = if c.title.is_empty() { blocks[start].text().chars().take(18).collect() } else { format!("{}（{}/{parts}）", c.title, p + 1) };
            out.push(Chapter { title, start, len, level: c.level });
        }
    }
    out
}

pub fn finish(blocks: Vec<Block>, starts: Vec<(usize, String, u8)>) -> TextBook {
    let chapters = split_long(chapters_from(starts, blocks.len()), &blocks);
    TextBook { blocks, chapters, ..Default::default() }
}

pub fn decode(b: &[u8]) -> String {
    if let Some((enc, skip)) = encoding_rs::Encoding::for_bom(b) {
        return enc.decode_without_bom_handling(&b[skip..]).0.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    if damaged_utf8(b) {
        return String::from_utf8_lossy(b).into_owned();
    }
    // UTF-16 without a mark: every other byte of the line breaks is zero.
    let zeros = |odd: usize| b.iter().take(4096).skip(odd).step_by(2).filter(|x| **x == 0).count();
    let half = b.len().min(4096) / 2;
    if half > 8 && zeros(1) * 20 > half {
        return encoding_rs::UTF_16LE.decode_without_bom_handling(b).0.into_owned();
    }
    if half > 8 && zeros(0) * 20 > half {
        return encoding_rs::UTF_16BE.decode_without_bom_handling(b).0.into_owned();
    }
    let mut det = chardetng::EncodingDetector::new();
    // Never "that was all": a file cut inside a character would then count as broken in its real encoding.
    det.feed(&b[..b.len().min(1 << 20)], false);
    let guess = det.guess(None, false);
    guess.decode_without_bom_handling(b).0.into_owned()
}

/// UTF-8 with a few bad bytes, or cut off inside a character. Text in another encoding almost never forms valid
/// UTF-8 characters, let alone several for every mistake.
fn damaged_utf8(b: &[u8]) -> bool {
    let (mut good, mut bad, mut at_end) = (0, 0, 0);
    for c in b.utf8_chunks() {
        good += c.valid().chars().filter(|c| !c.is_ascii()).count();
        at_end = !c.invalid().is_empty() as usize;
        bad += at_end;
    }
    good > 0 && (bad - at_end) * 4 <= good
}

static HEAD: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?x)^\s*(?:
            (?:正文\s*)? 第\s*[0-9０-９零〇一二三四五六七八九十百千兩两]+\s*[章話话回節节卷部集幕篇巻](?:[\s　:：、.．—－-].*|[^。，,！!？?」]{0,30})?
          | (?i:chapter|part|episode)\s*[\dIVXivx]+\b.{0,60}
          | (?i:prologue|epilogue|interlude|afterword)\b.{0,40}
          | (?:プロローグ|エピローグ|序章|終章|序幕|終幕|幕間|間章|楔子|尾聲|尾声|後記|后记|あとがき|序言|前言|番外篇?|番外編|外傳|外传|閑話|閒話|闲话)(?:$|[\s　:：0-9０-９一二三四五六七八九十].{0,40})
        )\s*$",
    )
    .unwrap()
});
/// Aozora Bunko: 漢字《かんじ》, with ｜ marking where the base starts when that isn't clear.
static AOZORA_RUBY: Lazy<Regex> = Lazy::new(|| Regex::new(r"｜([^｜《》]{1,30})《([^《》]{1,40})》|([\p{Han}々〆ヶ]{1,20})《([\p{Hiragana}\p{Katakana}ー・]{1,40})》").unwrap());
static AOZORA_NOTE: Lazy<Regex> = Lazy::new(|| Regex::new(r"［＃[^］]*］").unwrap());
/// ［＃「一」は中見出し］, ［＃大見出し］…［＃大見出し終わり］, ［＃３字下げ、同行小見出し］. Other notes may quote the word.
static AOZORA_HEAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"［＃[^］]*[大中小]見出し(?:終わり)?］").unwrap());

fn from_txt(s: &str) -> TextBook {
    let aozora = AOZORA_RUBY.find_iter(s).take(3).count() == 3 || s.contains("［＃");
    let mut blocks = vec![];
    let mut starts = vec![];
    let mut blank = 0;
    for line in s.lines() {
        let marked = aozora && AOZORA_HEAD.is_match(line);
        let line = if aozora { AOZORA_NOTE.replace_all(line, "") } else { line.into() };
        let t = line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if t.is_empty() {
            blank += 1;
            continue;
        }
        // "* * *" and the like.
        if t.chars().count() <= 24 && t.chars().all(|c| c.is_whitespace() || "*＊◇◆○●□■☆★─―—-=＝~～_#".contains(c)) {
            blocks.push(Block { kind: Kind::Rule, runs: vec![] });
            blank = 0;
            continue;
        }
        let md = t.strip_prefix('#').map(|r| r.trim_start_matches('#').trim()).filter(|r| !r.is_empty() && t.starts_with("# ") | t.starts_with("## ") | t.starts_with("### "));
        let head = md.unwrap_or(t);
        if marked || md.is_some() || (head.chars().count() <= 60 && HEAD.is_match(head)) {
            starts.push((blocks.len(), head.to_string(), 1));
            blocks.push(Block { kind: Kind::Heading(2), runs: vec![Run { t: head.into(), ..Default::default() }] });
        } else {
            // Three or more empty lines are a break in the story in files that otherwise use one or two.
            if blank >= 3 && !blocks.is_empty() && !matches!(blocks.last(), Some(Block { kind: Kind::Heading(_) | Kind::Rule, .. })) {
                blocks.push(Block { kind: Kind::Rule, runs: vec![] });
            }
            blocks.push(if aozora { Block { kind: Kind::Para, runs: ruby_runs(t) } } else { Block::para(t) });
        }
        blank = 0;
    }
    // A table of contents at the top repeats every title: headings right next to each other whose text comes
    // again later are that list, not chapters. (Plain repeats stay: "第一章" of volume 1 and of volume 2.)
    let all = starts.clone();
    let mut i = 0;
    starts.retain(|s| {
        let near = (i > 0 && all[i - 1].0 + 1 == s.0) || all.get(i + 1).is_some_and(|n| n.0 == s.0 + 1);
        let again = all[i + 1..].iter().any(|n| n.1 == s.1);
        i += 1;
        !(near && again)
    });
    finish(blocks, starts)
}

fn ruby_runs(t: &str) -> Vec<Run> {
    let mut runs = vec![];
    let mut last = 0;
    for c in AOZORA_RUBY.captures_iter(t) {
        let m = c.get(0).unwrap();
        if m.start() > last {
            runs.push(Run { t: t[last..m.start()].into(), ..Default::default() });
        }
        let (base, rt) = c.get(1).zip(c.get(2)).or_else(|| c.get(3).zip(c.get(4))).unwrap();
        runs.push(Run { t: base.as_str().into(), rt: Some(rt.as_str().into()), ..Default::default() });
        last = m.end();
    }
    if last < t.len() {
        runs.push(Run { t: t[last..].replace('｜', ""), ..Default::default() });
    }
    runs
}

fn from_html(s: &str) -> TextBook {
    let p = html::parse(s, |_| None);
    let starts = heading_starts(&p.blocks);
    let mut b = finish(p.blocks, starts);
    b.title = p.title;
    b
}

pub fn heading_starts(blocks: &[Block]) -> Vec<(usize, String, u8)> {
    blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| match b.kind {
            Kind::Heading(l) if l <= 3 => Some((i, b.text(), 1)),
            _ => None,
        })
        .collect()
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3041..=0x309f | 0x30a1..=0x30fa | 0x31f0..=0x31ff)
}
fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff)
}

/// "ja" or "zh" for one paragraph, None if it could be either ("……", "OK").
pub fn para_lang(t: &str) -> Option<&'static str> {
    let (mut kana, mut han) = (0, 0);
    for c in t.chars() {
        kana += is_kana(c) as usize;
        han += is_han(c) as usize;
    }
    match (kana, han) {
        (0, 0) => None,
        (0, h) => (h >= 2).then_some("zh"),
        // A の or a character's katakana name inside a Chinese sentence doesn't make it Japanese.
        (k, h) if k * 8 >= h + k => Some("ja"),
        _ => Some("zh"),
    }
}

/// Language of a text, and whether it holds Japanese and Chinese versions of the same paragraphs in turn.
pub fn detect(blocks: &[Block]) -> (&'static str, bool) {
    const HANT: &str = "這個們來時說會對沒為樣還過裡開點經問學與見麼從兩樂實現覺聽關門歡讓當後";
    const HANS: &str = "这个们来时说会对没为样还过里开点经问学与见么从两乐实现觉听关门欢让当后";
    let step = (blocks.len() / 1500).max(1);
    let (mut ja, mut zh, mut other, mut turns, mut last) = (0usize, 0usize, 0usize, 0usize, None);
    let (mut hant, mut hans) = (0, 0);
    for (i, b) in blocks.iter().enumerate() {
        if b.kind != Kind::Para {
            continue;
        }
        let t = b.text();
        let l = para_lang(&t);
        if l.is_some() && last.is_some() && l != last {
            turns += 1;
        }
        last = l.or(last);
        match l {
            Some("ja") => ja += 1,
            Some(_) => zh += 1,
            None => other += 1,
        }
        if i % step == 0 && l == Some("zh") {
            for c in t.chars() {
                if HANT.contains(c) != HANS.contains(c) {
                    if HANT.contains(c) { hant += 1 } else { hans += 1 }
                }
            }
        }
    }
    let known = ja + zh;
    let mixed = known >= 8 && ja * 4 >= known && zh * 4 >= known && turns * 2 >= ja.min(zh) * 2;
    let lang = if known == 0 {
        if other > 0 { "en" } else { "" }
    } else if ja * 3 >= known {
        "ja"
    } else if other > known * 4 {
        "en"
    } else if hant == 0 && hans == 0 {
        "zh"
    } else if hant >= hans {
        "zh-Hant"
    } else {
        "zh-Hans"
    };
    (lang, mixed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_chapters_and_ruby() {
        let t = "書名\n\n目錄\n第一章 出發\n第二章 重逢\n\n\n第一章 出發\n　　天亮了。\n她說：「走吧。」\n＊＊＊\n第二章 重逢\n　　三天後。\n第三次見面時他笑了。\n後記\n謝謝大家。\n";
        let b = from_txt(t);
        let c: Vec<_> = b.chapters.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(c, ["開頭", "第一章 出發", "第二章 重逢", "後記"]);
        assert_eq!(b.blocks[b.chapters[1].start + 1].text(), "天亮了。");
        assert_eq!(b.chapters.iter().map(|c| c.len).sum::<usize>(), b.blocks.len());

        let b = from_txt("［＃３字下げ］一［＃「一」は中見出し］\n吾輩《わがはい》は｜猫である《ねこである》。名前《なまえ》は無い。\n");
        assert_eq!(b.blocks[1].text(), "吾輩は猫である。名前は無い。");
        assert_eq!(b.blocks[1].runs[0].rt.as_deref(), Some("わがはい"));
        assert_eq!(b.chapters[0].title, "一");
        // 《書名》 in Chinese is not furigana.
        assert_eq!(from_txt("他讀《紅樓夢》和《水滸傳》與《三國演義》。").blocks[0].text(), "他讀《紅樓夢》和《水滸傳》與《三國演義》。");
    }

    #[test]
    fn aozora_headings_are_annotations() {
        let t = "［＃大見出し］上［＃大見出し終わり］\n新聞の見出しを読んだ。\n「大見出し」［＃「大見出し」に傍点］と彼は言った。\n［＃３字下げ］その一［＃「その一」は同行中見出し］\n終わり。\n";
        let b = from_txt(t);
        assert_eq!(b.chapters.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["上", "その一"]);
        assert_eq!(b.blocks.iter().filter(|b| b.kind == Kind::Para).count(), 3);
    }

    #[test]
    fn damaged_files_keep_their_encoding() {
        let zh = "第一章 出發\r\n這是一個測試，看看繁體中文的編碼能不能正確讀出來。他說：「沒問題。」";
        let ja = "第一章\r\nこれはテストです。文字コードが正しく読めるかどうか確認します。";
        let cn = "第一章 出发\r\n这是一个测试，看看简体中文的编码能不能正确读出来。他说：“没问题。”";
        for t in [zh, ja, cn, "It’s “fine”, he said… twice é"] {
            let b = t.as_bytes();
            let last = t.chars().last().unwrap();
            for cut in 1..last.len_utf8() {
                assert_eq!(decode(&b[..b.len() - cut]), format!("{}\u{fffd}", &t[..t.len() - last.len_utf8()]));
            }
            let mut stray = b.to_vec();
            stray.insert(t.find(' ').or(t.find('\r')).unwrap(), 0xff);
            assert_eq!(decode(&stray).replace('\u{fffd}', ""), t);
        }
        // Others cut in the same way are still themselves.
        let head = |t: &'static str| t.trim_end_matches(['。', '」', '”']);
        for (enc, t) in [(encoding_rs::BIG5, zh), (encoding_rs::SHIFT_JIS, ja), (encoding_rs::EUC_JP, ja), (encoding_rs::GBK, cn)] {
            let b = enc.encode(t).0;
            let got = decode(&b[..b.len() - 1]);
            assert!(got.starts_with(head(t)), "{}: {got}", enc.name());
        }
        let le: Vec<u8> = ja.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert!(decode(&le[..le.len() - 1]).starts_with(head(ja)));
    }

    #[test]
    fn encodings() {
        let zh = "第一章 出發\r\n這是一個測試，看看繁體中文的編碼能不能正確讀出來。他說：「沒問題。」\r\n";
        let ja = "第一章\r\nこれはテストです。文字コードが正しく読めるかどうか確認します。\r\n";
        let cn = "第一章 出发\r\n这是一个测试，看看简体中文的编码能不能正确读出来。他说：“没问题。”\r\n";
        assert_eq!(decode(&encoding_rs::BIG5.encode(zh).0), zh);
        assert_eq!(decode(&encoding_rs::SHIFT_JIS.encode(ja).0), ja);
        assert_eq!(decode(&encoding_rs::GBK.encode(cn).0), cn);
        assert_eq!(decode(&encoding_rs::EUC_JP.encode(ja).0), ja);
        let le: Vec<u8> = zh.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode(&le), zh);
        for (t, l) in [(zh, "zh-Hant"), (ja, "ja"), (cn, "zh-Hans")] {
            assert_eq!(detect(&from_txt(t).blocks).0, l);
        }
    }

    #[test]
    fn mixed_and_long() {
        let pair = "彼女は静かに笑った。\n她靜靜地笑了。\n「行こう」\n「走吧。」\n";
        let b = from_txt(&pair.repeat(6));
        assert_eq!(detect(&b.blocks), ("ja", true));
        assert!(!detect(&from_txt(&"彼女は静かに笑った。\n".repeat(20)).blocks).1);

        let b = from_txt(&"一段文字。\n".repeat(5000));
        assert_eq!(b.chapters.len(), 13);
        assert_eq!(b.chapter_of(0), 0);
        assert_eq!(b.chapter_of(4999), 12);
    }

    #[test]
    fn finds_text() {
        let b = from_txt("魔女の旅\nイレイナは旅人です。\nSaya smiled.");
        let r = b.search("SAYA", 10);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["block"], 2);
        assert_eq!(b.search("イレイナ", 10)[0]["text"], "イレイナは旅人です。");
    }
}
