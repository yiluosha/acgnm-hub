//! (X)HTML to plain blocks. Nothing of the markup is passed on: the result is text with a few flags, so
//! scripts, styles, links and event handlers in a book have no way into the app's page.

use super::text::{Block, Kind, Run};
use std::collections::HashMap;

/// Blocks, and where each `id` in the source points (index of the block that starts there or follows).
pub struct Parsed {
    pub blocks: Vec<Block>,
    pub ids: HashMap<String, usize>,
    pub title: String,
}

const BLOCK_TAGS: &[&str] = &[
    "p", "div", "section", "article", "li", "ul", "ol", "dl", "dt", "dd", "blockquote", "pre", "table", "tr", "td", "th", "figure", "figcaption", "header", "footer", "aside", "main",
    "body", "nav", "address", "center", "hr", "br", "h1", "h2", "h3", "h4", "h5", "h6",
];
/// Everything up to the closing tag is dropped.
const SKIP_TAGS: &[&str] = &["script", "style", "noscript", "template", "iframe", "object", "math", "audio", "video", "rp", "select", "textarea"];

struct Out {
    blocks: Vec<Block>,
    runs: Vec<Run>,
    kind: Kind,
    ids: HashMap<String, usize>,
    bold: u32,
    italic: u32,
}

impl Out {
    fn text(&mut self, t: &str) {
        if t.is_empty() {
            return;
        }
        let (b, i) = (self.bold > 0 && !matches!(self.kind, Kind::Heading(_)), self.italic > 0);
        match self.runs.last_mut() {
            Some(r) if r.rt.is_none() && r.b == b && r.i == i => r.t.push_str(t),
            _ => self.runs.push(Run { t: t.into(), rt: None, b, i }),
        }
    }
    fn flush(&mut self) {
        let mut runs = std::mem::take(&mut self.runs);
        super::text::trim_runs(&mut runs);
        if !runs.is_empty() {
            self.blocks.push(Block { kind: self.kind.clone(), runs });
        }
    }
}

/// `image` turns an `<img src>` into the number the Reader asks for, or None to leave the picture out.
pub fn parse(src: &str, mut image: impl FnMut(&str) -> Option<usize>) -> Parsed {
    let mut o = Out { blocks: vec![], runs: vec![], kind: Kind::Para, ids: HashMap::new(), bold: 0, italic: 0 };
    let mut title = String::new();
    let (mut ruby, mut in_rt, mut in_title) = (false, false, false);
    let (mut base, mut rt) = (String::new(), String::new());
    let mut rest = src;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            push(&mut o, rest, ruby, in_rt, in_title, &mut base, &mut rt, &mut title);
            break;
        };
        push(&mut o, &rest[..lt], ruby, in_rt, in_title, &mut base, &mut rt, &mut title);
        rest = &rest[lt..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map(|i| &r[i + 3..]).unwrap_or("");
            continue;
        }
        if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let end = r.find("]]>").unwrap_or(r.len());
            o.text(&r[..end]);
            rest = r.get(end + 3..).unwrap_or("");
            continue;
        }
        // A "<" that starts no tag is text.
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
            o.text("<");
            rest = &rest[1..];
            continue;
        }
        let end = tag_end(rest);
        let tag = &rest[1..end];
        rest = rest.get(end + 1..).unwrap_or("");
        if tag.starts_with(['!', '?']) {
            continue;
        }
        let close = tag.starts_with('/');
        let body = tag.trim_start_matches('/');
        let name_len = body.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(body.len());
        let full = body[..name_len].to_ascii_lowercase();
        let name = full.rsplit(':').next().unwrap_or("").to_string();
        let attrs = &body[name_len..];
        let empty = attrs.trim_end().ends_with('/');

        if !close && SKIP_TAGS.contains(&name.as_str()) && !empty {
            rest = skip_to_close(rest, &full);
            continue;
        }
        if !close {
            for k in ["id", "name"] {
                if let Some(id) = attr(attrs, k).filter(|_| k == "id" || name == "a") {
                    // Text already collected belongs to the block before, unless this tag sits inside it.
                    if BLOCK_TAGS.contains(&name.as_str()) {
                        o.flush();
                    }
                    o.ids.entry(id).or_insert(o.blocks.len());
                }
            }
        }
        match name.as_str() {
            "title" => in_title = !close && !empty,
            "ruby" => {
                if close {
                    finish_ruby(&mut o, &mut base, &mut rt);
                }
                ruby = !close;
                in_rt = false;
            }
            "rt" | "rtc" if ruby => {
                if close && !base.is_empty() {
                    finish_ruby(&mut o, &mut base, &mut rt);
                }
                in_rt = !close;
            }
            "b" | "strong" => o.bold = if close { o.bold.saturating_sub(1) } else { o.bold + 1 },
            "i" | "em" | "cite" => o.italic = if close { o.italic.saturating_sub(1) } else { o.italic + 1 },
            "img" | "image" if !close => {
                let src = attr(attrs, "src").or_else(|| attr(attrs, "xlink:href")).or_else(|| attr(attrs, "href"));
                if let Some(n) = src.and_then(|s| image(&s)) {
                    // Small pictures inside a line (gaiji) stay out; those have an alt text instead.
                    let inline = attr(attrs, "class").is_some_and(|c| c.contains("gaiji"));
                    if inline {
                        o.text(&attr(attrs, "alt").unwrap_or_default());
                    } else {
                        o.flush();
                        o.blocks.push(Block { kind: Kind::Image(n), runs: vec![] });
                    }
                }
            }
            "hr" if !close => {
                o.flush();
                o.blocks.push(Block { kind: Kind::Rule, runs: vec![] });
            }
            n if BLOCK_TAGS.contains(&n) => {
                o.flush();
                let level = n.strip_prefix('h').and_then(|d| d.parse::<u8>().ok());
                o.kind = match level {
                    Some(l) if !close && !empty => Kind::Heading(l),
                    _ => Kind::Para,
                };
            }
            _ => {}
        }
    }
    finish_ruby(&mut o, &mut base, &mut rt);
    o.flush();
    Parsed { blocks: o.blocks, ids: o.ids, title: title.trim().to_string() }
}

#[allow(clippy::too_many_arguments)]
fn push(o: &mut Out, raw: &str, ruby: bool, in_rt: bool, in_title: bool, base: &mut String, rt: &mut String, title: &mut String) {
    if raw.is_empty() {
        return;
    }
    let mut t = String::with_capacity(raw.len());
    // What this text continues, across inline tags; empty at the start of a paragraph.
    let before = if in_title {
        title.as_str()
    } else if in_rt {
        ""
    } else if !base.is_empty() {
        base.as_str()
    } else {
        o.runs.last().map(|r| r.t.as_str()).unwrap_or("")
    };
    let gap = |t: &str| {
        let s = if t.is_empty() { before } else { t };
        !s.is_empty() && !s.ends_with(' ') && !ends_cjk(s)
    };
    let mut space = false;
    // Line breaks in the source are only layout; between CJK characters they aren't even a space.
    for c in raw.chars() {
        if matches!(c, ' ' | '\t' | '\r' | '\n') {
            space = true;
        } else {
            if space && !is_cjk(c) && gap(&t) {
                t.push(' ');
            }
            space = false;
            t.push(c);
        }
    }
    if space && gap(&t) {
        t.push(' ');
    }
    let t = entities(&t);
    if in_title {
        title.push_str(&t);
    } else if ruby && in_rt {
        rt.push_str(t.trim());
    } else if ruby {
        base.push_str(&t);
    } else {
        o.text(&t);
    }
}

fn finish_ruby(o: &mut Out, base: &mut String, rt: &mut String) {
    let (b, r) = (std::mem::take(base), std::mem::take(rt));
    if b.starts_with(' ') && !b.trim().is_empty() {
        o.text(" ");
    }
    if b.trim().is_empty() || r.is_empty() {
        o.text(&b);
    } else {
        o.runs.push(Run { t: b.trim().into(), rt: Some(r), b: o.bold > 0, i: o.italic > 0 });
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x2e80..=0x9fff | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xffef | 0x20000..=0x3ffff)
}
/// Dashes, curly quotes and dots are written in every language: what stands before them decides.
fn ends_cjk(s: &str) -> bool {
    s.chars().rev().find(|c| !matches!(c, '\u{2010}'..='\u{2027}')).is_some_and(is_cjk)
}

/// Index of the '>' that ends the tag at the start of `s`, skipping quoted attribute values.
fn tag_end(s: &str) -> usize {
    let mut quote = 0u8;
    for (i, b) in s.bytes().enumerate().skip(1) {
        match b {
            b'"' | b'\'' if quote == 0 && s.as_bytes()[..i].iter().rev().find(|c| !c.is_ascii_whitespace()) == Some(&b'=') => quote = b,
            _ if b == quote && quote != 0 => quote = 0,
            b'>' if quote == 0 => return i,
            _ => {}
        }
    }
    s.len()
}

fn skip_to_close<'a>(s: &'a str, name: &str) -> &'a str {
    let b = s.as_bytes();
    let mut i = 0;
    while let Some(p) = s[i..].find("</") {
        let at = i + p;
        let n = at + 2 + name.len();
        if b.get(at + 2..n).is_some_and(|x| x.eq_ignore_ascii_case(name.as_bytes())) {
            return s[at..].find('>').map(|e| &s[at + e + 1..]).unwrap_or("");
        }
        i = at + 2;
    }
    ""
}

pub fn attr(attrs: &str, name: &str) -> Option<String> {
    let b = attrs.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' {
            i += 1;
        }
        let key = &attrs[start..i];
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val = "";
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let s = i + 1;
                i = s;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                val = &attrs[s..i];
                i = (i + 1).min(b.len());
            } else {
                let s = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                val = &attrs[s..i];
            }
        }
        if key.eq_ignore_ascii_case(name) {
            return Some(entities(val));
        }
        if start == i {
            i += 1;
        }
    }
    None
}

pub fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // The longest name used here has 8 letters; look a little further, on character boundaries.
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(i, _)| i);
        let known = end.and_then(|e| {
            let name = &rest[1..e];
            let c = match name {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                "apos" => "'",
                "nbsp" => "\u{a0}",
                "ensp" => "\u{2002}",
                "emsp" => "\u{3000}",
                "hellip" => "…",
                "mdash" => "—",
                "ndash" => "–",
                "lsquo" => "‘",
                "rsquo" => "’",
                "ldquo" => "“",
                "rdquo" => "”",
                "middot" => "·",
                "bull" => "•",
                "times" => "×",
                "hearts" => "♥",
                "copy" => "©",
                "reg" => "®",
                "deg" => "°",
                "shy" | "zwnj" | "zwj" | "lrm" | "rlm" => "",
                _ => {
                    let n = name.strip_prefix('#')?;
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    let c = char::from_u32(code).filter(|c| !c.is_control() || *c == '\n')?;
                    return Some((c.to_string(), e));
                }
            };
            Some((c.to_string(), e))
        });
        match known {
            Some((c, e)) => {
                out.push_str(&c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(p: &Parsed) -> Vec<String> {
        p.blocks.iter().map(|b| b.text()).collect()
    }

    #[test]
    fn blocks_ruby_and_nothing_else() {
        let p = parse(
            r#"<?xml version="1.0"?><html><head><title>第一章</title><style>p{color:red}</style></head>
            <body onload="alert(1)"><h1 id="c1">第一章　出発</h1>
            <p>　<ruby>魔女<rp>(</rp><rt>まじょ</rt><rp>)</rp></ruby>は
            笑った。</p><script>alert("x > y")</script><p title="a > b">two&nbsp;words &amp; <b>bold</b> &lt;tag&gt;</p>
            <img src="../img/1.jpg" onerror="alert(1)"/><p><br/></p><p id="end">line one<br>line two</p></body></html>"#,
            |s| s.ends_with("1.jpg").then_some(0),
        );
        assert_eq!(p.title, "第一章");
        assert_eq!(texts(&p), ["第一章　出発", "魔女は笑った。", "two\u{a0}words & bold <tag>", "", "line one", "line two"]);
        assert_eq!(p.blocks[1].runs[0].rt.as_deref(), Some("まじょ"));
        assert_eq!(p.blocks[3].kind, Kind::Image(0));
        assert_eq!((p.ids["c1"], p.ids["end"]), (0, 4));
        assert!(p.blocks[2].runs.iter().any(|r| r.b && r.t == "bold"));
    }

    #[test]
    fn spaces_across_inline_tags() {
        let one = |s: &str| texts(&parse(s, |_| None)).join("|");
        assert_eq!(one("<p>\n  a very\n<i>important</i>\nthing\n</p>"), "a very important thing");
        assert_eq!(one("<p>a <b>b</b> <i>c</i>\n<a href='x'>d</a>, e <i> f </i> g</p>"), "a b c d, e f g");
        assert_eq!(one("<p>He said\n“no” to <i>her</i>\n— twice.</p>"), "He said “no” to her — twice.");
        assert_eq!(one("<p>see\n<ruby>\nTokyo<rt>とうきょう</rt> Tower<rt>たわー</rt></ruby>\nnow</p>"), "see Tokyo Tower now");
        // Never between Chinese or Japanese characters, whatever the punctuation.
        assert_eq!(one("<p>他說\n<b>你好</b>\n嗎——\n“好”\n。</p><p>\n<ruby>漢<rt>かん</rt></ruby>\n<i>字</i>\n</p>"), "他說你好嗎——“好”。|漢字");
        assert_eq!(parse("<title>a\nb</title>", |_| None).title, "a b");
    }

    #[test]
    fn broken_markup_ends() {
        for s in ["<", "<p", "a < b", "<script>never closed", "<p title=\"x", "&", "&#xffffffff;", "&#0;", "<ruby>漢", "</", "<!--", "&日本語日本語日本語日本語;"] {
            parse(s, |_| None);
        }
        assert_eq!(texts(&parse("a < b", |_| None)), ["a < b"]);
        assert_eq!(texts(&parse("<ruby>漢<rt>かん</rt>字<rt>じ</rt></ruby>", |_| None)), ["漢字"]);
    }
}
