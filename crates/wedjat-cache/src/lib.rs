// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! A cache of converted document text, so repeated searches do not convert the same documents
//! again.
//!
//! Each entry is one file named after a hash of the document path and of how the text was made
//! (the reader and its settings). It records both, the document's size and modification time,
//! and the LZ4-compressed text. An entry is only used while all of these still match. Entries
//! not used for the expiry period are removed by [`TextCache::prune`].
//!
//! Only files this cache wrote are ever deleted: they are recognised by their folder, name and
//! first bytes, so a cache folder that also holds other files is safe.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 4] = b"WTC2";
/// The mark of entries written by earlier versions: not read, but cleaned up.
const OLD_MAGIC: &[u8; 4] = b"WTC1";

/// Cache settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheConfig {
    pub dir: PathBuf,
    /// Texts longer than this (in bytes, before compression) are not cached.
    pub max_text_bytes: usize,
    /// Entries unused for this long are removed by [`TextCache::prune`].
    pub expiry: Duration,
}

impl CacheConfig {
    /// The default location under the user's cache folder.
    pub fn default_dir() -> PathBuf {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("HOME").map(|h| {
                    let h = PathBuf::from(h);
                    if cfg!(target_os = "macos") {
                        h.join("Library").join("Caches")
                    } else {
                        h.join(".cache")
                    }
                })
            })
            .unwrap_or_else(std::env::temp_dir);
        base.join("wedjat").join("text-cache")
    }
}

impl Default for CacheConfig {
    fn default() -> Self {
        CacheConfig {
            dir: CacheConfig::default_dir(),
            max_text_bytes: 10 * 1024 * 1024,
            expiry: Duration::from_secs(60 * 24 * 60 * 60),
        }
    }
}

/// The document's identity as recorded in an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub modified_nanos: u128,
}

impl Stamp {
    pub fn of(meta: &fs::Metadata) -> Stamp {
        let modified_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        Stamp {
            size: meta.len(),
            modified_nanos,
        }
    }
}

/// A text cache in one folder.
#[derive(Debug, Clone)]
pub struct TextCache {
    config: CacheConfig,
}

impl TextCache {
    /// Opens (creating if needed) the cache folder.
    pub fn open(config: CacheConfig) -> io::Result<Self> {
        private_dir(&config.dir)?;
        Ok(TextCache { config })
    }

    fn entry_path(&self, id: &[u8]) -> PathBuf {
        let digest = Sha256::digest(id);
        let name: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
        self.config.dir.join(&name[..2]).join(name)
    }

    /// The cached text for `doc`, if present and still current. `variant` names how the text
    /// was made; texts made another way are not returned.
    pub fn get(&self, doc: &Path, variant: &str, stamp: Stamp) -> Option<String> {
        let id = identity(doc, variant);
        let entry = self.entry_path(&id);
        let data = fs::read(&entry).ok()?;
        let text = decode(&data, &id, stamp)?;
        // Mark as recently used, for expiry.
        if let Ok(f) = fs::File::options().write(true).open(&entry) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(text)
    }

    /// Stores `text` for `doc`. Texts over the size limit are skipped.
    pub fn put(&self, doc: &Path, variant: &str, stamp: Stamp, text: &str) -> io::Result<()> {
        if text.len() > self.config.max_text_bytes {
            return Ok(());
        }
        let id = identity(doc, variant);
        let entry = self.entry_path(&id);
        if let Some(parent) = entry.parent() {
            private_dir(parent)?;
        }
        let mut data = Vec::with_capacity(text.len() / 2 + 64);
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(&stamp.size.to_le_bytes());
        data.extend_from_slice(&stamp.modified_nanos.to_le_bytes());
        data.extend_from_slice(&(id.len() as u32).to_le_bytes());
        data.extend_from_slice(&id);
        data.extend_from_slice(&lz4_flex::compress_prepend_size(text.as_bytes()));
        // Write to a temporary file first so readers never see a partial entry.
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = entry.with_extension(format!("tmp{}-{n}", std::process::id()));
        let r = fs::write(&tmp, &data).and_then(|()| fs::rename(&tmp, &entry));
        if r.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        r
    }

    /// Removes entries not used within the expiry period. Returns how many were removed.
    pub fn prune(&self) -> io::Result<usize> {
        let cutoff = SystemTime::now()
            .checked_sub(self.config.expiry)
            .unwrap_or(UNIX_EPOCH);
        let mut removed = 0;
        for entry in walk(&self.config.dir)? {
            let old = fs::metadata(&entry)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t < cutoff);
            if old && fs::remove_file(&entry).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Total size of the cache on disk, in bytes.
    pub fn size_on_disk(&self) -> u64 {
        walk(&self.config.dir)
            .unwrap_or_default()
            .iter()
            .filter_map(|p| fs::metadata(p).ok())
            .map(|m| m.len())
            .sum()
    }

    /// Removes every entry.
    pub fn clear(&self) -> io::Result<()> {
        for entry in walk(&self.config.dir)? {
            fs::remove_file(entry)?;
        }
        Ok(())
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// What an entry is for: the document's exact path and how its text was made.
fn identity(doc: &Path, variant: &str) -> Vec<u8> {
    let mut id = variant.as_bytes().to_vec();
    id.push(0);
    id.extend_from_slice(doc.as_os_str().as_encoded_bytes());
    id
}

/// Creates a folder only this user can read: entries hold the text of the user's documents.
fn private_dir(dir: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)
}

fn is_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether a file is one of this cache's entries: `ab/ab…` with 32 hexadecimal digits, with
/// the mark every entry starts with. Anything else is left alone.
fn is_entry(folder: &str, path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let (stem, rest) = name.split_at_checked(32).unwrap_or(("", ""));
    if !is_hex(stem) || !stem.starts_with(folder) || !(rest.is_empty() || rest.starts_with(".tmp"))
    {
        return false;
    }
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let mut mark = [0u8; 4];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut mark))
        .is_ok()
        && (&mark == MAGIC || &mark == OLD_MAGIC)
}

/// The cache's own entries below `dir`, and those earlier versions kept in `ocr/LANGUAGES`.
fn walk(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut roots = vec![dir.to_path_buf()];
    if let Ok(old) = fs::read_dir(dir.join("ocr")) {
        roots.extend(old.flatten().map(|e| e.path()));
    }
    for root in roots {
        let subs = match fs::read_dir(&root) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) if root != dir => continue,
            Err(e) => return Err(e),
        };
        for sub in subs.flatten() {
            let name = sub.file_name();
            let Some(name) = name.to_str().filter(|n| n.len() == 2 && is_hex(n)) else {
                continue;
            };
            if !sub.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let Ok(entries) = fs::read_dir(sub.path()) else {
                continue;
            };
            files.extend(
                entries
                    .flatten()
                    .map(|f| f.path())
                    .filter(|p| is_entry(name, p)),
            );
        }
    }
    Ok(files)
}

fn decode(data: &[u8], id: &[u8], stamp: Stamp) -> Option<String> {
    let rest = data.strip_prefix(MAGIC)?;
    let size = u64::from_le_bytes(rest.get(0..8)?.try_into().ok()?);
    let nanos = u128::from_le_bytes(rest.get(8..24)?.try_into().ok()?);
    let id_len = u32::from_le_bytes(rest.get(24..28)?.try_into().ok()?) as usize;
    let found = rest.get(28..id_len.checked_add(28)?)?;
    if size != stamp.size || nanos != stamp.modified_nanos || found != id {
        return None;
    }
    let packed = rest.get(28 + id_len..)?;
    // A damaged entry may claim any size; the format can't shrink data more than 255 times.
    let claimed = u32::from_le_bytes(packed.get(0..4)?.try_into().ok()?) as usize;
    if claimed > packed.len().saturating_mul(255) {
        return None;
    }
    let text = lz4_flex::decompress_size_prepended(packed).ok()?;
    String::from_utf8(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(dir: &Path) -> TextCache {
        TextCache::open(CacheConfig {
            dir: dir.to_path_buf(),
            max_text_bytes: 1000,
            expiry: Duration::from_secs(3600),
        })
        .unwrap()
    }

    #[test]
    fn stores_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let c = cache(dir.path());
        let doc = Path::new("/docs/report.docx");
        let stamp = Stamp {
            size: 10,
            modified_nanos: 5,
        };
        assert!(c.get(doc, "a", stamp).is_none());
        c.put(doc, "a", stamp, "converted text").unwrap();
        assert_eq!(c.get(doc, "a", stamp).as_deref(), Some("converted text"));
        // A changed document is not served from the cache.
        assert!(
            c.get(
                doc,
                "a",
                Stamp {
                    size: 11,
                    modified_nanos: 5
                }
            )
            .is_none()
        );
        assert!(c.get(Path::new("/docs/other.docx"), "a", stamp).is_none());
        // Oversized texts are skipped.
        c.put(Path::new("/big"), "a", stamp, &"x".repeat(2000))
            .unwrap();
        assert!(c.get(Path::new("/big"), "a", stamp).is_none());
        assert!(c.size_on_disk() > 0);
        assert_eq!(c.prune().unwrap(), 0);
        // Texts made another way are kept apart.
        assert!(c.get(doc, "b", stamp).is_none());
        // Files that aren't cache entries are never touched.
        let mine = dir.path().join("ab").join("letter.txt");
        std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
        std::fs::write(&mine, "WTC2 my letter").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
        c.clear().unwrap();
        assert!(c.get(doc, "a", stamp).is_none());
        assert!(mine.exists() && dir.path().join("notes.txt").exists());
    }
}
