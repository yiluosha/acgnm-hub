//! Pages of a comic or illustration: images in a folder, a zip/cbz, or a rar/7z unpacked by the system's tar.
//!
//! Archives are untrusted. Zip entries are read into memory and never written to disk under their own name;
//! only entries that look like images are listed; sizes and counts are capped. See `unpack` for rar/7z.

use super::names::natural_cmp;
use super::stamp;
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

/// Formats the web view can show.
pub const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "jfif", "png", "webp", "gif", "avif", "bmp"];
pub const ZIP_EXTS: &[&str] = &["cbz", "zip"];
/// Need the system's `tar` (bsdtar, part of Windows 10 and later).
pub const TAR_EXTS: &[&str] = &["cbr", "rar", "cb7", "7z", "cbt", "tar"];

const MAX_ENTRIES: usize = 50_000;
/// One decompressed page.
pub const MAX_PAGE: u64 = 128 << 20;
/// Everything unpacked from one rar/7z.
const MAX_UNPACKED: u64 = 6 << 30;
const UNPACK_TIME: Duration = Duration::from_secs(300);
const LOCKED: &str = "這個壓縮檔加了密碼，打不開。請先用解壓縮軟體解開，再打包成沒有密碼的 cbz 或 zip";

pub fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}
pub fn is_image(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    !base.starts_with('.') && base.rsplit_once('.').is_some_and(|(_, e)| IMAGE_EXTS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}
pub fn is_archive(ext: &str) -> bool {
    ZIP_EXTS.contains(&ext) || TAR_EXTS.contains(&ext)
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Page {
    #[serde(skip)]
    pub name: String,
    /// Pixels; 0 when the header couldn't be read.
    pub w: u32,
    pub h: u32,
}

#[derive(Debug)]
enum Source {
    Files(Vec<PathBuf>),
    /// Entry number in the zip per page. The file is opened for each page, so it isn't held open (which
    /// would keep Windows from moving or deleting it).
    Zip(PathBuf, Vec<usize>),
}

#[derive(Debug)]
pub struct Pages {
    pub pages: Vec<Page>,
    source: Source,
    /// Folder in the cache the files were unpacked to.
    unpacked: Option<PathBuf>,
}

impl Pages {
    /// `path`: an archive, a folder of images, or one image (with its siblings if it belongs to a set).
    pub fn open(path: &Path, cache: &Path) -> Result<Self> {
        let e = ext(path);
        let mut unpacked = None;
        let source = if path.is_dir() {
            Source::Files(images_in(path)?)
        } else if ZIP_EXTS.contains(&e.as_str()) {
            let mut z = open_zip(path)?;
            let mut list: Vec<(String, usize)> = vec![];
            for i in 0..z.len() {
                let Ok(f) = z.by_index_raw(i) else { continue };
                let name = f.name().to_string();
                if f.is_file() && is_image(&name) && !name.starts_with("__MACOSX/") {
                    list.push((name, i));
                }
            }
            list.sort_by(|a, b| natural_cmp(&a.0, &b.0));
            Source::Zip(path.to_path_buf(), list.into_iter().map(|x| x.1).collect())
        } else if TAR_EXTS.contains(&e.as_str()) {
            let dir = unpack(path, cache)?;
            let files = walk_images(&dir)?;
            unpacked = Some(dir);
            Source::Files(files)
        } else if is_image(&path.to_string_lossy()) {
            Source::Files(image_set(path))
        } else {
            bail!("不支援的格式：{}", if e.is_empty() { "沒有副檔名" } else { &e });
        };
        let mut book = Pages { pages: vec![], source, unpacked };
        book.measure()?;
        if book.pages.is_empty() {
            bail!("裡面沒有找到圖片");
        }
        Ok(book)
    }

    /// Whether the files are still there; false once an unpacked copy was thrown away. Asking counts as reading:
    /// it makes the copy the last one to go.
    pub fn still_there(&self) -> bool {
        self.unpacked.as_ref().is_none_or(|d| touch(&d.join(".done")))
    }

    /// Page sizes from the image headers, for laying out double pages and long strips before they load.
    fn measure(&mut self) -> Result<()> {
        self.pages = match &self.source {
            Source::Files(f) => f
                .iter()
                .map(|p| {
                    let dim = File::open(p).ok().and_then(|f| dimensions(BufReader::new(f)));
                    page(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), dim)
                })
                .collect(),
            Source::Zip(path, idx) => {
                let mut z = open_zip(path)?;
                let (mut pages, mut failed) = (vec![], vec![]);
                for &i in idx {
                    pages.push(match z.by_index(i) {
                        Ok(f) => {
                            let name = f.name().to_string();
                            let mut head = vec![];
                            // Headers sit at the front, but a JPEG may carry a large EXIF thumbnail before its size.
                            let _ = f.take(256 << 10).read_to_end(&mut head);
                            page(name, dimensions(std::io::Cursor::new(head)))
                        }
                        Err(e) if needs_password(&e) => bail!(LOCKED),
                        Err(e) => {
                            failed.push(e);
                            Page::default()
                        }
                    });
                }
                match failed.pop() {
                    Some(zip::result::ZipError::UnsupportedArchive(_)) if failed.len() + 1 == pages.len() => bail!("這個壓縮檔的壓縮方式不支援。可以先用一般的方式重新打包成 cbz 或 zip"),
                    Some(e) if failed.len() + 1 == pages.len() => bail!("壓縮檔裡的圖片都讀不出來（可能損壞）：{e}"),
                    _ => pages,
                }
            }
        };
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn read(&self, n: usize) -> Result<Vec<u8>> {
        let gone = || anyhow!("沒有第 {} 頁", n + 1);
        match &self.source {
            Source::Files(f) => {
                let p = f.get(n).ok_or_else(gone)?;
                read_capped(File::open(p).with_context(|| "這一頁的檔案讀不到")?)
            }
            Source::Zip(path, idx) => {
                let mut z = open_zip(path)?;
                let f = z.by_index(*idx.get(n).ok_or_else(gone)?)?;
                read_capped(f)
            }
        }
    }
}

fn page(name: String, dim: Option<(u32, u32)>) -> Page {
    let (w, h) = dim.unwrap_or((0, 0));
    Page { name, w, h }
}

pub fn read_capped(r: impl Read) -> Result<Vec<u8>> {
    let mut out = vec![];
    r.take(MAX_PAGE + 1).read_to_end(&mut out)?;
    if out.len() as u64 > MAX_PAGE {
        bail!("檔案太大（超過 {} MB）", MAX_PAGE >> 20);
    }
    Ok(out)
}

pub fn open_zip(path: &Path) -> Result<zip::ZipArchive<BufReader<File>>> {
    let f = File::open(path).map_err(|e| anyhow!("打不開檔案：{e}"))?;
    let z = zip::ZipArchive::new(BufReader::new(f)).map_err(|e| anyhow!("壓縮檔讀不出來（可能損壞或加了密碼）：{e}"))?;
    if z.len() > MAX_ENTRIES {
        bail!("壓縮檔裡的檔案太多（{} 個）", z.len());
    }
    Ok(z)
}

pub fn needs_password(e: &zip::result::ZipError) -> bool {
    matches!(e, zip::result::ZipError::UnsupportedArchive(m) if *m == zip::result::ZipError::PASSWORD_REQUIRED)
}

/// Width and height from an image's header.
pub fn dimensions<R: std::io::BufRead + std::io::Seek>(mut r: R) -> Option<(u32, u32)> {
    if let Ok(d) = image::ImageReader::new(&mut r).with_guessed_format().ok()?.into_dimensions() {
        return Some(d);
    }
    r.rewind().ok()?;
    let mut head = vec![];
    r.take(64 << 10).read_to_end(&mut head).ok()?;
    avif_size(&head)
}

/// The image library here can't read AVIF, but its size stands in plain "ispe" boxes: one for the picture, and
/// perhaps smaller ones for its tiles or thumbnail.
fn avif_size(head: &[u8]) -> Option<(u32, u32)> {
    if head.get(4..8)? != b"ftyp" {
        return None;
    }
    let num = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let size = head.windows(16).filter(|w| w.starts_with(b"ispe")).map(|w| (num(&w[8..]), num(&w[12..]))).max_by_key(|&(w, h)| w as u64 * h as u64)?;
    let turned = head.windows(5).any(|w| w.starts_with(b"irot") && w[4] & 1 == 1);
    Some(if turned { (size.1, size.0) } else { size })
}

/// Images directly in a folder.
pub fn images_in(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| anyhow!("資料夾讀不到：{e}"))?
        .flatten()
        .filter(|e| is_image(&e.file_name().to_string_lossy()) && e.path().is_file())
        .map(|e| e.path())
        .collect();
    v.sort_by(|a, b| natural_cmp(&a.file_name().unwrap_or_default().to_string_lossy(), &b.file_name().unwrap_or_default().to_string_lossy()));
    Ok(v)
}

fn walk_images(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file() && is_image(&e.file_name().to_string_lossy()))
        .map(|e| e.into_path())
        .collect();
    v.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    Ok(v)
}

/// "12345678_p0.jpg" and "12345678_p0_master1200.jpg" are how Pixiv names pictures: (id, page).
pub fn pixiv_name(file_name: &str) -> Option<(u64, u32)> {
    static RE: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(?:.*[^\d])?(\d{6,10})_p(\d{1,3})(?:_[a-z]+\d*)?\.[A-Za-z]+$").unwrap());
    let c = RE.captures(file_name)?;
    Some((c[1].parse().ok()?, c[2].parse().ok()?))
}

/// The pictures that belong to the same Pixiv post as this file, or only the file.
fn image_set(path: &Path) -> Vec<PathBuf> {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some((id, _)) = pixiv_name(&name(path)) else { return vec![path.to_path_buf()] };
    let mut set: Vec<(u32, PathBuf)> = path
        .parent()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| pixiv_name(&e.file_name().to_string_lossy()).filter(|(i, _)| *i == id).map(|(_, n)| (n, e.path())))
        .filter(|(_, p)| is_image(&name(p)))
        .collect();
    set.sort();
    set.dedup_by_key(|x| x.0); // the same page saved in two sizes
    if set.is_empty() { vec![path.to_path_buf()] } else { set.into_iter().map(|x| x.1).collect() }
}

/// The system's bsdtar. On Windows by full path, so a `tar.exe` lying in some other folder is never run.
fn tar_program() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join("tar.exe")
    } else {
        "bsdtar".into()
    }
}

/// Unpack a rar/7z/tar into the cache with the system's bsdtar and return the folder. bsdtar itself refuses
/// `..`, absolute paths and writing through links (no -P), links it creates are never followed here, and
/// the process is stopped when it writes too much or takes too long.
fn unpack(path: &Path, cache: &Path) -> Result<PathBuf> {
    let root = cache.join("unpacked");
    let dir = root.join(format!("{:016x}", stamp(path)));
    let done = dir.join(".done");
    if touch(&done) {
        return Ok(dir);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    // tar on Windows can't open names outside the system's code page (Japanese ones on a Chinese system), so
    // it gets a link with a plain name, and a relative path.
    let src = dir.join(format!("source.{}", ext(path)));
    if std::fs::hard_link(path, &src).is_err() {
        std::fs::copy(path, &src).map_err(|e| anyhow!("檔案讀不到：{e}"))?;
    }
    let mut child = crate::provider::quiet_command(tar_program())
        .arg("-xf")
        .arg(src.file_name().unwrap_or_default())
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| anyhow!("無法使用系統的 tar 解壓縮（{e}）。可以先把檔案轉成 cbz 或 zip"))?;
    // Read to the end even when it is long, or tar would wait for room.
    let messages = child.stderr.take().map(|mut e| {
        std::thread::spawn(move || {
            let mut b = vec![];
            let _ = (&mut e).take(64 << 10).read_to_end(&mut b);
            let _ = std::io::copy(&mut e, &mut std::io::sink());
            String::from_utf8_lossy(&b).into_owned()
        })
    });
    let started = Instant::now();
    let mut next_size_check = Duration::from_millis(500);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s;
        }
        let t = started.elapsed();
        let too_big = t > next_size_check && {
            next_size_check = t + Duration::from_secs(1);
            tree_size(&dir) > MAX_UNPACKED + std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0)
        };
        if too_big || t > UNPACK_TIME {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_dir_all(&dir);
            bail!("{}", if too_big { "解壓縮後太大，已停止" } else { "解壓縮太久，已停止" });
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let _ = std::fs::remove_file(&src);
    // A locked archive may leave empty files under the right names.
    if !status.success() && messages.and_then(|m| m.join().ok()).is_some_and(|m| tar_needs_password(&m)) {
        let _ = std::fs::remove_dir_all(&dir);
        bail!(LOCKED);
    }
    if !status.success() && walk_images(&dir)?.is_empty() {
        let _ = std::fs::remove_dir_all(&dir);
        bail!("這台電腦內建的解壓縮工具打不開這個 {} 檔（可能損壞或格式太新）。可以先轉成 cbz 或 zip", ext(path));
    }
    std::fs::write(&done, b"")?;
    trim_unpacked(&root, &dir);
    Ok(dir)
}

/// bsdtar has no exit code for this, only words, and different ones for each format.
fn tar_needs_password(messages: &str) -> bool {
    let m = messages.to_ascii_lowercase();
    ["encrypt", "crypto codec", "passphrase"].iter().any(|w| m.contains(w))
}

/// Renew the mark of a finished unpacked copy, whose age decides what is thrown away first. False: there is none.
fn touch(done: &Path) -> bool {
    // Writing nothing into an empty file would leave its time as it was on Windows.
    File::options().write(true).open(done).map(|f| f.set_modified(std::time::SystemTime::now())).is_ok()
}

fn tree_size(dir: &Path) -> u64 {
    walkdir::WalkDir::new(dir).into_iter().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

/// Keep the unpacked copies of the few archives read last, as many as `Shelf` keeps open.
fn trim_unpacked(root: &Path, keep: &Path) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p != keep)
        .map(|p| (std::fs::metadata(p.join(".done")).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    dirs.sort();
    while dirs.len() >= super::OPEN_BOOKS {
        let _ = std::fs::remove_dir_all(dirs.remove(0).1);
    }
}

pub fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        _ => "application/octet-stream",
    }
}

/// A JPEG no wider than `width`, or None if this image can't be decoded here (AVIF) and has to be sent as is.
pub fn thumbnail(bytes: &[u8], width: u32) -> Option<Vec<u8>> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(30_000);
    limits.max_image_height = Some(65_000);
    limits.max_alloc = Some(600 << 20);
    r.limits(limits);
    let mut dec = r.into_decoder().ok()?;
    let turn = image::ImageDecoder::orientation(&mut dec).unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec).ok()?;
    img.apply_orientation(turn);
    // Strips: show the top part instead of a thread-thin picture.
    if img.height() > img.width().saturating_mul(3) {
        let h = img.width() * 3 / 2;
        img = img.crop_imm(0, 0, img.width(), h.max(1));
    }
    if img.width() > width {
        let h = (img.height() as u64 * width as u64 / img.width() as u64).max(1) as u32;
        img = img.thumbnail_exact(width, h);
    }
    // Transparent pictures on the dark theme's surface color instead of black.
    let rgb = if img.color().has_alpha() {
        let src = img.to_rgba8();
        let mut out = image::RgbImage::new(src.width(), src.height());
        for (d, s) in out.pixels_mut().zip(src.pixels()) {
            let a = s[3] as u32;
            for i in 0..3 {
                d[i] = ((s[i] as u32 * a + 0xf2 * (255 - a)) / 255) as u8;
            }
        }
        out
    } else {
        img.to_rgb8()
    };
    let mut out = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&rgb).ok()?;
    Some(out)
}
