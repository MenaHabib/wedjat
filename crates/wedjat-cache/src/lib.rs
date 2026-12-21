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
//! Each entry is one file named after a hash of the document path. It records the path, the
//! document's size and modification time, and the LZ4-compressed text. An entry is only used
//! while the document's size and modification time still match. Entries not used for the
//! expiry period are removed by [`TextCache::prune`].

use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8; 4] = b"WTC1";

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
        fs::create_dir_all(&config.dir)?;
        Ok(TextCache { config })
    }

    fn entry_path(&self, doc: &Path) -> PathBuf {
        let digest = Sha256::digest(doc.to_string_lossy().as_bytes());
        let name: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
        self.config.dir.join(&name[..2]).join(name)
    }

    /// The cached text for `doc`, if present and still current.
    pub fn get(&self, doc: &Path, stamp: Stamp) -> Option<String> {
        let entry = self.entry_path(doc);
        let data = fs::read(&entry).ok()?;
        let text = decode(&data, doc, stamp)?;
        // Mark as recently used, for expiry.
        if let Ok(f) = fs::File::options().write(true).open(&entry) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(text)
    }

    /// Stores `text` for `doc`. Texts over the size limit are skipped.
    pub fn put(&self, doc: &Path, stamp: Stamp, text: &str) -> io::Result<()> {
        if text.len() > self.config.max_text_bytes {
            return Ok(());
        }
        let entry = self.entry_path(doc);
        if let Some(parent) = entry.parent() {
            fs::create_dir_all(parent)?;
        }
        let path = doc.to_string_lossy();
        let mut data = Vec::with_capacity(text.len() / 2 + 64);
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(&stamp.size.to_le_bytes());
        data.extend_from_slice(&stamp.modified_nanos.to_le_bytes());
        data.extend_from_slice(&(path.len() as u32).to_le_bytes());
        data.extend_from_slice(path.as_bytes());
        data.extend_from_slice(&lz4_flex::compress_prepend_size(text.as_bytes()));
        // Write to a temporary file first so readers never see a partial entry.
        let tmp = entry.with_extension(format!("tmp{}", std::process::id()));
        fs::write(&tmp, &data)?;
        fs::rename(&tmp, &entry)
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

fn walk(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if !dir.exists() {
        return Ok(files);
    }
    for sub in fs::read_dir(dir)? {
        let sub = sub?.path();
        if sub.is_dir() {
            for f in fs::read_dir(&sub)? {
                let f = f?.path();
                if f.is_file() {
                    files.push(f);
                }
            }
        }
    }
    Ok(files)
}

fn decode(data: &[u8], doc: &Path, stamp: Stamp) -> Option<String> {
    let rest = data.strip_prefix(MAGIC)?;
    let size = u64::from_le_bytes(rest.get(0..8)?.try_into().ok()?);
    let nanos = u128::from_le_bytes(rest.get(8..24)?.try_into().ok()?);
    let path_len = u32::from_le_bytes(rest.get(24..28)?.try_into().ok()?) as usize;
    let path = rest.get(28..28 + path_len)?;
    if size != stamp.size
        || nanos != stamp.modified_nanos
        || path != doc.to_string_lossy().as_bytes()
    {
        return None;
    }
    let text = lz4_flex::decompress_size_prepended(rest.get(28 + path_len..)?).ok()?;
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
        assert!(c.get(doc, stamp).is_none());
        c.put(doc, stamp, "converted text").unwrap();
        assert_eq!(c.get(doc, stamp).as_deref(), Some("converted text"));
        // A changed document is not served from the cache.
        assert!(
            c.get(
                doc,
                Stamp {
                    size: 11,
                    modified_nanos: 5
                }
            )
            .is_none()
        );
        assert!(c.get(Path::new("/docs/other.docx"), stamp).is_none());
        // Oversized texts are skipped.
        c.put(Path::new("/big"), stamp, &"x".repeat(2000)).unwrap();
        assert!(c.get(Path::new("/big"), stamp).is_none());
        assert!(c.size_on_disk() > 0);
        assert_eq!(c.prune().unwrap(), 0);
        c.clear().unwrap();
        assert!(c.get(doc, stamp).is_none());
    }
}
