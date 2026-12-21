// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Reading documents as text: choosing the reader, the text cache, and the isolated helper
//! process.

use crate::model::DocumentOptions;
use std::collections::HashSet;
use std::fs::Metadata;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use wedjat_cache::{CacheConfig, Stamp, TextCache};
use wedjat_extract::Format;
use wedjat_match::encoding::decode;

/// Most bytes accepted from the helper process for one document.
const MAX_HELPER_OUTPUT: u64 = 1024 * 1024 * 1024;

/// Prepared document settings for one search.
pub(crate) struct Documents {
    formats: HashSet<Format>,
    pub raw_fallback: bool,
    cache: Option<TextCache>,
    helper: Option<PathBuf>,
    timeout: Duration,
    /// Set once the isolated helper has been found missing, to warn only once.
    pub helper_missing: AtomicBool,
}

impl Documents {
    pub fn new(opts: &DocumentOptions) -> Self {
        Self::build(opts, true)
    }

    /// Settings for showing one document; does not prune the cache.
    pub fn new_for_display(opts: &DocumentOptions) -> Self {
        Self::build(opts, false)
    }

    fn build(opts: &DocumentOptions, prune: bool) -> Self {
        let formats = if opts.enabled {
            Format::ALL
                .into_iter()
                .filter(|f| {
                    !opts
                        .disabled_formats
                        .iter()
                        .any(|d| Format::from_id(d) == Some(*f))
                })
                .filter(|f| *f != Format::Html || opts.html_text_only)
                .collect()
        } else {
            HashSet::new()
        };
        let cache = opts.cache.then(|| {
            TextCache::open(CacheConfig {
                dir: opts
                    .cache_dir
                    .clone()
                    .unwrap_or_else(CacheConfig::default_dir),
                max_text_bytes: opts.cache_max_text_bytes,
                expiry: Duration::from_secs(opts.cache_expiry_days.max(1) * 24 * 60 * 60),
            })
            .ok()
        });
        let cache = cache.flatten();
        if prune && let Some(c) = cache.clone() {
            // Remove stale entries in the background; it never blocks a search.
            std::thread::spawn(move || {
                let _ = c.prune();
            });
        }
        let helper = opts.isolate.then(helper_path).flatten();
        Documents {
            formats,
            raw_fallback: opts.raw_fallback,
            cache,
            helper,
            timeout: Duration::from_secs(opts.timeout_secs.max(1)),
            helper_missing: AtomicBool::new(opts.isolate && helper_path().is_none()),
        }
    }

    /// The reader to use for `path`, if its format is enabled.
    pub fn format_for(&self, path: &Path) -> Option<Format> {
        Format::for_path(path).filter(|f| self.formats.contains(f))
    }

    /// The text of a document, from the cache or by converting it.
    pub fn text(
        &self,
        path: &Path,
        format: Format,
        meta: Option<&Metadata>,
    ) -> Result<String, String> {
        let stamp = meta.map(Stamp::of);
        if let (Some(cache), Some(stamp)) = (&self.cache, stamp)
            && let Some(text) = cache.get(path, stamp)
        {
            return Ok(text);
        }
        let text = match &self.helper {
            Some(helper) => run_helper(helper, format, path, self.timeout)?,
            None => {
                let bytes = std::fs::read(path).map_err(|e| format!("cannot read file: {e}"))?;
                wedjat_extract::extract(format, &bytes, path)?
            }
        };
        if let (Some(cache), Some(stamp)) = (&self.cache, stamp) {
            let _ = cache.put(path, stamp, &text);
        }
        Ok(text)
    }
}

impl Documents {
    /// The text of a document held in memory (an entry of an archive or a mail attachment).
    /// Converted in-process; such entries are not cached.
    pub fn text_from_bytes(
        &self,
        format: Format,
        bytes: &[u8],
        path_hint: &Path,
    ) -> Result<String, String> {
        wedjat_extract::extract(format, bytes, path_hint)
    }
}

/// The raw file as text: the XML parts of ZIP-based documents, otherwise the decoded bytes.
pub(crate) fn raw_text(bytes: &[u8], format: Format) -> String {
    if format.is_zip_based()
        && let Some(raw) = wedjat_extract::raw_zip_text(bytes)
    {
        return raw;
    }
    decode(bytes, false).text.into_owned()
}

fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe
        .parent()?
        .join(format!("wedjat-reader{}", std::env::consts::EXE_SUFFIX));
    candidate.is_file().then_some(candidate)
}

/// Converts one document in the helper process, with a time limit.
fn run_helper(
    helper: &Path,
    format: Format,
    path: &Path,
    timeout: Duration,
) -> Result<String, String> {
    let mut child = Command::new(helper)
        .arg(format.id())
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start the reader helper: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("reader helper has no output")?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or("reader helper has no error output")?;
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(MAX_HELPER_OUTPUT).read_to_end(&mut buf);
        buf
    });
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("conversion stopped after {} s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(format!("reader helper failed: {e}")),
        }
    };
    let out = out_thread.join().unwrap_or_default();
    let err = err_thread.join().unwrap_or_default();
    if status.success() {
        Ok(String::from_utf8_lossy(&out).into_owned())
    } else if err.trim().is_empty() {
        Err(format!("the reader stopped unexpectedly ({status})"))
    } else {
        Err(err.trim().to_string())
    }
}

/// Reads a file as text for display: documents through their reader (respecting the given
/// options), other files with the same encoding detection as searches. Returns the text and
/// a short description of how it was read.
pub fn read_document(path: &Path, opts: &DocumentOptions) -> Result<(String, String), String> {
    let docs = Documents::build(opts, false);
    if let Some(format) = docs.format_for(path) {
        let meta = std::fs::metadata(path).ok();
        return docs
            .text(path, format, meta.as_ref())
            .map(|t| (t, format.label().to_string()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let decoded = decode(&bytes, false);
    Ok((decoded.text.into_owned(), decoded.encoding.to_string()))
}

impl Documents {
    pub fn warn_helper_missing(&self) -> bool {
        self.helper_missing.swap(false, Ordering::Relaxed)
    }
}
