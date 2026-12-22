//! Reads what is inside a video file (tracks, chapters) and pulls out text subtitles, without decoding
//! anything. Used by LAN sharing: a browser shows no embedded subtitles and can't say why a file won't play.
//! Matroska/WebM is read in full detail, MP4 only as far as its codecs.

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    /// "video" | "audio" | "subtitle"
    pub kind: String,
    /// Codec string as browsers understand it ("avc1.640028", "mp4a.40.2"), or a plain name if there is none.
    pub codec: String,
    /// For people: "H.264 10-bit", "DTS".
    pub label: String,
    pub lang: String,
    pub title: String,
    pub default: bool,
    pub width: u64,
    pub height: u64,
    pub channels: u64,
    #[serde(skip)]
    number: u64,
    #[serde(skip)]
    private: Vec<u8>,
    #[serde(skip)]
    unpack: Unpack,
}

#[derive(Debug, Clone, Default, PartialEq)]
enum Unpack {
    #[default]
    No,
    Zlib,
    Prefix(Vec<u8>),
    Unknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Chapter {
    pub time: f64,
    pub title: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    /// "matroska" | "mp4" | "" (not looked into)
    pub container: String,
    pub duration: Option<f64>,
    pub tracks: Vec<Track>,
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Subtitle {
    pub lang: String,
    pub title: String,
    pub default: bool,
    /// "ass" | "srt" | "vtt"
    pub format: String,
    pub text: String,
}

pub fn probe(path: &Path) -> Result<MediaInfo> {
    let mut f = BufReader::new(File::open(path)?);
    let mut head = [0u8; 12];
    let n = read_up_to(&mut f, &mut head)?;
    f.seek(SeekFrom::Start(0))?;
    if n >= 4 && head[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        Ok(Mkv::open(f)?.info)
    } else if n >= 8 && &head[4..8] == b"ftyp" {
        mp4(f)
    } else {
        Ok(MediaInfo::default())
    }
}

/// Every text subtitle of a video: tracks inside it, then files next to it ("name.ass", "name.tc.srt").
pub fn subtitles(path: &Path) -> Result<Vec<Subtitle>> {
    let mut out = sidecars(path);
    let mut f = BufReader::with_capacity(256 * 1024, File::open(path)?);
    let mut head = [0u8; 4];
    if read_up_to(&mut f, &mut head)? == 4 && head == [0x1A, 0x45, 0xDF, 0xA3] {
        f.seek(SeekFrom::Start(0))?;
        let mut inner = Mkv::open(f)?.subtitles()?;
        inner.append(&mut out);
        out = inner;
    }
    Ok(out)
}

fn read_up_to(r: &mut impl Read, buf: &mut [u8]) -> Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

// ───────────────────────── subtitle files next to the video ─────────────────────────

fn sidecars(path: &Path) -> Vec<Subtitle> {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem().map(|s| s.to_string_lossy().to_string())) else { return vec![] };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    files.sort();
    let mut out = vec![];
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let Some(rest) = name.strip_prefix(&stem).and_then(|r| r.strip_prefix('.')) else { continue };
        let (tag, ext) = rest.rsplit_once('.').unwrap_or(("", rest));
        let format = match ext.to_ascii_lowercase().as_str() {
            "ass" | "ssa" => "ass",
            "srt" => "srt",
            "vtt" => "vtt",
            _ => continue,
        };
        let small = f.metadata().map(|m| m.is_file() && m.len() < 32 << 20).unwrap_or(false);
        if let Some(bytes) = small.then(|| std::fs::read(&f).ok()).flatten() {
            out.push(Subtitle { lang: tag.into(), title: "字幕檔".into(), default: false, format: format.into(), text: decode_text(&bytes) });
        }
    }
    out
}

/// UTF-8, UTF-16 with BOM, or the encodings older Chinese subtitles come in.
fn decode_text(b: &[u8]) -> String {
    if let Some((enc, skip)) = encoding_rs::Encoding::for_bom(b) {
        return enc.decode_without_bom_handling(&b[skip..]).0.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    for enc in [encoding_rs::BIG5, encoding_rs::GB18030, encoding_rs::SHIFT_JIS] {
        let (s, bad) = enc.decode_without_bom_handling(b);
        if !bad {
            return s.into_owned();
        }
    }
    String::from_utf8_lossy(b).into_owned()
}

// ───────────────────────── Matroska ─────────────────────────

/// Larger header elements than this are skipped (cover art, fonts, broken files).
const MAX_ELEMENT: u64 = 8 << 20;
/// Text read out of one file at most.
const MAX_SUBS: usize = 32 << 20;

struct Mkv {
    r: BufReader<File>,
    pos: u64,
    len: u64,
    info: MediaInfo,
    /// Nanoseconds per timestamp unit.
    scale: u64,
    /// Size of the first cluster; the reader stands at its first byte.
    first_cluster: Option<Option<u64>>,
}

fn broken() -> anyhow::Error {
    anyhow!("影片檔的結構不完整")
}

/// EBML variable-length number at the start of `b`: (value, bytes used). All ones = unknown size.
fn vint(b: &[u8], keep_marker: bool) -> Option<(u64, usize)> {
    let first = *b.first()?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || b.len() < len {
        return None;
    }
    let mut v = if keep_marker { first as u64 } else { first as u64 & ((1u64 << (8 - len)) - 1) };
    for x in &b[1..len] {
        v = v << 8 | *x as u64;
    }
    Some((v, len))
}

/// Child elements of an element held in memory.
struct Children<'a>(&'a [u8]);

impl<'a> Iterator for Children<'a> {
    type Item = (u32, &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        let (id, a) = vint(self.0, true)?;
        let (size, b) = vint(&self.0[a..], false)?;
        let start = a + b;
        let end = start.checked_add(usize::try_from(size).ok()?)?;
        let body = self.0.get(start..end)?;
        self.0 = &self.0[end..];
        Some((u32::try_from(id).ok()?, body))
    }
}

fn uint(b: &[u8]) -> u64 {
    b.iter().take(8).fold(0, |v, x| v << 8 | *x as u64)
}
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_end_matches('\0').to_string()
}

impl Mkv {
    fn open(mut r: BufReader<File>) -> Result<Self> {
        let len = r.get_ref().metadata()?.len();
        r.seek(SeekFrom::Start(0))?;
        let mut m = Mkv { r, pos: 0, len, info: MediaInfo { container: "matroska".into(), ..Default::default() }, scale: 1_000_000, first_cluster: None };
        loop {
            match m.header()? {
                Some((0x18538067, _)) => break, // Segment: go inside
                Some((_, Some(size))) => m.skip(size)?,
                _ => bail!(broken()),
            }
        }
        let mut raw_duration = None;
        while let Some((id, size)) = m.header()? {
            if id == 0x1F43B675 {
                m.first_cluster = Some(size);
                break;
            }
            let size = size.ok_or_else(broken)?;
            match id {
                0x1549A966 | 0x1654AE6B | 0x1043A770 if size <= MAX_ELEMENT => {
                    let body = m.read(size as usize)?;
                    match id {
                        0x1549A966 => {
                            for (id, b) in Children(&body) {
                                match (id, b.len()) {
                                    (0x2AD7B1, _) => m.scale = uint(b).max(1),
                                    (0x4489, 4) => raw_duration = Some(f32::from_be_bytes(b.try_into()?) as f64),
                                    (0x4489, 8) => raw_duration = Some(f64::from_be_bytes(b.try_into()?)),
                                    _ => {}
                                }
                            }
                        }
                        0x1654AE6B => m.info.tracks = Children(&body).filter(|(id, _)| *id == 0xAE).filter_map(|(_, b)| mkv_track(b)).take(200).collect(),
                        _ => m.info.chapters = mkv_chapters(&body),
                    }
                }
                _ => m.skip(size)?,
            }
        }
        m.info.duration = raw_duration.map(|d| d * m.scale as f64 / 1e9).filter(|d| d.is_finite() && *d > 0.0);
        Ok(m)
    }

    /// Next element header: (id, size); size None = unknown. None at the end of the file.
    fn header(&mut self) -> Result<Option<(u32, Option<u64>)>> {
        let mut b = [0u8; 12];
        if self.pos >= self.len || read_up_to(&mut self.r, &mut b[..1])? == 0 {
            return Ok(None);
        }
        let n = b[0].leading_zeros() as usize + 1;
        if n > 4 {
            bail!(broken());
        }
        self.r.read_exact(&mut b[1..=n])?;
        let id = vint(&b[..n], true).ok_or_else(broken)?.0 as u32;
        let k = b[n].leading_zeros() as usize + 1;
        if k > 8 {
            bail!(broken());
        }
        self.r.read_exact(&mut b[n + 1..n + k])?;
        let size = vint(&b[n..n + k], false).ok_or_else(broken)?.0;
        self.pos += (n + k) as u64;
        Ok(Some((id, (size != (1u64 << (7 * k)) - 1).then_some(size))))
    }

    fn read(&mut self, n: usize) -> Result<Vec<u8>> {
        if n as u64 > self.len.saturating_sub(self.pos) {
            bail!(broken());
        }
        let mut v = vec![0; n];
        self.r.read_exact(&mut v)?;
        self.pos += n as u64;
        Ok(v)
    }

    fn skip(&mut self, n: u64) -> Result<()> {
        let n = n.min(self.len.saturating_sub(self.pos));
        self.r.seek_relative(n as i64)?;
        self.pos += n;
        Ok(())
    }

    /// Walks all blocks, reading only those of text subtitle tracks and jumping over audio and video.
    fn subtitles(mut self) -> Result<Vec<Subtitle>> {
        struct Out {
            track: Track,
            format: &'static str,
            lines: Vec<(u64, u64, String)>,
        }
        let mut outs: Vec<Out> = self
            .info
            .tracks
            .iter()
            .filter(|t| t.kind == "subtitle" && t.unpack != Unpack::Unknown)
            .filter_map(|t| {
                let format = match t.codec.as_str() {
                    "ass" | "ssa" => "ass",
                    "srt" => "srt",
                    "vtt" => "vtt",
                    _ => return None,
                };
                Some(Out { track: t.clone(), format, lines: vec![] })
            })
            .collect();
        let Some(first) = self.first_cluster.filter(|_| !outs.is_empty()) else { return Ok(vec![]) };
        let mut total = 0usize;
        let mut cluster = Some(first);
        let mut time = 0u64;
        loop {
            // Inside a cluster of known size, or until something that isn't cluster content.
            let end = match cluster.take() {
                Some(size) => size.map(|s| self.pos + s).unwrap_or(u64::MAX),
                None => u64::MAX,
            };
            let mut at_end = false;
            while self.pos < end {
                let Some((id, size)) = self.header()? else {
                    at_end = true;
                    break;
                };
                match (id, size) {
                    (0x1F43B675, s) => {
                        cluster = Some(s);
                        break;
                    }
                    (0xE7, Some(s)) if s <= 8 => time = uint(&self.read(s as usize)?),
                    (0xA0, Some(s)) if s <= MAX_ELEMENT => {
                        // BlockGroup. Subtitle groups are small; peek at the track number before reading a big one.
                        let body = self.read(s as usize)?;
                        let (mut block, mut dur) = (None, None);
                        for (id, b) in Children(&body) {
                            match id {
                                0xA1 => block = Some(b),
                                0x9B => dur = Some(uint(b)),
                                _ => {}
                            }
                        }
                        let Some((block, (track, n))) = block.and_then(|b| vint(b, false).map(|v| (b, v))) else { continue };
                        let Some(o) = outs.iter_mut().find(|o| o.track.number == track) else { continue };
                        let Some(rel) = block.get(n..n + 2) else { continue };
                        let start = time.saturating_add_signed(i16::from_be_bytes([rel[0], rel[1]]) as i64);
                        let Some(data) = block.get(n + 3..).and_then(|d| o.track.unpack.run(d)) else { continue };
                        total += data.len();
                        if total > MAX_SUBS {
                            bail!("字幕太大");
                        }
                        let ms = |t: u64| (t as u128 * self.scale as u128 / 1_000_000) as u64;
                        o.lines.push((ms(start), ms(start + dur.unwrap_or(3_000_000_000 / self.scale)), text(&data)));
                    }
                    (_, Some(s)) => self.skip(s)?,
                    (_, None) => bail!(broken()),
                }
            }
            if at_end {
                break;
            }
            if cluster.is_none() {
                match self.header()? {
                    Some((0x1F43B675, s)) => cluster = Some(s),
                    Some((_, Some(s))) => {
                        self.skip(s)?;
                        // Not a cluster (cues, tags…): look at the next element.
                        cluster = Some(Some(0));
                    }
                    _ => break,
                }
            }
        }
        Ok(outs
            .into_iter()
            .filter(|o| !o.lines.is_empty())
            .map(|mut o| {
                o.lines.sort_by_key(|l| l.0);
                let text = match o.format {
                    "ass" => ass_text(&String::from_utf8_lossy(&o.track.private), &o.lines),
                    _ => o.lines.iter().enumerate().map(|(i, (s, e, t))| format!("{}\n{} --> {}\n{}\n\n", i + 1, srt_time(*s), srt_time(*e), t.trim())).collect(),
                };
                let format = if o.format == "ass" { "ass" } else { "srt" };
                Subtitle { lang: o.track.lang, title: o.track.title, default: o.track.default, format: format.into(), text }
            })
            .collect())
    }
}

impl Unpack {
    fn run(&self, d: &[u8]) -> Option<Vec<u8>> {
        match self {
            Unpack::No => Some(d.to_vec()),
            Unpack::Zlib => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(d, 1 << 20).ok(),
            Unpack::Prefix(p) => Some([p.as_slice(), d].concat()),
            Unpack::Unknown => None,
        }
    }
}

/// A whole .ass file again: the header kept in the track, then one Dialogue line per block.
/// Blocks hold "ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text".
fn ass_text(header: &str, lines: &[(u64, u64, String)]) -> String {
    let t = |ms: u64| format!("{}:{:02}:{:02}.{:02}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms / 10 % 100);
    let mut out = header.trim_end_matches(['\0', '\n', '\r']).to_string();
    if !out.contains("[Events]") {
        out += "\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";
    }
    out.push('\n');
    for (s, e, l) in lines {
        let mut p = l.splitn(3, ',');
        if let (Some(_), Some(layer), Some(rest)) = (p.next(), p.next(), p.next()) {
            out += &format!("Dialogue: {layer},{},{},{}\n", t(*s), t(*e), rest.replace(['\n', '\r'], ""));
        }
    }
    out
}

fn srt_time(ms: u64) -> String {
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

fn mkv_track(b: &[u8]) -> Option<Track> {
    let mut t = Track { default: true, ..Default::default() };
    let (mut id, mut bits) = (String::new(), 0);
    let mut bcp47 = None;
    for (el, b) in Children(b) {
        match el {
            0xD7 => t.number = uint(b),
            0x83 => {
                t.kind = match uint(b) {
                    1 => "video",
                    2 => "audio",
                    17 => "subtitle",
                    _ => return None,
                }
                .into()
            }
            0x86 => id = text(b),
            0x63A2 => t.private = b.to_vec(),
            0x22B59C => t.lang = text(b),
            0x22B59D => bcp47 = Some(text(b)),
            0x536E => t.title = text(b),
            0x88 => t.default = uint(b) != 0,
            0xE1 => t.channels = Children(b).find(|(i, _)| *i == 0x9F).map(|(_, b)| uint(b)).unwrap_or(1),
            0xE0 => {
                for (i, b) in Children(b) {
                    match i {
                        0xB0 => t.width = uint(b),
                        0xBA => t.height = uint(b),
                        0x55B0 => bits = Children(b).find(|(i, _)| *i == 0x55B2).map(|(_, b)| uint(b)).unwrap_or(0),
                        _ => {}
                    }
                }
            }
            0x6D80 => t.unpack = mkv_unpack(b),
            _ => {}
        }
    }
    t.lang = bcp47.unwrap_or(t.lang);
    let p = std::mem::take(&mut t.private);
    let (codec, label): (String, String) = match id.as_str() {
        "V_MPEG4/ISO/AVC" => avc(&p),
        "V_MPEGH/ISO/HEVC" => hevc(&p),
        "V_AV1" => av1(&p),
        "V_VP9" if bits > 8 => ("vp09.02.40.10".into(), "VP9 10-bit".into()),
        "V_VP9" => ("vp9".into(), "VP9".into()),
        "V_VP8" => ("vp8".into(), "VP8".into()),
        s if s.starts_with("A_AAC") => ("mp4a.40.2".into(), "AAC".into()),
        "A_OPUS" => ("opus".into(), "Opus".into()),
        "A_VORBIS" => ("vorbis".into(), "Vorbis".into()),
        "A_FLAC" => ("flac".into(), "FLAC".into()),
        "A_MPEG/L3" => ("mp3".into(), "MP3".into()),
        s if s.starts_with("A_AC3") => ("ac-3".into(), "AC-3".into()),
        "A_EAC3" => ("ec-3".into(), "E-AC-3".into()),
        s if s.starts_with("A_DTS") => ("dts".into(), "DTS".into()),
        "A_TRUEHD" => ("truehd".into(), "TrueHD".into()),
        "S_TEXT/ASS" | "S_ASS" => ("ass".into(), "ASS".into()),
        "S_TEXT/SSA" | "S_SSA" => ("ssa".into(), "SSA".into()),
        "S_TEXT/UTF8" | "S_TEXT/ASCII" => ("srt".into(), "SRT".into()),
        "S_TEXT/WEBVTT" => ("vtt".into(), "WebVTT".into()),
        "S_HDMV/PGS" => ("pgs".into(), "PGS（圖形字幕）".into()),
        "S_VOBSUB" => ("vobsub".into(), "VobSub（圖形字幕）".into()),
        other => (other.to_ascii_lowercase(), other.trim_start_matches(['V', 'A', 'S']).trim_start_matches('_').to_string()),
    };
    if t.kind == "subtitle" {
        t.private = p;
    }
    t.codec = codec;
    t.label = label;
    (!t.kind.is_empty()).then_some(t)
}

fn mkv_unpack(b: &[u8]) -> Unpack {
    let mut out = Unpack::No;
    for (i, (_, enc)) in Children(b).filter(|(i, _)| *i == 0x6240).enumerate() {
        let compression = Children(enc).find(|(i, _)| *i == 0x5034).map(|(_, b)| b);
        let get = |id: u32| compression.and_then(|c| Children(c).find(|(i, _)| *i == id).map(|(_, b)| b));
        out = match (i, compression, get(0x4254).map(uint).unwrap_or(0)) {
            (0, Some(_), 0) => Unpack::Zlib,
            (0, Some(_), 3) => Unpack::Prefix(get(0x4255).unwrap_or(&[]).to_vec()),
            _ => return Unpack::Unknown, // encrypted, or several layers
        };
    }
    out
}

fn mkv_chapters(b: &[u8]) -> Vec<Chapter> {
    let Some((_, edition)) = Children(b).find(|(id, _)| *id == 0x45B9) else { return vec![] };
    let mut out: Vec<Chapter> = Children(edition)
        .filter(|(id, _)| *id == 0xB6)
        .filter_map(|(_, atom)| {
            let mut c = Chapter::default();
            for (id, b) in Children(atom) {
                match id {
                    0x91 => c.time = uint(b) as f64 / 1e9,
                    0x98 if uint(b) == 1 => return None, // hidden
                    0x80 if c.title.is_empty() => c.title = Children(b).find(|(i, _)| *i == 0x85).map(|(_, b)| text(b)).unwrap_or_default(),
                    _ => {}
                }
            }
            Some(c)
        })
        .take(500)
        .collect();
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out
}

// ───────────────────────── codec details ─────────────────────────

fn avc(p: &[u8]) -> (String, String) {
    match p.get(1..4) {
        Some([profile, compat, level]) => {
            let label = match profile {
                110 => "H.264 10-bit",
                122 | 244 => "H.264 4:2:2 / 4:4:4",
                _ => "H.264",
            };
            (format!("avc1.{profile:02X}{compat:02X}{level:02X}"), label.into())
        }
        _ => ("avc1.640028".into(), "H.264".into()),
    }
}

fn hevc(p: &[u8]) -> (String, String) {
    let Some(b) = p.get(1..13) else { return ("hvc1.1.6.L120.B0".into(), "H.265 / HEVC".into()) };
    let profile = b[0] & 0x1F;
    let compat = u32::from_be_bytes([b[1], b[2], b[3], b[4]]).reverse_bits();
    let tier = if b[0] & 0x20 != 0 { 'H' } else { 'L' };
    let label = match profile {
        1 | 3 => "H.265 / HEVC",
        2 => "H.265 / HEVC 10-bit",
        _ => "H.265 / HEVC（特殊 profile）",
    };
    (format!("hvc1.{profile}.{compat:X}.{tier}{}.B0", b[11]), label.into())
}

fn av1(p: &[u8]) -> (String, String) {
    let Some([a, b]) = p.get(1..3) else { return ("av01.0.08M.08".into(), "AV1".into()) };
    let bits = if b & 0x40 != 0 { 10 } else { 8 };
    let tier = if b & 0x80 != 0 { 'H' } else { 'M' };
    (format!("av01.{}.{:02}{tier}.{bits:02}", a >> 5, a & 0x1F), if bits > 8 { "AV1 10-bit" } else { "AV1" }.into())
}

// ───────────────────────── MP4 ─────────────────────────

fn mp4(mut r: BufReader<File>) -> Result<MediaInfo> {
    let len = r.get_ref().metadata()?.len();
    let mut info = MediaInfo { container: "mp4".into(), ..Default::default() };
    let mut pos = 0u64;
    while pos + 8 <= len {
        r.seek(SeekFrom::Start(pos))?;
        let mut h = [0u8; 16];
        let n = read_up_to(&mut r, &mut h)?;
        if n < 8 {
            break;
        }
        let (size, head) = match u32::from_be_bytes(h[..4].try_into()?) {
            0 => (len - pos, 8),
            1 if n == 16 => (u64::from_be_bytes(h[8..].try_into()?), 16),
            s => (s as u64, 8),
        };
        if size < head {
            break;
        }
        if &h[4..8] == b"moov" {
            let body = size - head;
            if body > 64 << 20 || body > len - pos - head {
                bail!(broken());
            }
            r.seek(SeekFrom::Start(pos + head))?;
            let mut moov = vec![0; body as usize];
            r.read_exact(&mut moov)?;
            for (name, b) in Boxes(&moov) {
                match name {
                    b"mvhd" => info.duration = mp4_duration(b),
                    b"trak" => info.tracks.extend(mp4_track(b)),
                    _ => {}
                }
            }
            break;
        }
        pos = pos.checked_add(size).ok_or_else(broken)?;
    }
    Ok(info)
}

struct Boxes<'a>(&'a [u8]);

impl<'a> Iterator for Boxes<'a> {
    type Item = (&'a [u8; 4], &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        let size = u32::from_be_bytes(self.0.get(..4)?.try_into().ok()?) as usize;
        let name = self.0.get(4..8)?.try_into().ok()?;
        let size = if size == 0 { self.0.len() } else { size };
        let body = self.0.get(8..size)?;
        self.0 = &self.0[size..];
        Some((name, body))
    }
}

fn child<'a>(b: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    Boxes(b).find(|(n, _)| *n == name).map(|(_, b)| b)
}

fn mp4_duration(b: &[u8]) -> Option<f64> {
    let be32 = |i: usize| b.get(i..i + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap()) as f64);
    let (scale, dur) = if *b.first()? == 1 { (be32(20)?, be32(24)? * 4294967296.0 + be32(28)?) } else { (be32(12)?, be32(16)?) };
    (scale > 0.0 && dur > 0.0).then(|| dur / scale)
}

fn mp4_track(trak: &[u8]) -> Option<Track> {
    let mdia = child(trak, b"mdia")?;
    let kind = match child(mdia, b"hdlr")?.get(8..12)? {
        b"vide" => "video",
        b"soun" => "audio",
        _ => return None,
    };
    let stsd = child(child(child(mdia, b"minf")?, b"stbl")?, b"stsd")?;
    let (fourcc, entry) = Boxes(stsd.get(8..)?).next()?;
    let mut t = Track { kind: kind.into(), default: true, ..Default::default() };
    // Sample entries have fixed fields before their boxes.
    let boxes = entry.get(if kind == "video" { 78 } else { 28 }..).unwrap_or(&[]);
    if kind == "video" {
        let be16 = |i: usize| entry.get(i..i + 2).map(|x| u16::from_be_bytes([x[0], x[1]]) as u64).unwrap_or(0);
        t.width = be16(24);
        t.height = be16(26);
    }
    let conf = |n: &[u8; 4]| child(boxes, n).unwrap_or(&[]).to_vec();
    let (codec, label): (String, String) = match fourcc {
        b"avc1" | b"avc3" => avc(&conf(b"avcC")),
        b"hvc1" | b"hev1" => hevc(&conf(b"hvcC")),
        b"av01" => av1(&conf(b"av1C")),
        b"vp09" => ("vp9".into(), "VP9".into()),
        b"mp4a" => ("mp4a.40.2".into(), "AAC".into()),
        b"Opus" => ("opus".into(), "Opus".into()),
        b"fLaC" => ("flac".into(), "FLAC".into()),
        b"ac-3" => ("ac-3".into(), "AC-3".into()),
        b"ec-3" => ("ec-3".into(), "E-AC-3".into()),
        other => (text(other).trim().to_ascii_lowercase(), text(other)),
    };
    t.codec = codec;
    t.label = label;
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
    }

    #[test]
    fn matroska_tracks_chapters_and_subtitles() {
        let i = probe(&data("sample.mkv")).unwrap();
        assert_eq!(i.container, "matroska");
        assert!((i.duration.unwrap() - 4.0).abs() < 0.2);
        let kinds: Vec<_> = i.tracks.iter().map(|t| (t.kind.as_str(), t.label.as_str(), t.lang.as_str())).collect();
        assert_eq!(kinds, [("video", "H.264", "ja"), ("audio", "Opus", "ja"), ("subtitle", "ASS", "zh"), ("subtitle", "SRT", "en")]);
        assert!(i.tracks[0].codec.starts_with("avc1."));
        assert_eq!((i.tracks[0].width, i.tracks[0].height), (64, 36));
        assert_eq!(i.chapters, [Chapter { time: 0.0, title: "Opening".into() }, Chapter { time: 2.0, title: "本篇".into() }]);

        let s = subtitles(&data("sample.mkv")).unwrap();
        assert_eq!(s.len(), 3);
        // Compressed inside the file (mkvmerge's default for text), whole again here.
        assert!(s[0].text.contains("[V4+ Styles]"));
        assert!(s[0].text.contains("Dialogue: 0,0:00:00.50,0:00:02.00,Default,,0,0,0,,{\\an8}你好，芙莉蓮"), "{}", s[0].text);
        assert_eq!(s[1].format, "srt");
        assert!(s[1].text.contains("00:00:01,000 --> 00:00:03,000\nHello"));
        // sample.tc.srt next to it, in Big5.
        assert_eq!((s[2].lang.as_str(), s[2].text.contains("繁體字幕")), ("tc", true));
    }

    #[test]
    fn ten_bit_and_mp4() {
        assert_eq!(avc(&[1, 110, 0, 40]).1, "H.264 10-bit");
        assert_eq!(probe(&data("hevc10.mkv")).unwrap().tracks[0].label, "H.265 / HEVC 10-bit");
        assert!(probe(&data("hevc10.mkv")).unwrap().tracks[0].codec.starts_with("hvc1.2.4.L"));
        let i = probe(&data("sample.mp4")).unwrap();
        assert_eq!(i.tracks.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["H.264", "AAC"]);
        assert!((i.duration.unwrap() - 1.0).abs() < 0.2);
    }

    #[test]
    fn damaged_files_never_panic() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("x.mkv");
        for name in ["sample.mkv", "sample.mp4"] {
            let good = std::fs::read(data(name)).unwrap();
            for cut in (0..good.len()).step_by(good.len() / 60 + 1) {
                std::fs::write(&f, &good[..cut]).unwrap();
                let _ = (probe(&f), subtitles(&f));
                let mut bad = good.clone();
                for i in 0..8 {
                    let at = (cut * 31 + i * 977) % bad.len();
                    bad[at] = bad[at].wrapping_mul(7).wrapping_add(0xF3);
                }
                std::fs::write(&f, &bad).unwrap();
                let _ = (probe(&f), subtitles(&f));
            }
        }
    }
}
