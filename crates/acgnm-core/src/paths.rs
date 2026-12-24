//! One spelling per file, whatever way it was given: the library knows files by their path.

use std::path::{Path, PathBuf};

/// `\\?\C:\x` → `C:\x` and `\\?\UNC\server\share\x` → `\\server\share\x`: how Windows' `canonicalize` writes
/// paths, and how everything else does. Forms without a plain spelling (`\\?\Volume{…}`) stay as they are.
pub fn plain(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => path.to_string(),
    }
}

/// The real path of a file or folder, in its plain spelling. A drive letter that stands for a network share
/// is kept, because scanning a folder on that drive stores it that way too.
pub fn canonical(path: &Path) -> PathBuf {
    let given = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    // Some virtual drives can't tell the real path.
    let Ok(real) = std::fs::canonicalize(&given) else { return given };
    let plain_real = real.to_str().map(|s| PathBuf::from(plain(s))).unwrap_or_else(|| real.clone());
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let drive = |p: &Path| match p.components().next() {
            Some(Component::Prefix(x)) => match x.kind() {
                Prefix::Disk(d) => Some(d.to_ascii_uppercase()),
                _ => None,
            },
            _ => None,
        };
        if let Some(d) = drive(&given).filter(|d| drive(&plain_real) != Some(*d)) {
            let root = PathBuf::from(format!("{}:\\", d as char));
            if let Some(rest) = std::fs::canonicalize(&root).ok().and_then(|r| real.strip_prefix(r).ok()) {
                return root.join(rest);
            }
        }
    }
    plain_real
}

/// Where a portable copy in `program_dir` keeps its library; None for an installed one.
pub fn portable_data(program_dir: &Path) -> Option<PathBuf> {
    ["portable", "portable.txt"].iter().any(|f| program_dir.join(f).exists()).then(|| program_dir.join("data"))
}

/// Folders in order, each once however it is written.
pub fn unique(dirs: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for d in dirs.into_iter().map(|d| canonical(&d)) {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_paths_become_plain() {
        assert_eq!(plain(r"\\?\C:\Anime\a.mkv"), r"C:\Anime\a.mkv");
        assert_eq!(plain(r"\\?\UNC\nas\anime\a.mkv"), r"\\nas\anime\a.mkv");
        for same in [r"C:\a.mkv", r"\\nas\anime\a.mkv", r"\\?\Volume{1234}\a.mkv", "/home/a.mkv"] {
            assert_eq!(plain(same), same);
        }
    }

    #[test]
    fn canonical_finds_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("Ep 01.mkv");
        std::fs::write(&f, b"x").unwrap();
        let c = canonical(&f);
        assert!(c.exists() && !c.to_string_lossy().starts_with(r"\\?\"), "{c:?}");
        // Outside Windows, `x/..` only resolves when `x` exists.
        std::fs::create_dir(dir.path().join("x")).unwrap();
        assert_eq!(canonical(&dir.path().join("x/../Ep 01.mkv")), c);
        let raw = std::fs::canonicalize(dir.path()).unwrap();
        let missing = dir.path().join("none");
        assert_eq!(unique([dir.path().to_path_buf(), missing.clone(), raw, missing]).len(), 2);
        // The same file through the computer's own share, where that is allowed.
        #[cfg(windows)]
        {
            let s = c.to_string_lossy();
            let unc = PathBuf::from(format!(r"\\localhost\{}${}", &s[..1], &s[2..]));
            if unc.exists() {
                assert_eq!(canonical(&unc).to_string_lossy().to_lowercase(), unc.to_string_lossy().to_lowercase());
            } else {
                eprintln!("no access to {}, skipping", unc.display());
            }
        }
    }
}
