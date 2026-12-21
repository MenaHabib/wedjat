// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Wedjat indexes. An index records the names, sizes, dates and words of the files under its
//! locations, so searches can find candidate files without reading every file. Searches then
//! check each candidate with the normal search engine, so indexed and unindexed searches give
//! the same results; an index only makes them faster.
//!
//! An index lives in a folder: `wedjat-index.json` (its definition), `wedjat-index-status.json`
//! (the last update) and `data/` (the index itself).

mod build;
pub mod query;
pub mod registry;
pub mod watch;

pub use build::{UpdateMode, UpdateProgress, UpdateSummary};
pub use query::QuickHit;
pub use registry::{Group, IndexEntry, PathMap, Registry};

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tantivy::schema::{
    FAST, INDEXED, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions,
};
use tantivy::tokenizer::{LowerCaser, SimpleTokenizer, TextAnalyzer};
use tantivy::{Index, IndexReader, ReloadPolicy};
use wedjat_core::{ContainerOptions, DocumentOptions, LocationSyntax};

const DEF_FILE: &str = "wedjat-index.json";
const STATUS_FILE: &str = "wedjat-index-status.json";
const DATA_DIR: &str = "data";
/// Sorted list of the distinct words in the index, one per line, for fast lookups of words
/// containing, starting or ending with a given text.
const WORDS_FILE: &str = "words.txt";
const TOKENIZER: &str = "wedjat";

/// Version of the on-disk layout; an index of another version is rebuilt.
pub const FORMAT_VERSION: u32 = 1;

/// What an index covers and how.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexDef {
    pub name: String,
    /// Locations, in the same syntax as a search's locations (`;`-separated, `!` exclusions,
    /// `folder:` and `skip:` filters).
    pub locations: String,
    pub location_syntax: LocationSyntax,
    /// File-name patterns to include (wildcards, `;`-separated); empty = all files.
    pub file_names: String,
    /// Index the words in files; when false only names, sizes and dates are indexed.
    pub content: bool,
    /// Keep a copy of each file's text in the index (larger; allows previews when the files
    /// cannot be reached).
    pub store_text: bool,
    /// Files larger than this are indexed by name only.
    pub max_file_bytes: u64,
    pub include_folders: bool,
    pub documents: DocumentOptions,
    /// Archives and mail files: which are opened, how deep, attachments.
    pub containers: ContainerOptions,
    /// Update every this many minutes while Wedjat is open (0 = no schedule).
    pub schedule_minutes: u32,
    /// Watch the locations for changes while Wedjat is open.
    pub watch: bool,
}

impl Default for IndexDef {
    fn default() -> Self {
        IndexDef {
            name: String::new(),
            locations: String::new(),
            location_syntax: LocationSyntax::Plain,
            file_names: String::new(),
            content: true,
            store_text: false,
            max_file_bytes: 100 * 1024 * 1024,
            include_folders: true,
            documents: DocumentOptions::default(),
            containers: ContainerOptions::default(),
            schedule_minutes: 0,
            watch: false,
        }
    }
}

/// The result of the last update.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexStatus {
    pub format_version: u32,
    pub last_update: Option<SystemTime>,
    pub last_duration_ms: u64,
    pub items: u64,
    pub errors: u64,
    pub last_error: Option<String>,
}

/// The fields of an index.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Fields {
    pub path: tantivy::schema::Field,
    pub name: tantivy::schema::Field,
    pub ext: tantivy::schema::Field,
    pub is_dir: tantivy::schema::Field,
    pub size: tantivy::schema::Field,
    pub modified: tantivy::schema::Field,
    pub created: tantivy::schema::Field,
    /// Modification time in nanoseconds, for change detection.
    pub stamp: tantivy::schema::Field,
    /// For entries of archives and mail files: the container file.
    pub container: tantivy::schema::Field,
    /// For entries: the chain of paths inside the container(s), as JSON.
    pub chain: tantivy::schema::Field,
    pub body: tantivy::schema::Field,
}

fn schema(store_text: bool) -> (Schema, Fields) {
    let mut b = Schema::builder();
    let words = TextFieldIndexing::default()
        .set_tokenizer(TOKENIZER)
        .set_index_option(IndexRecordOption::WithFreqsAndPositions);
    let mut body_opts = TextOptions::default().set_indexing_options(words.clone());
    if store_text {
        body_opts = body_opts.set_stored();
    }
    let name_opts = TextOptions::default()
        .set_indexing_options(words)
        .set_stored();
    let fields = Fields {
        path: b.add_text_field("path", STRING | STORED),
        name: b.add_text_field("name", name_opts),
        ext: b.add_text_field("ext", STRING),
        is_dir: b.add_u64_field("is_dir", INDEXED | STORED),
        size: b.add_u64_field("size", INDEXED | FAST | STORED),
        modified: b.add_date_field("modified", INDEXED | FAST | STORED),
        created: b.add_date_field("created", INDEXED | FAST | STORED),
        stamp: b.add_u64_field("stamp", STORED),
        container: b.add_text_field("container", STRING | STORED),
        chain: b.add_text_field("chain", STORED),
        body: b.add_text_field("body", body_opts),
    };
    (b.build(), fields)
}

fn fields_of(schema: &Schema) -> Result<Fields, String> {
    let f = |n: &str| {
        schema
            .get_field(n)
            .map_err(|e| format!("index field {n}: {e}"))
    };
    Ok(Fields {
        path: f("path")?,
        name: f("name")?,
        ext: f("ext")?,
        is_dir: f("is_dir")?,
        size: f("size")?,
        modified: f("modified")?,
        created: f("created")?,
        stamp: f("stamp")?,
        container: f("container")?,
        chain: f("chain")?,
        body: f("body")?,
    })
}

/// Words are runs of letters and digits, compared in lower case. Long words are kept (a search
/// for part of a long word must still find it).
fn register_tokenizer(index: &Index) {
    index.tokenizers().register(
        TOKENIZER,
        TextAnalyzer::builder(SimpleTokenizer::default())
            .filter(LowerCaser)
            .build(),
    );
}

/// An open index.
pub struct WedjatIndex {
    pub dir: PathBuf,
    pub def: IndexDef,
    pub(crate) index: Index,
    pub(crate) fields: Fields,
    pub(crate) reader: IndexReader,
    /// The word list, loaded on first use.
    pub(crate) words: std::sync::Mutex<Option<std::sync::Arc<String>>>,
}

fn reader_of(index: &Index) -> Result<IndexReader, String> {
    index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()
        .map_err(|e| e.to_string())
}

fn create_data(dir: &Path, store_text: bool) -> Result<(Index, Fields), String> {
    let data = dir.join(DATA_DIR);
    if data.exists() {
        std::fs::remove_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    }
    std::fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    let (schema, fields) = schema(store_text);
    let index = Index::create_in_dir(&data, schema).map_err(|e| e.to_string())?;
    register_tokenizer(&index);
    Ok((index, fields))
}

impl WedjatIndex {
    /// Creates a new, empty index in `dir`.
    pub fn create(dir: &Path, def: IndexDef) -> Result<Self, String> {
        if dir.join(DEF_FILE).exists() {
            return Err(format!("{}: an index already exists there", dir.display()));
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let (index, fields) = create_data(dir, def.store_text)?;
        let reader = reader_of(&index)?;
        let me = WedjatIndex {
            dir: dir.to_path_buf(),
            def,
            index,
            fields,
            reader,
            words: std::sync::Mutex::new(None),
        };
        me.save_def()?;
        me.save_status(&IndexStatus {
            format_version: FORMAT_VERSION,
            ..IndexStatus::default()
        })?;
        Ok(me)
    }

    /// Opens the index in `dir`.
    pub fn open(dir: &Path) -> Result<Self, String> {
        let def_path = dir.join(DEF_FILE);
        let text = std::fs::read_to_string(&def_path)
            .map_err(|e| format!("{}: not an index ({e})", dir.display()))?;
        let def: IndexDef =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", def_path.display()))?;
        let data = dir.join(DATA_DIR);
        let index = Index::open_in_dir(&data).map_err(|e| format!("{}: {e}", data.display()))?;
        register_tokenizer(&index);
        let fields = fields_of(&index.schema())?;
        let reader = reader_of(&index)?;
        Ok(WedjatIndex {
            dir: dir.to_path_buf(),
            def,
            index,
            fields,
            reader,
            words: std::sync::Mutex::new(None),
        })
    }

    /// Writes the definition. A changed `store_text` takes effect at the next rebuild.
    pub fn save_def(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.def).map_err(|e| e.to_string())?;
        let path = self.dir.join(DEF_FILE);
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn status(&self) -> IndexStatus {
        std::fs::read_to_string(self.dir.join(STATUS_FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub(crate) fn save_status(&self, s: &IndexStatus) -> Result<(), String> {
        let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
        let path = self.dir.join(STATUS_FILE);
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Whether the stored layout matches this version and the definition (otherwise the next
    /// update rebuilds the index).
    pub fn needs_rebuild(&self) -> bool {
        let stored_text = self
            .index
            .schema()
            .get_field_entry(self.fields.body)
            .is_stored();
        self.status().format_version != FORMAT_VERSION || stored_text != self.def.store_text
    }

    /// Number of items (files, folders and container entries) in the index.
    pub fn item_count(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    /// Size of the index on disk, in bytes.
    pub fn size_on_disk(&self) -> u64 {
        fn walk(p: &Path) -> u64 {
            std::fs::read_dir(p)
                .map(|rd| {
                    rd.filter_map(Result::ok)
                        .map(|e| match e.metadata() {
                            Ok(m) if m.is_dir() => walk(&e.path()),
                            Ok(m) => m.len(),
                            Err(_) => 0,
                        })
                        .sum()
                })
                .unwrap_or(0)
        }
        walk(&self.dir)
    }
}

impl WedjatIndex {
    /// Writes the list of distinct words (after an update) and forgets the loaded copy.
    pub(crate) fn write_words(&self) -> Result<(), String> {
        let searcher = self.reader.searcher();
        let mut words: Vec<Vec<u8>> = Vec::new();
        for segment in searcher.segment_readers() {
            let inverted = segment
                .inverted_index(self.fields.body)
                .map_err(|e| e.to_string())?;
            let mut stream = inverted.terms().stream().map_err(|e| e.to_string())?;
            while stream.advance() {
                words.push(stream.key().to_vec());
            }
        }
        words.sort_unstable();
        words.dedup();
        let mut out = Vec::with_capacity(words.iter().map(|w| w.len() + 1).sum::<usize>() + 1);
        out.push(b'\n');
        for w in &words {
            out.extend_from_slice(w);
            out.push(b'\n');
        }
        let path = self.dir.join(WORDS_FILE);
        let tmp = self.dir.join(format!("{WORDS_FILE}.tmp"));
        std::fs::write(&tmp, &out).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Ok(mut w) = self.words.lock() {
            *w = None;
        }
        Ok(())
    }

    /// The word list (`None` when it has not been written yet).
    pub(crate) fn word_list(&self) -> Option<std::sync::Arc<String>> {
        let mut guard = self.words.lock().ok()?;
        if guard.is_none() {
            let text = std::fs::read(self.dir.join(WORDS_FILE)).ok()?;
            *guard = Some(std::sync::Arc::new(
                String::from_utf8_lossy(&text).into_owned(),
            ));
        }
        guard.clone()
    }
}

/// Deletes an index folder's files (definition, status and data). Other files are left alone.
pub fn delete_index_files(dir: &Path) -> Result<(), String> {
    for f in [DEF_FILE, STATUS_FILE, WORDS_FILE] {
        let p = dir.join(f);
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    let data = dir.join(DATA_DIR);
    if data.exists() {
        std::fs::remove_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    }
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

/// Whether `dir` holds an index.
pub fn is_index_dir(dir: &Path) -> bool {
    dir.join(DEF_FILE).is_file()
}

pub(crate) fn nanos(t: Option<SystemTime>) -> u64 {
    t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

pub(crate) fn date(t: Option<SystemTime>) -> Option<tantivy::DateTime> {
    let d = t?.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some(tantivy::DateTime::from_timestamp_secs(
        i64::try_from(d.as_secs()).ok()?,
    ))
}
