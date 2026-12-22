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
//!
//! What is in the index stays there unless its files are certainly gone: when a location or
//! folder cannot be read (a drive that is not connected, for example), its items are kept.

use crate::{
    FORMAT_VERSION, Fields, IndexStatus, STATE_BINARY, STATE_UNREAD, STATE_WORDS, WedjatIndex,
    create_data, data_dir, date, generations, key_path, lock, nanos, path_key, raw_hex, reader_of,
    remove_data, remove_old_layout, write_words,
};
use std::collections::{HashMap, HashSet};
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};
use tantivy::schema::Value;
use tantivy::{Index, IndexWriter, TantivyDocument, Term};
use wedjat_core::{
    ContainerKind, DocumentReader, ExprType, FileHit, SearchCriteria, SearchOptions,
};
use wedjat_walk::path_starts_with;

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
/// The same for applying a few changes.
const SMALL_HEAP: usize = 32 * 1024 * 1024;

/// A path and what went wrong with it.
type Problem = (PathBuf, String);

struct Existing {
    size: u64,
    stamp: u64,
}

impl Existing {
    /// Whether the file is as it was when it was read.
    fn same(&self, hit: &FileHit) -> bool {
        self.size == hit.size && self.stamp == nanos(hit.modified)
    }
}

/// What went wrong with an item.
enum Fault {
    /// Reading may work next time.
    Retry(String),
    /// The file itself is the problem.
    Broken(String),
}

/// What an update works with.
struct Target<'a> {
    writer: IndexWriter,
    fields: Fields,
    reader: DocumentReader,
    cancel: &'a AtomicBool,
    /// Collects the words of what is added, when wanted.
    words: Option<Mutex<HashSet<String>>>,
}

fn locked(e: tantivy::TantivyError) -> String {
    match e {
        tantivy::TantivyError::LockFailure(..) => {
            "the index is being updated by another program; try again when it has finished".into()
        }
        other => other.to_string(),
    }
}

/// The files of the locations, and what could not be listed.
type Listing = (Vec<FileHit>, Vec<Problem>);

impl WedjatIndex {
    fn container_kind(&self, path: &Path) -> Option<ContainerKind> {
        ContainerKind::for_path(path).filter(|k| wedjat_core::opens(&self.def.containers, *k))
    }

    /// Lists the files and folders the index covers (archive and mail entries excluded).
    /// `None` when cancelled.
    fn list_items(
        &self,
        criteria: SearchCriteria,
        cancel: &AtomicBool,
    ) -> Result<Option<Listing>, String> {
        let mut options = SearchOptions::default();
        options.containers.archives = false;
        options.containers.mail = false;
        options.documents.enabled = false;
        let search = wedjat_core::start(criteria, options)?;
        let mut hits = Vec::new();
        let mut errors = Vec::new();
        for event in search.events().iter() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            match event {
                wedjat_core::SearchEvent::Found(h) => {
                    if (!h.is_dir || self.def.include_folders) && !self.is_own(&h.path) {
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
        Ok(Some((hits, errors)))
    }

    fn criteria(&self) -> SearchCriteria {
        SearchCriteria {
            locations: self.def.locations.clone(),
            location_syntax: self.def.location_syntax,
            subfolders: true,
            file_name: self.def.file_names.clone(),
            file_name_type: ExprType::Wildcard,
            ..SearchCriteria::default()
        }
    }

    /// Files Wedjat itself changes all the time are not indexed: the index and the text cache.
    fn is_own(&self, path: &Path) -> bool {
        path_starts_with(path, &self.dir)
            || path_starts_with(path, &wedjat_core::paths::cache_dir())
            || path_starts_with(path, &wedjat_core::paths::data_dir().join("indexes"))
    }

    fn locations(&self) -> Result<wedjat_walk::Resolved, String> {
        let cwd = std::env::current_dir().unwrap_or_default();
        let mut r = wedjat_walk::resolve(&self.def.locations, &[], self.def.location_syntax, &cwd)?;
        r.rules = wedjat_core::policy::path_rules().clone();
        Ok(r)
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

    /// The size and time stored for one path.
    fn stored(&self, key: &str) -> Result<Option<Existing>, String> {
        let searcher = self.reader.searcher();
        let q = tantivy::query::TermQuery::new(
            Term::from_field_text(self.fields.path, key),
            tantivy::schema::IndexRecordOption::Basic,
        );
        let found = searcher
            .search(&q, &tantivy::collector::DocSetCollector)
            .map_err(|e| e.to_string())?;
        for addr in found {
            let doc: TantivyDocument = searcher.doc(addr).map_err(|e| e.to_string())?;
            let entry = doc
                .get_first(self.fields.container)
                .and_then(|v| v.as_str())
                .is_some_and(|c| !c.is_empty());
            if !entry {
                let n = |f| doc.get_first(f).and_then(|v| v.as_u64()).unwrap_or(0);
                return Ok(Some(Existing {
                    size: n(self.fields.size),
                    stamp: n(self.fields.stamp),
                }));
            }
        }
        Ok(None)
    }

    /// Queries for everything below a folder (and inside a container).
    fn below(&self, path: &Path) -> Vec<tantivy::query::InvertedIndexRangeQuery> {
        let key = path_key(path);
        let raw = format!("?raw:{}", raw_hex(path));
        // The character after a separator bounds the names that follow the separator.
        let mut ranges = Vec::new();
        if path.to_str().is_some() {
            ranges.push((format!("{key}/"), format!("{key}0")));
            ranges.push((format!("{key}\\"), format!("{key}]")));
        }
        let (slash, after) = if cfg!(windows) {
            ("005c", "005d")
        } else {
            ("2f", "30")
        };
        ranges.push((format!("{raw}{slash}"), format!("{raw}{after}")));
        ranges
            .into_iter()
            .map(|(a, b)| {
                tantivy::query::InvertedIndexRangeQuery::new(
                    Bound::Included(Term::from_field_text(self.fields.path, &a)),
                    Bound::Excluded(Term::from_field_text(self.fields.path, &b)),
                )
            })
            .collect()
    }

    /// Brings the index up to date with the files on disk. A rebuild that fails or is stopped
    /// leaves the index as it was.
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
        let _lock = lock(&self.dir)?;
        let before = self.status();
        if before.format_version > FORMAT_VERSION {
            return Err("the index was made by a newer version of Wedjat".into());
        }
        let documents = DocumentReader::new(&self.def.documents);
        let rebuild = mode == UpdateMode::Rebuild
            || self.needs_rebuild()
            || (before.ocr_missing && !documents.ocr_missing());
        let mut summary = UpdateSummary {
            rebuilt: rebuild,
            ..UpdateSummary::default()
        };
        // Left behind by an update that was interrupted.
        let current = self.unusable.is_none().then_some(before.generation);
        for g in generations(&self.dir) {
            if Some(g) != current {
                remove_data(&data_dir(&self.dir, g));
            }
        }
        progress(UpdateProgress {
            phase: "listing",
            done: 0,
            total: 0,
        });
        let Some((items, list_errors)) = self.list_items(self.criteria(), cancel)? else {
            summary.cancelled = true;
            summary.elapsed = started.elapsed();
            return Ok(summary);
        };
        let (existing, with_entries) = self.existing()?;

        // Places whose items must not be taken for deleted.
        let mut kept: Vec<PathBuf> = Vec::new();
        for (path, text) in list_errors {
            // Without a path, anything may be missing.
            kept.push(path.clone());
            summary.errors.push((path, text));
        }
        let had_items = before.items > 0;
        for root in self.locations()?.roots {
            let base = root.base;
            let missing = !base.exists();
            let empty = !missing
                && base.is_dir()
                && !items
                    .iter()
                    .any(|h| h.path != base && path_starts_with(&h.path, &base))
                && (self.unusable.is_some()
                    || existing
                        .keys()
                        .any(|k| key_path(k) != base && path_starts_with(&key_path(k), &base)));
            if had_items && rebuild && (missing || (empty && mode != UpdateMode::Rebuild)) {
                return Err(format!(
                    "{} {}, so the index was left as it is",
                    base.display(),
                    if missing {
                        "cannot be found"
                    } else {
                        "is empty now (is its drive connected?)"
                    }
                ));
            }
            if !rebuild && empty {
                summary.errors.push((
                    base.clone(),
                    "the folder is empty now (is its drive connected?); its items were kept in \
                     the index. Rebuild the index if they are really gone"
                        .into(),
                ));
            }
            if missing || empty {
                kept.push(base);
            }
        }

        if documents.ocr_missing() {
            summary.errors.push((
                self.dir.clone(),
                "text recognition is on, but the Tesseract program was not found".into(),
            ));
        }
        let ocr_missing = documents.ocr_missing();
        let next = generations(&self.dir)
            .into_iter()
            .chain([before.generation])
            .max()
            .unwrap_or(0)
            + 1;
        let new_data = data_dir(&self.dir, next);
        let (index, fields, data, generation) = if rebuild {
            let (index, fields) = create_data(&new_data, self.def.store_text)?;
            (index, fields, new_data.clone(), next)
        } else {
            (
                self.index.clone(),
                self.fields,
                self.data.clone(),
                before.generation,
            )
        };
        let nothing = (HashMap::new(), HashSet::new());
        let known = if rebuild {
            &nothing
        } else {
            &(existing, with_entries)
        };
        let result = self
            .fill(
                &index,
                fields,
                documents,
                &items,
                known,
                &kept,
                progress,
                cancel,
                &mut summary,
            )
            .and_then(|()| {
                if rebuild && summary.cancelled {
                    return Ok(None);
                }
                let reader = reader_of(&index)?;
                write_words(&reader, fields, &data)?;
                Ok(Some(reader))
            });
        let reader = match result {
            Ok(Some(reader)) => reader,
            other => {
                if rebuild {
                    drop(index);
                    remove_data(&new_data);
                }
                summary.elapsed = started.elapsed();
                return other.map(|_| summary);
            }
        };
        summary.elapsed = started.elapsed();
        self.save_status(&IndexStatus {
            format_version: FORMAT_VERSION,
            last_update: Some(SystemTime::now()),
            last_duration_ms: u64::try_from(summary.elapsed.as_millis()).unwrap_or(u64::MAX),
            items: reader.searcher().num_docs(),
            errors: summary.errors.len() as u64,
            last_error: summary
                .errors
                .first()
                .map(|(p, e)| format!("{}: {e}", p.display())),
            generation,
            incomplete: summary.cancelled,
            ocr_missing,
            settings: self.def.reading_settings(),
        })?;
        let old = std::mem::replace(&mut self.data, data);
        self.reader = reader;
        self.index = index;
        self.fields = fields;
        self.unusable = None;
        self.forget_words();
        if rebuild {
            if before.format_version < 2 {
                remove_old_layout(&self.dir);
            } else if old != self.data {
                remove_data(&old);
            }
        }
        Ok(summary)
    }

    /// Reads new and changed items into the index and takes out what is gone.
    #[allow(clippy::too_many_arguments)]
    fn fill(
        &self,
        index: &Index,
        f: Fields,
        documents: DocumentReader,
        items: &[FileHit],
        (existing, with_entries): &(HashMap<String, Existing>, HashSet<String>),
        kept: &[PathBuf],
        progress: &(dyn Fn(UpdateProgress) + Sync),
        cancel: &AtomicBool,
        summary: &mut UpdateSummary,
    ) -> Result<(), String> {
        let target = Target {
            writer: index.writer(WRITER_HEAP).map_err(locked)?,
            fields: f,
            reader: documents,
            cancel,
            words: None,
        };
        let writer = &target.writer;
        let (added, updated) = (AtomicU64::new(0), AtomicU64::new(0));
        let mut work: Vec<(&FileHit, bool)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::with_capacity(items.len());
        for hit in items {
            let key = path_key(&hit.path);
            match existing.get(&key) {
                Some(e) if e.same(hit) => summary.unchanged += 1,
                Some(_) => work.push((hit, false)),
                None => work.push((hit, true)),
            }
            seen.insert(key);
        }
        let is_kept = |key: &str| {
            let p = key_path(key);
            kept.iter()
                .any(|k| k.as_os_str().is_empty() || path_starts_with(&p, k))
        };
        // Items that are gone.
        for path in existing.keys() {
            if !seen.contains(path) && !is_kept(path) {
                writer.delete_term(Term::from_field_text(f.path, path));
                writer.delete_term(Term::from_field_text(f.container, path));
                summary.removed += 1;
            }
        }
        // Entries of containers that are gone, or that are no longer opened.
        for c in with_entries {
            let gone = !seen.contains(c) && !is_kept(c);
            if gone || self.container_kind(&key_path(c)).is_none() {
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
                    while !cancel.load(Ordering::Relaxed) {
                        let i = next.fetch_add(1, Ordering::Relaxed) as usize;
                        let Some((hit, new)) = work.get(i) else {
                            return;
                        };
                        match self.index_item(&target, hit) {
                            Ok(()) => {}
                            Err(e) => {
                                if let Ok(mut v) = errors.lock() {
                                    v.push((hit.path.clone(), e));
                                }
                            }
                        }
                        if !cancel.load(Ordering::Relaxed) {
                            let n = if *new { &added } else { &updated };
                            n.fetch_add(1, Ordering::Relaxed);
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
        summary.added = added.into_inner();
        summary.updated = updated.into_inner();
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
        let mut writer = target.writer;
        writer.commit().map_err(|e| e.to_string())?;
        writer.wait_merging_threads().map_err(|e| e.to_string())
    }

    /// Re-reads the given paths (after changes were seen on disk): changed files are indexed
    /// again, deleted files and folders are removed. Paths outside the index, and files that
    /// did not change, are ignored; when nothing is left to do, nothing is written.
    pub fn update_paths(&mut self, paths: &[PathBuf]) -> Result<UpdateSummary, String> {
        if wedjat_core::policy::policy().disable_indexing {
            return Err("indexing is turned off by your administrator".into());
        }
        let started = Instant::now();
        let mut summary = UpdateSummary::default();
        if self.needs_rebuild() {
            return Err("the index must be updated completely first".into());
        }
        let _lock = lock(&self.dir)?;
        let resolved = self.locations()?;
        let names = wedjat_match::NameMatcher::new(
            &self.def.file_names,
            ExprType::Wildcard,
            wedjat_expr::wildcard::WildcardOptions {
                case_sensitive: false,
            },
            &wedjat_match::TextMatchOptions::default(),
            None,
        )?;
        let never = AtomicBool::new(false);
        let mut errors: Vec<Problem> = Vec::new();
        let mut read: Vec<FileHit> = Vec::new();
        let mut gone: Vec<PathBuf> = Vec::new();
        let mut seen = HashSet::new();
        for path in paths {
            if !seen.insert(path.clone()) || self.is_own(path) {
                continue;
            }
            match std::fs::metadata(path) {
                Ok(meta) => {
                    let is_dir = meta.is_dir();
                    let hit = FileHit {
                        path: path.clone(),
                        name: path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        folder: path.parent().map(Path::to_path_buf).unwrap_or_default(),
                        is_dir,
                        size: if is_dir { 0 } else { meta.len() },
                        modified: meta.modified().ok(),
                        created: meta.created().ok(),
                        ..FileHit::default()
                    };
                    let known = self.stored(&path_key(path))?;
                    if is_dir && known.is_none() && resolved.may_hold(path) {
                        // A new or renamed folder: look at what is in it.
                        let criteria = SearchCriteria {
                            locations: format!("\"{}\"", path.display()),
                            location_syntax: wedjat_core::LocationSyntax::Plain,
                            ..self.criteria()
                        };
                        if let Some((hits, _)) = self.list_items(criteria, &never)? {
                            for h in hits {
                                if resolved.accepts(&h.path, h.is_dir, true)
                                    && !self.stored(&path_key(&h.path))?.is_some_and(|e| e.same(&h))
                                    && seen.insert(h.path.clone())
                                {
                                    read.push(h);
                                }
                            }
                        }
                    }
                    let wanted = resolved.accepts(path, is_dir, true)
                        && names.is_match(&hit.name)
                        && (meta.is_file() || (is_dir && self.def.include_folders));
                    if wanted && !known.is_some_and(|e| e.same(&hit)) {
                        read.push(hit);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // With its whole location gone, a drive was probably disconnected.
                    let root_there = resolved
                        .roots
                        .iter()
                        .any(|r| path_starts_with(path, &r.base) && r.base.exists());
                    if root_there
                        && (self.stored(&path_key(path))?.is_some() || self.has_below(path)?)
                    {
                        gone.push(path.clone());
                    }
                }
                Err(e) => errors.push((path.clone(), e.to_string())),
            }
        }
        if !read.is_empty() || !gone.is_empty() {
            let target = Target {
                writer: self
                    .index
                    .writer_with_num_threads(1, SMALL_HEAP)
                    .map_err(locked)?,
                fields: self.fields,
                reader: DocumentReader::new(&self.def.documents),
                cancel: &never,
                words: Some(Mutex::new(HashSet::new())),
            };
            for path in &gone {
                let key = path_key(path);
                for field in [self.fields.path, self.fields.container] {
                    target
                        .writer
                        .delete_term(Term::from_field_text(field, &key));
                }
                for q in self.below(path) {
                    target
                        .writer
                        .delete_query(Box::new(q))
                        .map_err(|e| e.to_string())?;
                }
                summary.removed += 1;
            }
            for hit in &read {
                match self.index_item(&target, hit) {
                    Ok(()) => summary.updated += 1,
                    Err(e) => errors.push((hit.path.clone(), e)),
                }
            }
            let mut writer = target.writer;
            writer.commit().map_err(|e| e.to_string())?;
            writer.wait_merging_threads().map_err(|e| e.to_string())?;
            self.reader.reload().map_err(|e| e.to_string())?;
            self.add_words(
                target
                    .words
                    .and_then(|w| w.into_inner().ok())
                    .unwrap_or_default(),
            )?;
            let mut status = self.status();
            status.items = self.item_count();
            status.last_update = Some(SystemTime::now());
            self.save_status(&status)?;
        }
        summary.errors = errors;
        summary.elapsed = started.elapsed();
        Ok(summary)
    }

    fn has_below(&self, path: &Path) -> Result<bool, String> {
        let searcher = self.reader.searcher();
        for q in self.below(path) {
            if searcher
                .search(&q, &tantivy::collector::Count)
                .map_err(|e| e.to_string())?
                > 0
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Adds one file or folder (and, for archives and mail files, all their entries) in place
    /// of what the index had for it. A crash while reading affects only this item.
    fn index_item(&self, t: &Target, hit: &FileHit) -> Result<(), String> {
        let f = t.fields;
        let key = path_key(&hit.path);
        let read = || self.read_item(t, hit, &key);
        let (text, state, fault) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
            .unwrap_or_else(|_| {
                let e = Fault::Broken("not read because of an internal error".into());
                (None, STATE_UNREAD, Some(e))
            });
        if t.cancel.load(Ordering::Relaxed) {
            // Perhaps half read. Without the file's own record it is read again next time.
            t.writer.delete_term(Term::from_field_text(f.path, &key));
            t.writer
                .delete_term(Term::from_field_text(f.container, &key));
            return Ok(());
        }
        let mut doc = base_doc(&f, hit, &key, state);
        if let Some(text) = &text {
            t.add_text(&mut doc, text);
        }
        // A size and time that match no file make the next update read it again.
        let retry = matches!(fault, Some(Fault::Retry(_)));
        doc.add_u64(f.stamp, if retry { 1 } else { nanos(hit.modified) });
        t.writer.delete_term(Term::from_field_text(f.path, &key));
        t.writer.add_document(doc).map_err(|e| e.to_string())?;
        match fault {
            Some(Fault::Retry(e) | Fault::Broken(e)) => Err(e),
            None => Ok(()),
        }
    }

    /// Reads an item's text, and adds the entries of a container.
    fn read_item(
        &self,
        t: &Target,
        hit: &FileHit,
        key: &str,
    ) -> (Option<String>, u64, Option<Fault>) {
        let f = t.fields;
        t.writer
            .delete_term(Term::from_field_text(f.container, key));
        if hit.is_dir {
            return (None, STATE_WORDS, None);
        }
        let max = self.def.max_file_bytes;
        let mut fault = None;
        if self.container_kind(&hit.path).is_some() {
            let mut unread = 0u64;
            let mut first = None;
            let mut add = |e: wedjat_core::EntryText| {
                let entry_hit = FileHit {
                    path: e.path.clone(),
                    name: e.name.clone(),
                    is_dir: e.is_dir,
                    size: e.size,
                    modified: e.modified,
                    ..FileHit::default()
                };
                let too_large = e.size > max;
                let state = if e.is_dir {
                    STATE_WORDS
                } else if e.binary {
                    STATE_BINARY
                } else if too_large || e.problem.is_some() || e.text.is_none() {
                    STATE_UNREAD
                } else {
                    text_state(Path::new(&e.name), e.text.as_deref().unwrap_or(""))
                };
                if let Some(p) = &e.problem {
                    unread += 1;
                    first.get_or_insert_with(|| format!("{}: {p}", e.name));
                }
                let mut d = base_doc(&f, &entry_hit, &path_key(&e.path), state);
                d.add_u64(f.stamp, nanos(e.modified));
                d.add_text(f.container, key);
                d.add_text(
                    f.chain,
                    serde_json::to_string(&e.source.chain).unwrap_or_default(),
                );
                if self.def.content
                    && !too_large
                    && let Some(text) = &e.text
                {
                    t.add_text(&mut d, text);
                }
                let _ = t.writer.add_document(d);
            };
            let r = wedjat_core::for_each_entry(
                &hit.path,
                &self.def.containers,
                &self.def.documents,
                &|| t.cancel.load(Ordering::Relaxed),
                &mut add,
            );
            if let Some(p) = first {
                fault = Some(Fault::Broken(format!(
                    "{unread} item(s) in it could not be read; first: {p}"
                )));
            }
            if let Err(e) = r {
                fault = Some(Fault::Broken(e));
            }
        }
        if !self.def.content {
            return (None, STATE_WORDS, fault);
        }
        if hit.size > max {
            return (None, STATE_UNREAD, fault);
        }
        match file_text(&hit.path, &t.reader) {
            Ok(Some(text)) => {
                let state = text_state(&hit.path, &text);
                (Some(text), state, fault)
            }
            Ok(None) => (None, STATE_BINARY, fault),
            Err(e) => (None, STATE_UNREAD, Some(e)),
        }
    }
}

/// The index drops words longer than this; a file with one is not completely in the index.
const LONGEST_WORD: usize = tantivy::tokenizer::MAX_TOKEN_LEN;

fn text_state(path: &Path, text: &str) -> u64 {
    // A picture without words in its metadata is like any other binary file.
    if text.trim().is_empty()
        && wedjat_core::DocumentFormat::for_path(path)
            == Some(wedjat_core::DocumentFormat::ImageMetadata)
    {
        STATE_BINARY
    } else if text.len() > LONGEST_WORD
        && text
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.len() > LONGEST_WORD / 2)
    {
        STATE_UNREAD
    } else {
        STATE_WORDS
    }
}

impl Target<'_> {
    fn add_text(&self, doc: &mut TantivyDocument, text: &str) {
        doc.add_text(self.fields.body, text);
        if let Some(words) = &self.words {
            // Split and folded as the index does it.
            let new: HashSet<String> = text
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty() && w.len() <= LONGEST_WORD)
                .map(|w| w.chars().flat_map(char::to_lowercase).collect())
                .collect();
            if let Ok(mut w) = words.lock() {
                w.extend(new);
            }
        }
    }
}

/// The fields every item has, except its stamp.
fn base_doc(f: &Fields, hit: &FileHit, key: &str, state: u64) -> TantivyDocument {
    let mut doc = TantivyDocument::default();
    doc.add_text(f.path, key);
    doc.add_text(f.name, &hit.name);
    if let Some((_, ext)) = hit.name.rsplit_once('.') {
        doc.add_text(f.ext, ext.to_lowercase());
    }
    doc.add_u64(f.is_dir, u64::from(hit.is_dir));
    doc.add_u64(f.size, hit.size);
    doc.add_u64(f.state, state);
    if let Some(d) = date(hit.modified) {
        doc.add_date(f.modified, d);
    }
    if let Some(d) = date(hit.created) {
        doc.add_date(f.created, d);
    }
    doc
}

/// The text of a file on disk: documents (and pictures, with text recognition) through their
/// reader, other files decoded unless they look binary (`None`).
fn file_text(path: &Path, reader: &DocumentReader) -> Result<Option<String>, Fault> {
    use std::io::Read;
    let retry = |e: std::io::Error| Fault::Retry(format!("cannot read file: {e}"));
    let mut file = std::fs::File::open(path).map_err(retry)?;
    if reader.reads(path) {
        drop(file);
        return reader.text(path).map(Some).map_err(Fault::Broken);
    }
    let mut bytes = Vec::new();
    // Enough to tell binary files without reading them whole.
    (&mut file)
        .take(256 * 1024)
        .read_to_end(&mut bytes)
        .map_err(retry)?;
    if wedjat_match::encoding::is_binary(&bytes) {
        return Ok(None);
    }
    file.read_to_end(&mut bytes).map_err(retry)?;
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
