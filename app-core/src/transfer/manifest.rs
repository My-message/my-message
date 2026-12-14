//! The list of files in a transfer: relative path, size and BLAKE3 of each.

use super::path::{PathError, validate_relative};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Most files in one transfer.
pub const MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// `/`-separated path relative to the destination folder.
    pub path: String,
    pub size: u64,
    pub hash: [u8; 32],
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("nothing to send")]
    Empty,
    #[error("too many files (at most {MAX_ENTRIES})")]
    TooMany,
    #[error("invalid file name `{path}`: {reason}")]
    BadName { path: String, reason: PathError },
    #[error("the same file appears twice: {0}")]
    Duplicate(String),
    #[error("`{0}` is both a file and a folder")]
    FileAndFolder(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn total_size(entries: &[ManifestEntry]) -> u64 {
    entries.iter().map(|e| e.size).sum()
}

/// Check every path of a peer's manifest. Returns the components of each.
/// Names are compared case-insensitively, since Windows and macOS file
/// systems usually are.
pub fn validate(entries: &[ManifestEntry]) -> Result<Vec<Vec<String>>, ManifestError> {
    if entries.is_empty() {
        return Err(ManifestError::Empty);
    }
    if entries.len() > MAX_ENTRIES {
        return Err(ManifestError::TooMany);
    }
    let mut files = HashSet::new();
    let mut folders = HashSet::new();
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let parts = validate_relative(&e.path).map_err(|reason| ManifestError::BadName {
            path: e.path.clone(),
            reason,
        })?;
        let lower: Vec<String> = parts.iter().map(|p| p.to_lowercase()).collect();
        if !files.insert(lower.join("/")) {
            return Err(ManifestError::Duplicate(e.path.clone()));
        }
        for i in 1..lower.len() {
            folders.insert(lower[..i].join("/"));
        }
        out.push(parts);
    }
    if let Some(clash) = files.iter().find(|f| folders.contains(*f)) {
        return Err(ManifestError::FileAndFolder(clash.clone()));
    }
    Ok(out)
}

/// BLAKE3 of a whole file.
pub fn hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut h = blake3::Hasher::new();
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(*h.finalize().as_bytes())
}

/// Build the manifest for files and folders the user picked. Folders are
/// walked recursively in name order; symlinks are skipped, never followed.
/// Returns the entries and, for each, the file to read from.
pub fn build(sources: &[PathBuf]) -> Result<(Vec<ManifestEntry>, Vec<PathBuf>), ManifestError> {
    let mut entries = Vec::new();
    let mut files = Vec::new();
    for src in sources {
        let meta = std::fs::symlink_metadata(src)?;
        let name = src
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| ManifestError::BadName {
                path: src.display().to_string(),
                reason: PathError::Empty,
            })?
            .to_owned();
        if meta.is_dir() {
            walk(src, &name, &mut entries, &mut files)?;
        } else if meta.is_file() {
            entries.push(entry(src, name)?);
            files.push(src.clone());
        }
        if entries.len() > MAX_ENTRIES {
            return Err(ManifestError::TooMany);
        }
    }
    // The receiver applies the same rules; fail early here with a clear error.
    validate(&entries)?;
    Ok((entries, files))
}

fn entry(file: &Path, rel: String) -> Result<ManifestEntry, ManifestError> {
    Ok(ManifestEntry {
        size: std::fs::metadata(file)?.len(),
        hash: hash_file(file)?,
        path: rel,
    })
}

fn walk(
    dir: &Path,
    rel: &str,
    entries: &mut Vec<ManifestEntry>,
    files: &mut Vec<PathBuf>,
) -> Result<(), ManifestError> {
    let mut children: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    children.sort_by_key(|c| c.file_name());
    for c in children {
        let ft = c.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        let name = c.file_name().to_string_lossy().into_owned();
        let child_rel = format!("{rel}/{name}");
        if ft.is_dir() {
            walk(&c.path(), &child_rel, entries, files)?;
        } else if ft.is_file() {
            entries.push(entry(&c.path(), child_rel)?);
            files.push(c.path());
            if entries.len() > MAX_ENTRIES {
                return Err(ManifestError::TooMany);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(path: &str) -> ManifestEntry {
        ManifestEntry {
            path: path.into(),
            size: 1,
            hash: [0; 32],
        }
    }

    #[test]
    fn duplicates_and_file_folder_clashes_are_refused() {
        assert!(validate(&[e("a/b.txt"), e("a/c.txt")]).is_ok());
        assert!(matches!(
            validate(&[e("a.txt"), e("A.TXT")]),
            Err(ManifestError::Duplicate(_))
        ));
        assert!(matches!(
            validate(&[e("a"), e("a/b")]),
            Err(ManifestError::FileAndFolder(_))
        ));
        assert!(matches!(validate(&[]), Err(ManifestError::Empty)));
        assert!(matches!(
            validate(&[e("ok"), e("../../startup/evil.exe")]),
            Err(ManifestError::BadName { .. })
        ));
    }

    #[test]
    fn folders_are_walked_in_order_and_symlinks_skipped() {
        let root = std::env::temp_dir().join(format!("mymsg-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let top = root.join("photos");
        std::fs::create_dir_all(top.join("2026/ธันวา")).unwrap();
        std::fs::write(top.join("b.txt"), b"bb").unwrap();
        std::fs::write(top.join("a.txt"), b"a").unwrap();
        std::fs::write(top.join("2026/ธันวา/x.jpg"), b"xxx").unwrap();
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink("/etc/passwd", top.join("link"));

        let (entries, files) = build(std::slice::from_ref(&top)).unwrap();
        let paths: Vec<_> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            ["photos/2026/ธันวา/x.jpg", "photos/a.txt", "photos/b.txt"]
        );
        assert_eq!(files.len(), 3);
        assert_eq!(entries[2].size, 2);
        assert_eq!(entries[2].hash, *blake3::hash(b"bb").as_bytes());
        let _ = std::fs::remove_dir_all(&root);
    }
}
