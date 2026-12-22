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
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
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
            .then(|| wedjat_ocr::find_tesseract(tesseract_setting(opts)))
            .flatten()
            .map(|exe| {
                let languages = opts.ocr.languages.join("+");
                let cache = opts.ocr.cache.then(|| {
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
                let c = &self.converters[i];
                let variant = format!("converter:{}", c.command);
                cached(self.cache.as_ref(), path, &variant, meta, || {
                    run_converter(c, path)
                })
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
        let variant = format!("ocr1:{}:{}", ocr.ocr.languages, ocr.opts.max_pdf_pages);
        cached(ocr.cache.as_ref(), path, &variant, meta, recognise)
    }

    /// The converted text of a document (without text recognition).
    fn converted(
        &self,
        path: &Path,
        format: Format,
        meta: Option<&Metadata>,
    ) -> Result<String, String> {
        let variant = format!("{READERS_VERSION}:{}", format.id());
        cached(self.cache.as_ref(), path, &variant, meta, || {
            match &self.helper {
                Some(helper) => run_helper(helper, format, path, self.timeout),
                None => {
                    let bytes =
                        std::fs::read(path).map_err(|e| format!("cannot read file: {e}"))?;
                    wedjat_extract::extract(format, &bytes, path)
                }
            }
        })
    }
}

/// The version of the built-in readers. Raised when they read more or differently, so that
/// texts cached by earlier versions are not used.
pub const READERS_VERSION: u32 = 2;

/// The text from the cache, or from `make`, whose result is then cached.
fn cached(
    cache: Option<&TextCache>,
    path: &Path,
    variant: &str,
    meta: Option<&Metadata>,
    make: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    let (Some(cache), Some(stamp)) = (cache, meta.map(Stamp::of)) else {
        return make();
    };
    if let Some(text) = cache.get(path, variant, stamp) {
        return Ok(text);
    }
    let text = make()?;
    let _ = cache.put(path, variant, stamp, &text);
    Ok(text)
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
    let words = split_command(&c.command);
    let (program, args) = words.split_first().ok_or("the converter has no command")?;
    let mut cmd = Command::new(program);
    for a in args {
        if a == "{file}" {
            // The exact path, whatever characters it has.
            cmd.arg(path);
        } else {
            cmd.arg(a.replace("{file}", &path.display().to_string()));
        }
    }
    let secs = if c.timeout_secs == 0 {
        60
    } else {
        c.timeout_secs
    };
    let out = wedjat_ocr::process::run(cmd, Duration::from_secs(secs), MAX_HELPER_OUTPUT)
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

    /// Whether both read a file of this name the same way, giving the same text to search.
    pub fn reads_like(&self, other: &DocumentReader, path: &Path) -> bool {
        let (a, b) = (&self.0, &other.0);
        let ocr = |d: &Documents, f: Format| {
            d.ocr.as_ref().and_then(|s| {
                let o = &s.opts;
                let used = if f == Format::Pdf { o.pdfs } else { o.images };
                used.then(|| {
                    let pdf = (f == Format::Pdf).then_some((
                        o.skip_pdfs_with_text,
                        o.min_chars_per_page,
                        o.max_pdf_pages,
                    ));
                    (o.languages.clone(), pdf)
                })
            })
        };
        match (a.reader_for(path), b.reader_for(path)) {
            (None, None) => true,
            (Some(Reader::Builtin(f)), Some(Reader::Builtin(g))) => {
                f == g
                    && a.raw_fallback == b.raw_fallback
                    && (!matches!(f, Format::Pdf | Format::ImageMetadata) || ocr(a, f) == ocr(b, f))
            }
            (Some(Reader::External(i)), Some(Reader::External(j))) => {
                a.converters[i].command == b.converters[j].command
            }
            _ => false,
        }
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

/// The configured Tesseract program, unless the policy allows no programs of the user's choice.
fn tesseract_setting(opts: &DocumentOptions) -> Option<&Path> {
    opts.ocr
        .tesseract
        .as_deref()
        .filter(|_| !crate::policy::policy().disable_external_converters)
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
    let mut cmd = Command::new(helper);
    cmd.arg(format.id()).arg(path);
    let out = wedjat_ocr::process::run(cmd, timeout, MAX_HELPER_OUTPUT)
        .map_err(|e| format!("the {} reader: {e}", format.id()))?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Reads a file as text for display: documents through their reader (respecting the given
/// options), other files with the same encoding detection as searches. Returns the text and
/// a short description of how it was read.
pub fn read_document(path: &Path, opts: &DocumentOptions) -> Result<(String, String), String> {
    crate::policy::check(path)?;
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(format!("{}: not a readable file", path.display()));
    }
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
