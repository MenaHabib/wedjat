// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Building and updating an index. Updates are incremental: each item's size and modification
//! time are kept, and only new or changed files are read again. Archives and mail files whose
//! file did not change keep their entries without being opened.

use crate::{
    FORMAT_VERSION, Fields, IndexStatus, WedjatIndex, create_data, date, nanos, reader_of,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};
use tantivy::schema::Value;
use tantivy::{IndexWriter, TantivyDocument, Term};
use wedjat_core::{ContainerKind, ExprType, FileHit, SearchCriteria, SearchOptions};

/// How much work an update does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateMode {
    /// Read only new and changed files.
    Incremental,
    /// Start from an empty index.
    Rebuild,
}

/// Progress of an update, for display.
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateProgress {
    /// `"listing"` while finding files, `"reading"` while reading them, `"saving"` at the end.
    pub phase: &'static str,
    pub done: u64,
    pub total: u64,
}

/// What an update did.
#[derive(Debug, Clone, Default)]
pub struct UpdateSummary {
    pub added: u64,
    pub updated: u64,
    pub removed: u64,
    pub unchanged: u64,
    pub errors: Vec<(PathBuf, String)>,
    pub elapsed: Duration,
    pub cancelled: bool,
    pub rebuilt: bool,
}

/// Memory the index writer may use before writing to disk.
const WRITER_HEAP: usize = 256 * 1024 * 1024;

/// A path and what went wrong with it.
type Problem = (PathBuf, String);

struct Existing {
    size: u64,
    stamp: u64,
}

fn locked(e: tantivy::TantivyError) -> String {
    match e {
        tantivy::TantivyError::LockFailure(..) => {
            "the index is being updated by another program; try again when it has finished".into()
        }
        other => other.to_string(),
    }
}

impl WedjatIndex {
    fn container_kind(&self, path: &Path) -> Option<ContainerKind> {
        let c = &self.def.containers;
        if c.max_depth == 0 {
            return None;
        }
        ContainerKind::for_path(path).filter(|k| {
            (if k.is_mail() { c.mail } else { c.archives })
                && !c.disabled.iter().any(|d| d.eq_ignore_ascii_case(k.id()))
        })
    }

    /// Lists the files and folders the index covers (archive and mail entries excluded).
    fn list_items(&self, cancel: &AtomicBool) -> Result<(Vec<FileHit>, Vec<Problem>), String> {
        let criteria = SearchCriteria {
            locations: self.def.locations.clone(),
            location_syntax: self.def.location_syntax,
            subfolders: true,
            file_name: self.def.file_names.clone(),
            file_name_type: ExprType::Wildcard,
            ..SearchCriteria::default()
        };
        let mut options = SearchOptions::default();
        options.containers.archives = false;
        options.containers.mail = false;
        options.documents.enabled = false;
        let search = wedjat_core::start(criteria, options)?;
        let mut hits = Vec::new();
        let mut errors = Vec::new();
        for event in search.events().iter() {
            if cancel.load(Ordering::Relaxed) {
                search.cancel();
            }
            match event {
                wedjat_core::SearchEvent::Found(h) => {
                    if !h.is_dir || self.def.include_folders {
                        hits.push(*h);
                    }
                }
                wedjat_core::SearchEvent::Message(m) => {
                    if m.level == wedjat_core::MessageLevel::Error {
                        errors.push((m.path.unwrap_or_default(), m.text));
                    }
                }
                wedjat_core::SearchEvent::Finished(_) => break,
            }
        }
        Ok((hits, errors))
    }

    /// Reads (path → size, stamp) of every file and folder in the index, and the containers
    /// that have entries.
    fn existing(&self) -> Result<(HashMap<String, Existing>, HashSet<String>), String> {
        let searcher = self.reader.searcher();
        let f = self.fields;
        let mut items = HashMap::new();
        let mut containers = HashSet::new();
        for segment in searcher.segment_readers() {
            let store = segment.get_store_reader(64).map_err(|e| e.to_string())?;
            let alive = segment.alive_bitset();
            for doc_id in 0..segment.max_doc() {
                if alive.is_some_and(|a| !a.is_alive(doc_id)) {
                    continue;
                }
                let doc: TantivyDocument = store.get(doc_id).map_err(|e| e.to_string())?;
                let container = doc
                    .get_first(f.container)
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !container.is_empty() {
                    containers.insert(container.to_string());
                    continue;
                }
                let Some(path) = doc.get_first(f.path).and_then(|v| v.as_str()) else {
                    continue;
                };
                items.insert(
                    path.to_string(),
                    Existing {
                        size: doc.get_first(f.size).and_then(|v| v.as_u64()).unwrap_or(0),
                        stamp: doc.get_first(f.stamp).and_then(|v| v.as_u64()).unwrap_or(0),
                    },
                );
            }
        }
        Ok((items, containers))
    }

    /// Brings the index up to date with the files on disk.
    pub fn update(
        &mut self,
        mode: UpdateMode,
        progress: &(dyn Fn(UpdateProgress) + Sync),
        cancel: &AtomicBool,
    ) -> Result<UpdateSummary, String> {
        if wedjat_core::policy::policy().disable_indexing {
            return Err("indexing is turned off by your administrator".into());
        }
        let started = Instant::now();
        let mut summary = UpdateSummary::default();
        if mode == UpdateMode::Rebuild || self.needs_rebuild() {
            // Release the old index before replacing its files.
            let (index, fields) = create_data(&self.dir, self.def.store_text)?;
            self.reader = reader_of(&index)?;
            self.index = index;
            self.fields = fields;
            summary.rebuilt = true;
        }
        progress(UpdateProgress {
            phase: "listing",
            done: 0,
            total: 0,
        });
        let (items, list_errors) = self.list_items(cancel)?;
        summary.errors.extend(list_errors);
        let (existing, with_entries) = self.existing()?;
        let mut writer: IndexWriter = self.index.writer(WRITER_HEAP).map_err(locked)?;
        let reader = wedjat_core::DocumentReader::new(&self.def.documents);
        if reader.ocr_missing() {
            summary.errors.push((
                self.dir.clone(),
                "text recognition is on, but the Tesseract program was not found".into(),
            ));
        }
        let f = self.fields;

        let mut work: Vec<&FileHit> = Vec::new();
        let mut seen: HashSet<String> = HashSet::with_capacity(items.len());
        for hit in &items {
            let key = hit.path.to_string_lossy().into_owned();
            match existing.get(&key) {
                Some(e) if e.size == hit.size && e.stamp == nanos(hit.modified) => {
                    summary.unchanged += 1
                }
                Some(_) => {
                    summary.updated += 1;
                    writer.delete_term(Term::from_field_text(f.path, &key));
                    writer.delete_term(Term::from_field_text(f.container, &key));
                    work.push(hit);
                }
                None => {
                    summary.added += 1;
                    work.push(hit);
                }
            }
            seen.insert(key);
        }
        // Items that are gone.
        for path in existing.keys().filter(|p| !seen.contains(*p)) {
            writer.delete_term(Term::from_field_text(f.path, path));
            writer.delete_term(Term::from_field_text(f.container, path));
            summary.removed += 1;
        }
        // Entries of containers that are gone, or that are no longer opened.
        for c in &with_entries {
            if !seen.contains(c) || self.container_kind(Path::new(c)).is_none() {
                writer.delete_term(Term::from_field_text(f.container, c));
            }
        }

        let total = work.len() as u64;
        let done = AtomicU64::new(0);
        let errors = Mutex::new(Vec::new());
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let next = AtomicU64::new(0);
        progress(UpdateProgress {
            phase: "reading",
            done: 0,
            total,
        });
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                        let Some(hit) = work.get(i) else { return };
                        if let Err(e) = self.index_item(&writer, &reader, hit)
                            && let Ok(mut v) = errors.lock()
                        {
                            v.push((hit.path.clone(), e));
                        }
                        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                        if n.is_multiple_of(64) || n == total {
                            progress(UpdateProgress {
                                phase: "reading",
                                done: n,
                                total,
                            });
                        }
                    }
                });
            }
        });
        summary
            .errors
            .extend(errors.into_inner().unwrap_or_default());
        summary.cancelled = cancel.load(Ordering::Relaxed);
        progress(UpdateProgress {
            phase: "saving",
            done: total,
            total,
        });
        // A stopped update keeps what was read so far: the next update continues from there.
        writer.commit().map_err(|e| e.to_string())?;
        writer.wait_merging_threads().map_err(|e| e.to_string())?;
        self.reader.reload().map_err(|e| e.to_string())?;
        self.write_words()?;
        summary.elapsed = started.elapsed();
        self.save_status(&IndexStatus {
            format_version: FORMAT_VERSION,
            last_update: Some(SystemTime::now()),
            last_duration_ms: u64::try_from(summary.elapsed.as_millis()).unwrap_or(u64::MAX),
            items: self.item_count(),
            errors: summary.errors.len() as u64,
            last_error: summary
                .errors
                .first()
                .map(|(p, e)| format!("{}: {e}", p.display())),
        })?;
        Ok(summary)
    }

    /// Re-reads the given paths (after changes were seen on disk): changed files are indexed
    /// again, deleted files and folders are removed. Paths outside the index are ignored.
    pub fn update_paths(&mut self, paths: &[PathBuf]) -> Result<UpdateSummary, String> {
        if wedjat_core::policy::policy().disable_indexing {
            return Err("indexing is turned off by your administrator".into());
        }
        let started = Instant::now();
        let mut summary = UpdateSummary::default();
        let cwd = std::env::current_dir().unwrap_or_default();
        let resolved =
            wedjat_walk::resolve(&self.def.locations, &[], self.def.location_syntax, &cwd)?;
        let names = wedjat_match::NameMatcher::new(
            &self.def.file_names,
            ExprType::Wildcard,
            wedjat_expr::wildcard::WildcardOptions {
                case_sensitive: false,
            },
            &wedjat_match::TextMatchOptions::default(),
            None,
        )?;
        let covered = |p: &Path| {
            resolved.roots.iter().any(|r| p.starts_with(&r.base)) && !resolved.is_excluded(p)
        };
        let writer: IndexWriter = self.index.writer(WRITER_HEAP).map_err(locked)?;
        let reader = wedjat_core::DocumentReader::new(&self.def.documents);
        let f = self.fields;
        let mut seen = HashSet::new();
        for path in paths {
            if !seen.insert(path.clone()) || !covered(path) {
                continue;
            }
            let key = path.to_string_lossy().into_owned();
            writer.delete_term(Term::from_field_text(f.path, &key));
            writer.delete_term(Term::from_field_text(f.container, &key));
            match std::fs::metadata(path) {
                Ok(meta) if meta.is_file() => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if !names.is_match(&name) {
                        continue;
                    }
                    let hit = FileHit {
                        path: path.clone(),
                        name,
                        folder: path.parent().map(Path::to_path_buf).unwrap_or_default(),
                        size: meta.len(),
                        modified: meta.modified().ok(),
                        created: meta.created().ok(),
                        ..FileHit::default()
                    };
                    match self.index_item(&writer, &reader, &hit) {
                        Ok(()) => summary.updated += 1,
                        Err(e) => summary.errors.push((path.clone(), e)),
                    }
                }
                Ok(meta) if meta.is_dir() => {
                    // A new or renamed folder: index what is in it.
                    let criteria = SearchCriteria {
                        locations: format!("\"{}\"", path.display()),
                        file_name: self.def.file_names.clone(),
                        ..SearchCriteria::default()
                    };
                    let mut options = SearchOptions::default();
                    options.containers.archives = false;
                    options.containers.mail = false;
                    if let Ok((hits, _, _)) = wedjat_core::run_to_end(criteria, options) {
                        for hit in hits
                            .iter()
                            .filter(|h| !h.is_dir || self.def.include_folders)
                        {
                            writer.delete_term(Term::from_field_text(
                                f.path,
                                &hit.path.to_string_lossy(),
                            ));
                            match self.index_item(&writer, &reader, hit) {
                                Ok(()) => summary.updated += 1,
                                Err(e) => summary.errors.push((hit.path.clone(), e)),
                            }
                        }
                    }
                }
                _ => {
                    // Gone: remove it and everything that was below it.
                    let pattern = format!("{}[/\\\\].*", regex_escape(&key));
                    if let Ok(q) = tantivy::query::RegexQuery::from_pattern(&pattern, f.path) {
                        let _ = writer.delete_query(Box::new(q));
                    }
                    summary.removed += 1;
                }
            }
        }
        let mut writer = writer;
        writer.commit().map_err(|e| e.to_string())?;
        drop(writer);
        self.reader.reload().map_err(|e| e.to_string())?;
        self.write_words()?;
        summary.elapsed = started.elapsed();
        let mut status = self.status();
        status.items = self.item_count();
        status.last_update = Some(SystemTime::now());
        self.save_status(&status)?;
        Ok(summary)
    }

    /// Adds one file or folder (and, for archives and mail files, all their entries).
    fn index_item(
        &self,
        writer: &IndexWriter,
        reader: &wedjat_core::DocumentReader,
        hit: &FileHit,
    ) -> Result<(), String> {
        let f = self.fields;
        let mut doc = base_doc(&f, hit);
        let mut error = None;
        let kind = if hit.is_dir {
            None
        } else {
            self.container_kind(&hit.path)
        };
        if let Some(_kind) = kind {
            let container = hit.path.to_string_lossy().into_owned();
            let content = self.def.content;
            let max = self.def.max_file_bytes;
            let mut add = |e: wedjat_core::EntryText| {
                let entry_hit = FileHit {
                    path: e.path.clone(),
                    name: e.name.clone(),
                    is_dir: e.is_dir,
                    size: e.size,
                    modified: e.modified,
                    ..FileHit::default()
                };
                let mut d = base_doc(&f, &entry_hit);
                d.add_text(f.container, &container);
                d.add_text(
                    f.chain,
                    serde_json::to_string(&e.source.chain).unwrap_or_default(),
                );
                if content
                    && e.size <= max
                    && let Some(text) = e.text
                {
                    d.add_text(f.body, &text);
                }
                let _ = writer.add_document(d);
            };
            if let Err(e) = wedjat_core::for_each_entry(
                &hit.path,
                &self.def.containers,
                &self.def.documents,
                &mut add,
            ) {
                error = Some(e);
            }
        } else if self.def.content && !hit.is_dir && hit.size <= self.def.max_file_bytes {
            match file_text(&hit.path, reader) {
                Ok(Some(text)) => doc.add_text(f.body, &text),
                Ok(None) => {}
                Err(e) => error = Some(e),
            }
        }
        writer.add_document(doc).map_err(|e| e.to_string())?;
        match error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

fn base_doc(f: &Fields, hit: &FileHit) -> TantivyDocument {
    let mut doc = TantivyDocument::default();
    doc.add_text(f.path, hit.path.to_string_lossy());
    doc.add_text(f.name, &hit.name);
    if let Some(ext) = Path::new(&hit.name).extension() {
        doc.add_text(f.ext, ext.to_string_lossy().to_lowercase());
    }
    doc.add_u64(f.is_dir, u64::from(hit.is_dir));
    doc.add_u64(f.size, hit.size);
    doc.add_u64(f.stamp, nanos(hit.modified));
    if let Some(d) = date(hit.modified) {
        doc.add_date(f.modified, d);
    }
    if let Some(d) = date(hit.created) {
        doc.add_date(f.created, d);
    }
    doc
}

/// The text of a file on disk: documents (and pictures, with text recognition) through their
/// reader, other files decoded unless they look binary.
fn file_text(path: &Path, reader: &wedjat_core::DocumentReader) -> Result<Option<String>, String> {
    if reader.reads(path) {
        return reader.text(path).map(Some);
    }
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read file: {e}"))?;
    if wedjat_match::encoding::is_binary(&bytes) {
        return Ok(None);
    }
    Ok(Some(
        wedjat_match::encoding::decode(&bytes, false)
            .text
            .into_owned(),
    ))
}

/// Escapes text for the regular expressions tantivy matches against stored words and paths.
pub(crate) fn regex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
