//! Avatars on disk: `<dir>/<public key hex>/<hash hex>.webp`, bounded in
//! total size; the least recently used go first.

use super::avatar::AvatarHash;
use crate::identity::PublicId;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Default cache size limit.
pub const DEFAULT_CACHE_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug)]
struct Entry {
    path: PathBuf,
    size: u64,
    last_used: u64,
}

#[derive(Debug)]
pub struct AvatarCache {
    dir: PathBuf,
    limit: u64,
    entries: HashMap<(String, AvatarHash), Entry>,
    total: u64,
    clock: u64,
}

fn key_dir(key: &PublicId) -> String {
    key.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

fn parse_hash(s: &str) -> Option<AvatarHash> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(AvatarHash(out))
}

impl AvatarCache {
    /// Open (or create) the cache in `dir`, indexing what is already there
    /// oldest-modified first, and trim it to `limit`.
    pub fn open(dir: impl Into<PathBuf>, limit: u64) -> std::io::Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        let mut found = Vec::new();
        for peer in std::fs::read_dir(&dir)? {
            let peer = peer?;
            if !peer.file_type()?.is_dir() {
                continue;
            }
            let peer_name = peer.file_name().to_string_lossy().into_owned();
            for f in std::fs::read_dir(peer.path())? {
                let f = f?;
                let name = f.file_name().to_string_lossy().into_owned();
                let Some(hash) = name.strip_suffix(".webp").and_then(parse_hash) else {
                    continue;
                };
                let meta = f.metadata()?;
                let modified = meta.modified().ok();
                found.push((modified, peer_name.clone(), hash, f.path(), meta.len()));
            }
        }
        found.sort_by_key(|f| f.0);
        let mut c = Self {
            dir,
            limit,
            entries: HashMap::new(),
            total: 0,
            clock: 0,
        };
        for (_, peer, hash, path, size) in found {
            c.clock += 1;
            c.total += size;
            c.entries.insert(
                (peer, hash),
                Entry {
                    path,
                    size,
                    last_used: c.clock,
                },
            );
        }
        c.evict(None);
        Ok(c)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn total_bytes(&self) -> u64 {
        self.total
    }

    pub fn contains(&self, key: &PublicId, hash: &AvatarHash) -> bool {
        self.entries.contains_key(&(key_dir(key), *hash))
    }

    /// Path of a cached avatar, marking it as just used.
    pub fn get(&mut self, key: &PublicId, hash: &AvatarHash) -> Option<PathBuf> {
        self.clock += 1;
        let clock = self.clock;
        let e = self.entries.get_mut(&(key_dir(key), *hash))?;
        e.last_used = clock;
        Some(e.path.clone())
    }

    /// Store an avatar (already verified and re-encoded) and return its path.
    pub fn put(
        &mut self,
        key: &PublicId,
        hash: &AvatarHash,
        webp: &[u8],
    ) -> std::io::Result<PathBuf> {
        let peer = key_dir(key);
        let dir = self.dir.join(&peer);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.webp", hash.to_hex()));
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, webp)?;
        std::fs::rename(&tmp, &path)?;

        self.clock += 1;
        let size = webp.len() as u64;
        let k = (peer, *hash);
        if let Some(old) = self.entries.remove(&k) {
            self.total -= old.size;
        }
        self.total += size;
        self.entries.insert(
            k.clone(),
            Entry {
                path: path.clone(),
                size,
                last_used: self.clock,
            },
        );
        self.evict(Some(&k));
        Ok(path)
    }

    /// Drop least-recently-used entries until under the limit, never `keep`.
    fn evict(&mut self, keep: Option<&(String, AvatarHash)>) {
        while self.total > self.limit {
            let victim = self
                .entries
                .iter()
                .filter(|(k, _)| Some(*k) != keep)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone());
            let Some(victim) = victim else { break };
            if let Some(e) = self.entries.remove(&victim) {
                self.total -= e.size;
                // Already gone is fine; the index is what matters.
                let _ = std::fs::remove_file(&e.path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn tmp(name: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!("mymsg-avcache-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        Tmp(p)
    }

    #[test]
    fn least_recently_used_goes_first_when_full() {
        let t = tmp("lru");
        let k = Identity::generate().unwrap().public();
        let mut c = AvatarCache::open(&t.0, 3000).unwrap();
        let (h1, h2, h3) = (
            AvatarHash([1; 32]),
            AvatarHash([2; 32]),
            AvatarHash([3; 32]),
        );
        let p1 = c.put(&k, &h1, &[0; 1000]).unwrap();
        c.put(&k, &h2, &[0; 1000]).unwrap();
        c.put(&k, &h3, &[0; 1000]).unwrap();
        assert_eq!(c.total_bytes(), 3000);

        // Use #1, so #2 is now the least recently used.
        assert_eq!(c.get(&k, &h1), Some(p1.clone()));
        c.put(&k, &AvatarHash([4; 32]), &[0; 1000]).unwrap();
        assert!(c.contains(&k, &h1));
        assert!(!c.contains(&k, &h2));
        assert!(c.contains(&k, &h3));
        assert!(c.total_bytes() <= 3000);
        assert!(p1.exists());
    }

    #[test]
    fn reopening_finds_existing_files_and_trims_to_a_smaller_limit() {
        let t = tmp("reopen");
        let k = Identity::generate().unwrap().public();
        {
            let mut c = AvatarCache::open(&t.0, 10_000).unwrap();
            c.put(&k, &AvatarHash([1; 32]), &[0; 1000]).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            c.put(&k, &AvatarHash([2; 32]), &[0; 1000]).unwrap();
        }
        let c = AvatarCache::open(&t.0, 10_000).unwrap();
        assert_eq!(c.total_bytes(), 2000);
        assert!(c.contains(&k, &AvatarHash([1; 32])));

        let c = AvatarCache::open(&t.0, 1500).unwrap();
        assert_eq!(c.total_bytes(), 1000);
        assert!(!c.contains(&k, &AvatarHash([1; 32])), "older file evicted");
        assert!(c.contains(&k, &AvatarHash([2; 32])));
    }

    #[test]
    fn stray_files_are_ignored() {
        let t = tmp("stray");
        std::fs::create_dir_all(t.0.join("peer")).unwrap();
        std::fs::write(t.0.join("peer").join("notes.txt"), b"x").unwrap();
        let c = AvatarCache::open(&t.0, 100).unwrap();
        assert_eq!(c.total_bytes(), 0);
    }
}
