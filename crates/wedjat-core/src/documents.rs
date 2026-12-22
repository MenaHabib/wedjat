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

/// Text recognition prepared for one search.
struct OcrSetup {
    ocr: wedjat_ocr::Ocr,
    opts: crate::model::OcrOptions,
    cache: Option<TextCache>,
}

/// How a file is turned into text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reader {
    Builtin(Format),
    /// One of the configured converter programs.
    External(usize),
}

impl Reader {
    pub fn id(self) -> &'static str {
        match self {
            Reader::Builtin(f) => f.id(),
            Reader::External(_) => "converter",
        }
    }

    pub fn label(self) -> String {
        match self {
            Reader::Builtin(f) => f.label().to_string(),
            Reader::External(_) => "converted by an external program".into(),
        }
    }
}

/// Prepared document settings for one search.
pub(crate) struct Documents {
    formats: HashSet<Format>,
    converters: Vec<crate::model::Converter>,
    ocr: Option<OcrSetup>,
    /// Set once text recognition was wanted but Tesseract was not found, to warn only once.
    pub ocr_missing: AtomicBool,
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
                    .unwrap_or_else(crate::paths::cache_dir),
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
        let ocr_wanted = opts.enabled && opts.ocr.enabled && (opts.ocr.images || opts.ocr.pdfs);
        let ocr = ocr_wanted
            .then(|| wedjat_ocr::find_tesseract(opts.ocr.tesseract.as_deref()))
            .flatten()
            .map(|exe| {
                let languages = opts.ocr.languages.join("+");
                let cache = opts.ocr.cache.then(|| {
                    let base = opts
                        .cache_dir
                        .clone()
                        .unwrap_or_else(crate::paths::cache_dir);
                    let key = if languages.is_empty() {
                        "default".to_string()
                    } else {
                        languages.clone()
                    };
                    TextCache::open(CacheConfig {
                        dir: base.join("ocr").join(key),
                        max_text_bytes: opts.cache_max_text_bytes,
                        expiry: Duration::from_secs(opts.cache_expiry_days.max(1) * 24 * 60 * 60),
                    })
                    .ok()
                });
                OcrSetup {
                    ocr: wedjat_ocr::Ocr {
                        exe,
                        languages,
                        timeout: Duration::from_secs(opts.ocr.timeout_secs.max(1)),
                    },
                    opts: opts.ocr.clone(),
                    cache: cache.flatten(),
                }
            });
        let converters = if opts.enabled && !crate::policy::policy().disable_external_converters {
            opts.converters
                .iter()
                .filter(|c| !c.command.trim().is_empty() && !c.extensions.is_empty())
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        Documents {
            converters,
            ocr_missing: AtomicBool::new(ocr_wanted && ocr.is_none()),
            ocr,
            formats,
            raw_fallback: opts.raw_fallback,
            cache,
            helper,
            timeout: Duration::from_secs(opts.timeout_secs.max(1)),
            helper_missing: AtomicBool::new(opts.isolate && helper_path().is_none()),
        }
    }

    /// How `path` is turned into text: a converter program for its type, else a built-in
    /// reader.
    pub fn reader_for(&self, path: &Path) -> Option<Reader> {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        if let Some(ext) = ext
            && let Some(i) = self.converters.iter().position(|c| {
                c.extensions
                    .iter()
                    .any(|x| x.trim_start_matches('.').eq_ignore_ascii_case(&ext))
            })
        {
            return Some(Reader::External(i));
        }
        self.format_for(path).map(Reader::Builtin)
    }

    /// The text of a file on disk through `reader`.
    pub fn read(
        &self,
        reader: Reader,
        path: &Path,
        meta: Option<&Metadata>,
    ) -> Result<String, String> {
        match reader {
            Reader::Builtin(f) => self.text(path, f, meta),
            Reader::External(i) => {
                let stamp = meta.map(Stamp::of);
                if let (Some(cache), Some(stamp)) = (&self.cache, stamp)
                    && let Some(text) = cache.get(path, stamp)
                {
                    return Ok(text);
                }
                let text = run_converter(&self.converters[i], path)?;
                if let (Some(cache), Some(stamp)) = (&self.cache, stamp) {
                    let _ = cache.put(path, stamp, &text);
                }
                Ok(text)
            }
        }
    }

    /// The text of a file held in memory (an archive or mail entry) through `reader`.
    pub fn read_bytes(&self, reader: Reader, bytes: &[u8], name: &Path) -> Result<String, String> {
        match reader {
            Reader::Builtin(f) => self.text_from_bytes(f, bytes, name),
            Reader::External(i) => {
                let ext = name
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy()))
                    .unwrap_or_default();
                let mut file = tempfile::Builder::new()
                    .prefix("wedjat-convert-")
                    .suffix(&ext)
                    .tempfile()
                    .map_err(|e| format!("cannot create a temporary file: {e}"))?;
                std::io::Write::write_all(&mut file, bytes).map_err(|e| e.to_string())?;
                run_converter(&self.converters[i], file.path())
            }
        }
    }

    /// The reader to use for `path`, if its format is enabled. Pictures are read when their
    /// metadata or their text (OCR) is wanted.
    pub fn format_for(&self, path: &Path) -> Option<Format> {
        let ocr_image = self.ocr.as_ref().is_some_and(|o| o.opts.images)
            && wedjat_ocr::is_image(&path.to_string_lossy());
        if ocr_image {
            return Some(Format::ImageMetadata);
        }
        Format::for_path(path).filter(|f| self.formats.contains(f))
    }

    /// The text of a document, from the cache or by converting it, plus recognised text when
    /// text recognition applies.
    pub fn text(
        &self,
        path: &Path,
        format: Format,
        meta: Option<&Metadata>,
    ) -> Result<String, String> {
        let base = if format == Format::ImageMetadata && !self.formats.contains(&format) {
            // Only the picture's text was asked for, not its metadata.
            Ok(String::new())
        } else {
            self.converted(path, format, meta)
        };
        let Some(ocr) = self.ocr.as_ref() else {
            return base;
        };
        match format {
            Format::ImageMetadata if ocr.opts.images => {
                let recognised = self.ocr_cached(ocr, path, meta, || ocr.ocr.image_file(path));
                join_texts(base.unwrap_or_default(), recognised)
            }
            Format::Pdf if ocr.opts.pdfs => {
                let text = base?;
                if !self.pdf_needs_ocr(ocr, &text, || std::fs::read(path).ok()) {
                    return Ok(text);
                }
                let recognised = self.ocr_cached(ocr, path, meta, || {
                    let bytes =
                        std::fs::read(path).map_err(|e| format!("cannot read file: {e}"))?;
                    ocr.ocr.pdf(&bytes, ocr.opts.max_pdf_pages).map(|(t, _)| t)
                });
                join_texts(text, recognised)
            }
            _ => base,
        }
    }

    /// Whether a PDF's own text is so short that its pages are probably scanned pictures.
    fn pdf_needs_ocr(
        &self,
        ocr: &OcrSetup,
        text: &str,
        bytes: impl FnOnce() -> Option<Vec<u8>>,
    ) -> bool {
        if !ocr.opts.skip_pdfs_with_text {
            return true;
        }
        let chars = wedjat_ocr::visible_chars(text);
        if chars
            >= ocr
                .opts
                .min_chars_per_page
                .saturating_mul(ocr.opts.max_pdf_pages)
                .max(1)
        {
            return false;
        }
        let pages = bytes()
            .and_then(|b| wedjat_ocr::pdf_page_count(&b))
            .unwrap_or(1)
            .max(1);
        chars < ocr.opts.min_chars_per_page.saturating_mul(pages)
    }

    fn ocr_cached(
        &self,
        ocr: &OcrSetup,
        path: &Path,
        meta: Option<&Metadata>,
        recognise: impl FnOnce() -> Result<String, String>,
    ) -> Result<String, String> {
        let stamp = meta.map(Stamp::of);
        if let (Some(cache), Some(stamp)) = (&ocr.cache, stamp)
            && let Some(text) = cache.get(path, stamp)
        {
            return Ok(text);
        }
        let text = recognise()?;
        if let (Some(cache), Some(stamp)) = (&ocr.cache, stamp) {
            let _ = cache.put(path, stamp, &text);
        }
        Ok(text)
    }

    /// The converted text of a document (without text recognition).
    fn converted(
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
        let base = if format == Format::ImageMetadata && !self.formats.contains(&format) {
            Ok(String::new())
        } else {
            wedjat_extract::extract(format, bytes, path_hint)
        };
        let Some(ocr) = self.ocr.as_ref() else {
            return base;
        };
        match format {
            Format::ImageMetadata if ocr.opts.images => {
                let ext = path_hint
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_else(|| "png".into());
                join_texts(base.unwrap_or_default(), ocr.ocr.image_bytes(bytes, &ext))
            }
            Format::Pdf if ocr.opts.pdfs => {
                let text = base?;
                if !self.pdf_needs_ocr(ocr, &text, || Some(bytes.to_vec())) {
                    return Ok(text);
                }
                join_texts(
                    text,
                    ocr.ocr.pdf(bytes, ocr.opts.max_pdf_pages).map(|(t, _)| t),
                )
            }
            _ => base,
        }
    }

    pub fn warn_ocr_missing(&self) -> bool {
        self.ocr_missing.swap(false, Ordering::Relaxed)
    }
}

/// A document's own text followed by its recognised text. A recognition failure is an error
/// only when there is no other text.
fn join_texts(base: String, recognised: Result<String, String>) -> Result<String, String> {
    match recognised {
        Ok(r) if base.trim().is_empty() => Ok(r),
        Ok(r) if r.trim().is_empty() => Ok(base),
        Ok(r) => Ok(format!("{base}\n{r}")),
        Err(e) if base.trim().is_empty() => Err(e),
        Err(_) => Ok(base),
    }
}

/// Runs a converter program on a file and returns what it writes to standard output.
fn run_converter(c: &crate::model::Converter, path: &Path) -> Result<String, String> {
    let words: Vec<String> = split_command(&c.command)
        .into_iter()
        .map(|w| w.replace("{file}", &path.display().to_string()))
        .collect();
    let (program, args) = words.split_first().ok_or("the converter has no command")?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let secs = if c.timeout_secs == 0 {
        60
    } else {
        c.timeout_secs
    };
    let out = run_capture(cmd, Duration::from_secs(secs))
        .map_err(|e| format!("converter {program}: {e}"))?;
    Ok(decode(&out, false).text.into_owned())
}

/// Splits a command line into words; double quotes group words.
pub(crate) fn split_command(cmd: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut has) = (false, false);
    for c in cmd.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has {
                    words.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        words.push(cur);
    }
    words
}

/// Runs a command with a time limit and returns its standard output.
fn run_capture(mut cmd: Command, timeout: Duration) -> Result<Vec<u8>, String> {
    let mut child = cmd.spawn().map_err(|e| format!("cannot start: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("no output")?;
    let mut stderr = child.stderr.take().ok_or("no error output")?;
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
                return Err(format!("stopped after {} s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = out_thread.join().unwrap_or_default();
    let err = err_thread.join().unwrap_or_default();
    if status.success() {
        Ok(out)
    } else {
        let last = err
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .unwrap_or("");
        Err(if last.is_empty() {
            format!("failed ({status})")
        } else {
            last.to_string()
        })
    }
}

/// Reads documents the way searches do, for programs that read many files (such as the
/// indexer): which files have a reader, and their text.
pub struct DocumentReader(Documents);

impl DocumentReader {
    pub fn new(opts: &DocumentOptions) -> Self {
        DocumentReader(Documents::new_for_display(opts))
    }

    /// Whether `path` is read through a document reader (or text recognition).
    pub fn reads(&self, path: &Path) -> bool {
        self.0.reader_for(path).is_some()
    }

    /// The text of a document on disk.
    pub fn text(&self, path: &Path) -> Result<String, String> {
        let reader = self.0.reader_for(path).ok_or("not a document")?;
        let meta = std::fs::metadata(path).ok();
        self.0.read(reader, path, meta.as_ref())
    }

    /// Whether text recognition was wanted but the Tesseract program was not found.
    pub fn ocr_missing(&self) -> bool {
        self.0.ocr_missing.load(Ordering::Relaxed)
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
    if let Some(reader) = docs.reader_for(path) {
        let meta = std::fs::metadata(path).ok();
        return docs
            .read(reader, path, meta.as_ref())
            .map(|t| (t, reader.label()));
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
