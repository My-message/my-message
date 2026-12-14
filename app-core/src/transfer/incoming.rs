//! Writing a transfer we accepted: data goes to `.part` files in a staging
//! folder inside the destination, and each file is moved into place only
//! once its BLAKE3 matches the offer.
//!
//! Nothing touches the disk until the first chunk (or resume) after the
//! user accepted. The `.part` files are also what a resume restarts from.

use super::manifest::{ManifestEntry, ManifestError, hash_file, validate};
use super::path::{PathError, safe_join};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Size of one data chunk.
pub const CHUNK_SIZE: usize = 1 << 20;
/// Folder (inside the destination) holding unfinished files.
pub const STAGING_DIR: &str = ".my-message-incoming";

#[derive(Debug, thiserror::Error)]
pub enum IncomingError {
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error(transparent)]
    Path(#[from] PathError),
    #[error("data arrived out of order")]
    OutOfOrder,
    #[error("more data than the offer said")]
    TooMuch,
    #[error("file is incomplete")]
    Incomplete,
    #[error("file does not match its hash")]
    HashMismatch,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug)]
pub struct Incoming {
    root: PathBuf,
    staging: PathBuf,
    entries: Vec<ManifestEntry>,
    /// Final components of each entry, after renaming clashing top names.
    parts: Vec<Vec<String>>,
    done: Vec<bool>,
}

impl Incoming {
    /// Prepare to receive `entries` into `root`. Validates every name and
    /// picks a free name for each top-level file or folder that already
    /// exists (`report (1).pdf`). Reads the disk, writes nothing.
    pub fn new(
        root: &Path,
        id_hex: &str,
        entries: Vec<ManifestEntry>,
    ) -> Result<Self, IncomingError> {
        let mut parts = validate(&entries)?;
        let mut renamed: Vec<(String, String)> = Vec::new();
        for p in &mut parts {
            let top = p[0].clone();
            let new_top = match renamed.iter().find(|(from, _)| *from == top) {
                Some((_, to)) => to.clone(),
                None => {
                    let to = free_name(root, &top);
                    renamed.push((top, to.clone()));
                    to
                }
            };
            p[0] = new_top;
        }
        let done = vec![false; entries.len()];
        Ok(Self {
            root: root.to_path_buf(),
            staging: root.join(STAGING_DIR).join(id_hex),
            entries,
            parts,
            done,
        })
    }

    pub fn entries(&self) -> &[ManifestEntry] {
        &self.entries
    }

    fn part_path(&self, entry: usize) -> PathBuf {
        self.staging.join(format!("{entry}.part"))
    }

    fn part_len(&self, entry: usize) -> u64 {
        std::fs::metadata(self.part_path(entry)).map_or(0, |m| m.len())
    }

    /// Where the sender should (re)start: the first unfinished file, at the
    /// last whole chunk already on disk. A torn last chunk is cut off.
    pub fn resume_point(&mut self) -> Result<(u32, u64), IncomingError> {
        let Some(entry) = self.done.iter().position(|d| !d) else {
            return Ok((self.entries.len() as u32, 0));
        };
        let have = self.part_len(entry).min(self.entries[entry].size);
        let offset = have - have % CHUNK_SIZE as u64;
        if have != offset {
            OpenOptions::new()
                .write(true)
                .open(self.part_path(entry))?
                .set_len(offset)?;
        }
        Ok((entry as u32, offset))
    }

    /// Bytes safely received so far.
    pub fn received(&self) -> u64 {
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                if self.done[i] {
                    e.size
                } else {
                    self.part_len(i).min(e.size)
                }
            })
            .sum()
    }

    /// Append a chunk. It must continue exactly where the file ends.
    pub fn write(&mut self, entry: u32, offset: u64, data: &[u8]) -> Result<(), IncomingError> {
        let i = entry as usize;
        if i >= self.entries.len() || self.done[i] || self.done[..i].contains(&false) {
            return Err(IncomingError::OutOfOrder);
        }
        if offset != self.part_len(i) {
            return Err(IncomingError::OutOfOrder);
        }
        if offset + data.len() as u64 > self.entries[i].size {
            return Err(IncomingError::TooMuch);
        }
        std::fs::create_dir_all(&self.staging)?;
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.part_path(i))?;
        f.write_all(data)?;
        Ok(())
    }

    /// The sender says file `entry` is complete: check its size and hash,
    /// then move it into place. On a hash mismatch the `.part` is deleted.
    pub fn finish_entry(&mut self, entry: u32) -> Result<PathBuf, IncomingError> {
        let i = entry as usize;
        if i >= self.entries.len() || self.done[i] {
            return Err(IncomingError::OutOfOrder);
        }
        let part = self.part_path(i);
        if self.entries[i].size == 0 && !part.exists() {
            std::fs::create_dir_all(&self.staging)?;
            std::fs::write(&part, b"")?;
        }
        if self.part_len(i) != self.entries[i].size {
            return Err(IncomingError::Incomplete);
        }
        if hash_file(&part)? != self.entries[i].hash {
            let _ = std::fs::remove_file(&part);
            return Err(IncomingError::HashMismatch);
        }
        let target = safe_join(&self.root, &self.parts[i])?;
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
            // Re-check after creating folders: nothing may have become a link.
            safe_join(&self.root, &self.parts[i])?;
        }
        if target.exists() {
            return Err(IncomingError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "target appeared during the transfer",
            )));
        }
        std::fs::rename(&part, &target)?;
        self.done[i] = true;
        if self.done.iter().all(|d| *d) {
            self.cleanup();
        }
        Ok(target)
    }

    pub fn is_complete(&self) -> bool {
        self.done.iter().all(|d| *d)
    }

    /// Final locations of the top-level files/folders.
    pub fn top_paths(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for p in &self.parts {
            let t = self.root.join(&p[0]);
            if !out.contains(&t) {
                out.push(t);
            }
        }
        out
    }

    /// Delete everything not yet moved into place.
    pub fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.staging);
        if let Some(parent) = self.staging.parent() {
            // Only removed when empty.
            let _ = std::fs::remove_dir(parent);
        }
    }
}

/// `name`, or `stem (n).ext` with the smallest free `n`.
fn free_name(root: &Path, name: &str) -> String {
    if std::fs::symlink_metadata(root.join(name)).is_err() {
        return name.to_owned();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|c| std::fs::symlink_metadata(root.join(c)).is_err())
        .expect("some free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn tmp(n: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("mymsg-incoming-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        Tmp(p)
    }

    fn entry(path: &str, data: &[u8]) -> ManifestEntry {
        ManifestEntry {
            path: path.into(),
            size: data.len() as u64,
            hash: *blake3::hash(data).as_bytes(),
        }
    }

    #[test]
    fn nothing_is_written_until_data_arrives() {
        let t = tmp("lazy");
        let inc = Incoming::new(&t.0, "id", vec![entry("a.txt", b"hello")]).unwrap();
        assert!(!t.0.exists());
        assert_eq!(inc.received(), 0);
    }

    #[test]
    fn files_land_only_after_the_hash_matches() {
        let t = tmp("land");
        let mut inc = Incoming::new(
            &t.0,
            "id",
            vec![entry("d/a.txt", b"hello"), entry("d/e.txt", b"")],
        )
        .unwrap();
        inc.write(0, 0, b"hel").unwrap();
        assert!(!t.0.join("d/a.txt").exists());
        assert!(matches!(
            inc.finish_entry(0),
            Err(IncomingError::Incomplete)
        ));
        inc.write(0, 3, b"lo").unwrap();
        let p = inc.finish_entry(0).unwrap();
        assert_eq!(std::fs::read(p).unwrap(), b"hello");
        inc.finish_entry(1).unwrap();
        assert!(inc.is_complete());
        assert!(!t.0.join(STAGING_DIR).exists(), "staging cleaned up");
    }

    #[test]
    fn a_hash_mismatch_deletes_the_temporary_file() {
        let t = tmp("mismatch");
        let mut e = entry("a.txt", b"hello");
        e.hash[0] ^= 1;
        let mut inc = Incoming::new(&t.0, "id", vec![e]).unwrap();
        inc.write(0, 0, b"hello").unwrap();
        assert!(matches!(
            inc.finish_entry(0),
            Err(IncomingError::HashMismatch)
        ));
        assert!(!t.0.join("a.txt").exists());
        assert!(!inc.part_path(0).exists());
    }

    #[test]
    fn out_of_order_or_extra_data_is_refused() {
        let t = tmp("order");
        let mut inc =
            Incoming::new(&t.0, "id", vec![entry("a", b"12345"), entry("b", b"x")]).unwrap();
        assert!(matches!(
            inc.write(1, 0, b"x"),
            Err(IncomingError::OutOfOrder)
        ));
        assert!(matches!(
            inc.write(0, 2, b"x"),
            Err(IncomingError::OutOfOrder)
        ));
        assert!(matches!(
            inc.write(0, 0, b"123456"),
            Err(IncomingError::TooMuch)
        ));
        assert!(matches!(
            inc.write(7, 0, b"x"),
            Err(IncomingError::OutOfOrder)
        ));
    }

    #[test]
    fn resume_starts_at_the_last_whole_chunk() {
        let t = tmp("resume");
        let data = vec![7u8; CHUNK_SIZE * 2 + 10];
        let mut inc = Incoming::new(&t.0, "id", vec![entry("big.bin", &data)]).unwrap();
        inc.write(0, 0, &data[..CHUNK_SIZE + 500]).unwrap();
        assert_eq!(inc.resume_point().unwrap(), (0, CHUNK_SIZE as u64));
        assert_eq!(inc.received(), CHUNK_SIZE as u64);
        inc.write(0, CHUNK_SIZE as u64, &data[CHUNK_SIZE..])
            .unwrap();
        inc.finish_entry(0).unwrap();
        assert_eq!(inc.resume_point().unwrap(), (1, 0));
    }

    #[test]
    fn existing_names_get_a_number() {
        let t = tmp("names");
        std::fs::create_dir_all(t.0.join("photos")).unwrap();
        std::fs::write(t.0.join("report.pdf"), b"old").unwrap();
        let inc = Incoming::new(
            &t.0,
            "id",
            vec![
                entry("report.pdf", b"new"),
                entry("photos/a.jpg", b"1"),
                entry("photos/b.jpg", b"2"),
            ],
        )
        .unwrap();
        assert_eq!(
            inc.top_paths(),
            [t.0.join("report (1).pdf"), t.0.join("photos (1)")]
        );
    }

    #[test]
    fn dangerous_names_never_get_this_far() {
        let t = tmp("danger");
        for bad in [
            "../../startup/evil.exe",
            "/etc/passwd",
            "C:\\x",
            "NUL",
            "a/../b",
        ] {
            assert!(
                Incoming::new(&t.0, "id", vec![entry(bad, b"x")]).is_err(),
                "{bad}"
            );
        }
        assert!(!t.0.exists());
    }
}
