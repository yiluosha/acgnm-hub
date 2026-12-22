//! EPUB 2 and 3: reading order, contents, metadata and text. DRM-protected books are recognised and refused.

use super::pages::{needs_password, open_zip, read_capped};
use super::text::{chapters_from, heading_starts, Block, TextBook};
use super::{html, names};
use anyhow::{anyhow, bail, Result};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

type Zip = zip::ZipArchive<BufReader<File>>;

/// Text files of one book together, unpacked.
const MAX_TOTAL: usize = 200 << 20;

fn xml(s: &str) -> Result<Document<'_>> {
    // NCX files have a DOCTYPE. External entities are never loaded, and roxmltree limits expansion itself.
    let opt = ParsingOptions { allow_dtd: true, nodes_limit: 2_000_000, ..Default::default() };
    Document::parse_with_options(s, opt).map_err(|e| anyhow!("epub 的目錄檔讀不出來：{e}"))
}

fn text_of(z: &mut Zip, name: &str) -> Result<String> {
    let f = z.by_name(name).map_err(|_| anyhow!("epub 裡少了 {name}"))?;
    let b = read_capped(f)?;
    Ok(super::text::decode(&b))
}

fn local<'a>(n: &Node<'a, '_>) -> &'a str {
    n.tag_name().name()
}
fn all<'a, 'i>(d: &'a Document<'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    d.descendants().filter(move |n| n.is_element() && n.tag_name().name() == name)
}
fn words(n: Node) -> String {
    n.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `href` as written in the file `base` → name inside the zip, and the part after '#'.
fn resolve(base: &str, href: &str) -> (String, String) {
    let (path, frag) = href.split_once('#').unwrap_or((href, ""));
    let path = percent(path);
    let mut parts: Vec<&str> = if path.starts_with('/') { vec![] } else { base.split('/').collect() };
    if !path.starts_with('/') {
        parts.pop();
    }
    if path.is_empty() {
        return (base.to_string(), percent(frag));
    }
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    (parts.join("/"), percent(frag))
}

fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| (x as char).to_digit(16);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Item {
    href: String,
    kind: String,
    props: String,
}

struct Package {
    path: String,
    title: String,
    author: String,
    lang: String,
    series: String,
    volume: Option<f64>,
    rtl: bool,
    items: HashMap<String, Item>,
    spine: Vec<String>,
    ncx: Option<String>,
    cover: Option<String>,
}

fn package(z: &mut Zip) -> Result<Package> {
    if z.by_name("META-INF/container.xml").is_err_and(|e| needs_password(&e)) {
        bail!("這本 epub 加了密碼，打不開");
    }
    let container = text_of(z, "META-INF/container.xml").map_err(|_| anyhow!("這不是有效的 epub"))?;
    let path = all(&xml(&container)?, "rootfile").find_map(|n| n.attribute("full-path").map(String::from)).ok_or_else(|| anyhow!("這不是有效的 epub"))?;
    let opf = text_of(z, &path)?;
    let d = xml(&opf)?;
    let first = |name: &'static str| all(&d, name).map(words).find(|t| !t.is_empty()).unwrap_or_default();
    let mut p = Package {
        title: first("title"),
        author: first("creator"),
        lang: first("language"),
        series: String::new(),
        volume: None,
        rtl: false,
        items: HashMap::new(),
        spine: vec![],
        ncx: None,
        cover: None,
        path,
    };
    let mut cover_id = None;
    for m in all(&d, "meta") {
        let content = || m.attribute("content").unwrap_or("").trim().to_string();
        match (m.attribute("name"), m.attribute("property")) {
            (Some("calibre:series"), _) => p.series = content(),
            (Some("calibre:series_index"), _) => p.volume = content().parse().ok(),
            (Some("cover"), _) => cover_id = Some(content()),
            (_, Some("belongs-to-collection")) if p.series.is_empty() => p.series = words(m),
            (_, Some("group-position")) if p.volume.is_none() => p.volume = words(m).parse().ok(),
            _ => {}
        }
    }
    for i in all(&d, "item") {
        let (Some(id), Some(href)) = (i.attribute("id"), i.attribute("href")) else { continue };
        let item = Item { href: resolve(&p.path, href).0, kind: i.attribute("media-type").unwrap_or("").into(), props: i.attribute("properties").unwrap_or("").into() };
        p.items.insert(id.to_string(), item);
    }
    if let Some(s) = all(&d, "spine").next() {
        p.rtl = s.attribute("page-progression-direction") == Some("rtl");
        p.ncx = s.attribute("toc").and_then(|t| p.items.get(t)).map(|i| i.href.clone());
        for r in s.children().filter(|n| n.is_element() && local(n) == "itemref") {
            if let Some(i) = r.attribute("idref").and_then(|id| p.items.get(id)) {
                p.spine.push(i.href.clone());
            }
        }
    }
    let is_img = |i: &&Item| i.kind.starts_with("image/") && super::pages::is_image(&i.href);
    p.cover = p
        .items
        .values()
        .find(|i| i.props.split_whitespace().any(|x| x == "cover-image"))
        .filter(is_img)
        .or_else(|| cover_id.as_ref().and_then(|c| p.items.get(c)).filter(is_img))
        .or_else(|| {
            let mut v: Vec<&Item> = p.items.values().filter(is_img).filter(|i| i.href.to_ascii_lowercase().contains("cover")).collect();
            v.sort_by(|a, b| a.href.cmp(&b.href));
            v.into_iter().next()
        })
        .map(|i| i.href.clone());
    Ok(p)
}

/// Title, author, series… without reading the text. Used while scanning folders.
pub fn metadata(path: &Path) -> Result<TextBook> {
    let p = package(&mut open_zip(path)?)?;
    Ok(TextBook { title: p.title, author: p.author, lang: p.lang, series: p.series, volume: p.volume, cover: p.cover, ..Default::default() })
}

/// Some paragraphs from the middle, enough to tell the language.
pub fn sample(path: &Path) -> Result<Vec<Block>> {
    let mut z = open_zip(path)?;
    let p = package(&mut z)?;
    let mut out = vec![];
    let from = (p.spine.len() / 3).min(p.spine.len().saturating_sub(4));
    for name in p.spine.iter().skip(from).take(4) {
        if let Ok(s) = text_of(&mut z, name) {
            out.extend(html::parse(&s, |_| None).blocks);
        }
        if out.len() > 40 {
            break;
        }
    }
    Ok(out)
}

pub fn open(path: &Path) -> Result<TextBook> {
    let mut z = open_zip(path)?;
    // Fonts are often obfuscated, which is listed in the same file; only encrypted text means DRM.
    if let Ok(e) = text_of(&mut z, "META-INF/encryption.xml") {
        if let Ok(d) = xml(&e) {
            if all(&d, "CipherReference").filter_map(|n| n.attribute("URI")).any(|u| u.to_ascii_lowercase().contains("html")) {
                bail!("這本 epub 有 DRM 保護，請用原本購買平台的 app 閱讀");
            }
        }
    }
    let p = package(&mut z)?;
    let mut blocks: Vec<Block> = vec![];
    let mut images: Vec<String> = vec![];
    let mut files: HashMap<String, (usize, HashMap<String, usize>)> = HashMap::new();
    let mut order = vec![];
    let mut total = 0;
    for name in &p.spine {
        let Ok(s) = text_of(&mut z, name) else { continue };
        total += s.len();
        if total > MAX_TOTAL {
            bail!("這本 epub 的文字太大");
        }
        let parsed = html::parse(&s, |src| {
            let (n, _) = resolve(name, src);
            if !super::pages::is_image(&n) {
                return None;
            }
            Some(images.iter().position(|i| *i == n).unwrap_or_else(|| {
                images.push(n);
                images.len() - 1
            }))
        });
        let start = blocks.len();
        blocks.extend(parsed.blocks);
        files.insert(name.clone(), (start, parsed.ids));
        order.push(start);
    }

    // Contents: EPUB 3 nav, else NCX, else headings, else one chapter per file.
    let nav = p.items.values().find(|i| i.props.split_whitespace().any(|x| x == "nav")).map(|i| i.href.clone());
    let mut toc: Vec<(String, String, u8)> = vec![];
    if let Some(n) = nav {
        if let Ok(s) = text_of(&mut z, &n) {
            toc = nav_entries(&s).into_iter().map(|(h, t, l)| (join(resolve(&n, &h)), t, l)).collect();
        }
    }
    if toc.is_empty() {
        let ncx = p.ncx.clone().or_else(|| p.items.values().find(|i| i.kind == "application/x-dtbncx+xml").map(|i| i.href.clone()));
        if let Some(n) = ncx {
            if let Ok(s) = text_of(&mut z, &n) {
                if let Ok(d) = xml(&s) {
                    for np in all(&d, "navPoint") {
                        let child = |name: &str| np.children().find(|c| c.is_element() && local(c) == name);
                        let (Some(l), Some(c)) = (child("navLabel"), child("content").and_then(|c| c.attribute("src"))) else { continue };
                        let level = np.ancestors().filter(|a| a.is_element() && local(a) == "navPoint").count() as u8;
                        toc.push((join(resolve(&n, c)), words(l), level.max(1)));
                    }
                }
            }
        }
    }
    let mut starts: Vec<(usize, String, u8)> = toc
        .into_iter()
        .filter_map(|(target, title, level)| {
            let (file, frag) = target.split_once('#').unwrap_or((&target, ""));
            let (start, ids) = files.get(file)?;
            Some((start + ids.get(frag).copied().unwrap_or(0), title, level))
        })
        .collect();
    if starts.len() < 2 {
        let h = heading_starts(&blocks);
        starts = if h.len() > 1 { h } else { order.into_iter().map(|s| (s, String::new(), 1)).collect() };
    }
    let mut chapters = chapters_from(starts, blocks.len());
    for (i, c) in chapters.iter_mut().enumerate() {
        if c.title.is_empty() {
            let head: String = blocks[c.start..(c.start + 3).min(blocks.len())].iter().map(|b| b.text()).find(|t| !t.is_empty()).unwrap_or_default().chars().take(24).collect();
            c.title = if head.is_empty() { format!("{}", i + 1) } else { head };
        }
    }
    let cover = p.cover.or_else(|| images.first().cloned());
    Ok(TextBook { title: p.title, author: p.author, lang: p.lang, series: p.series, volume: p.volume, vertical: p.rtl, blocks, chapters, images, cover, ..Default::default() })
}

fn join((path, frag): (String, String)) -> String {
    format!("{path}#{frag}")
}

/// `<nav epub:type="toc">`: (href, title, depth).
fn nav_entries(s: &str) -> Vec<(String, String, u8)> {
    let mut out: Vec<(String, String, u8)> = vec![];
    let (mut in_toc, mut depth) = (false, 0u8);
    let mut link: Option<(String, String)> = None;
    for piece in s.split('<').skip(1) {
        let (tag, text) = piece.split_once('>').unwrap_or((piece, ""));
        let name = tag.trim_start_matches('/').split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("").to_ascii_lowercase();
        let close = tag.starts_with('/');
        match name.as_str() {
            "nav" => {
                let ty = html::attr(&tag[3.min(tag.len())..], "epub:type").or_else(|| html::attr(&tag[3.min(tag.len())..], "role")).unwrap_or_default();
                in_toc = !close && (ty.is_empty() || ty.contains("toc"));
                depth = 0;
            }
            "ol" if in_toc => depth = if close { depth.saturating_sub(1) } else { depth.saturating_add(1) },
            "a" if in_toc && !close => link = html::attr(&tag[1..], "href").map(|h| (h, html::entities(text))),
            "a" if in_toc && close => {
                if let Some((h, t)) = link.take() {
                    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    out.push((h, t, depth.max(1)));
                }
            }
            // Text after an inner tag, except furigana.
            n => {
                if let Some((_, t)) = link.as_mut().filter(|_| !(matches!(n, "rt" | "rp") && !close)) {
                    t.push_str(&html::entities(text));
                }
            }
        }
    }
    out
}

/// ComicInfo.xml inside a cbz, written by most comic tools.
pub fn comic_info(path: &Path) -> Option<ComicInfo> {
    let mut z = open_zip(path).ok()?;
    let i = (0..z.len()).find(|&i| z.by_index_raw(i).is_ok_and(|f| f.name().rsplit('/').next() == Some("ComicInfo.xml")))?;
    let mut b = vec![];
    z.by_index(i).ok()?.take(1 << 20).read_to_end(&mut b).ok()?;
    let s = super::text::decode(&b);
    let d = xml(&s).ok()?;
    let get = |n: &'static str| all(&d, n).next().map(words).filter(|t| !t.is_empty());
    Some(ComicInfo {
        series: get("Series"),
        title: get("Title"),
        volume: get("Volume").and_then(|v| v.parse().ok()).filter(|v| *v > 0.0 && *v < 1000.0),
        number: get("Number").and_then(|v| v.parse().ok()),
        author: get("Writer").or_else(|| get("Penciller")),
        year: get("Year").and_then(|v| v.parse().ok()).filter(|y| (1900..2200).contains(y)),
        summary: get("Summary"),
        lang: get("LanguageISO").and_then(|l| names::lang_of(&l)).unwrap_or(""),
        ltr: get("Manga").map(|m| m == "No"),
    })
}

#[derive(Debug, Default)]
pub struct ComicInfo {
    pub series: Option<String>,
    pub title: Option<String>,
    pub volume: Option<f64>,
    pub number: Option<f64>,
    pub author: Option<String>,
    pub year: Option<i64>,
    pub summary: Option<String>,
    pub lang: &'static str,
    /// Some(true): marked as read from left to right.
    pub ltr: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hrefs() {
        assert_eq!(resolve("OEBPS/content.opf", "Text/ch%201.xhtml#a"), ("OEBPS/Text/ch 1.xhtml".into(), "a".into()));
        assert_eq!(resolve("OEBPS/Text/1.xhtml", "../Images/1.jpg").0, "OEBPS/Images/1.jpg");
        assert_eq!(resolve("1.xhtml", "../../../etc/passwd").0, "etc/passwd");
        assert_eq!(resolve("a/1.xhtml", "#x"), ("a/1.xhtml".into(), "x".into()));
    }

    #[test]
    fn nav() {
        let n = nav_entries(
            r##"<nav epub:type="toc"><h1>目次</h1><ol><li><a href="1.xhtml">第一章 <ruby>魔女<rt>まじょ</rt></ruby>の国</a><ol><li><a href="1.xhtml#s">一節 &amp; 二節</a></li></ol></li></ol></nav>
            <nav epub:type="landmarks"><ol><li><a href="c.xhtml">Cover</a></li></ol></nav>"##,
        );
        assert_eq!(n, [("1.xhtml".into(), "第一章 魔女の国".into(), 1), ("1.xhtml#s".into(), "一節 & 二節".into(), 2)]);
    }
}
