// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Wedjat indexes. An index records the names, sizes, dates and words of the files under its
//! locations, so searches can find candidate files without reading every file. Searches then
//! check each candidate with the normal search engine, so every result is real.
//!
//! An index knows the files as they were at its last update, and has no words for files it
//! could not read, that are over its size limit, or that hold binary data. Searches say when
//! something was left out for such a reason (see [`query::start_search`]).
//!
//! An index lives in a folder: `wedjat-index.json` (its definition), `wedjat-index-status.json`
//! (the last update) and `wedjat-index-data-N` (the index itself; a rebuild makes a new one and
//! replaces the old one only when it is complete). Other files there are never touched.

mod build;
pub mod query;
pub mod registry;
pub mod watch;

pub use build::{UpdateMode, UpdateProgress, UpdateSummary};
pub use query::{QuickHit, start_search};
pub use registry::{Group, IndexEntry, PathMap, Registry};

use serde::{Deserialize, Serialize};
use std::fs::File;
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
const LOCK_FILE: &str = "wedjat-index.lock";
const DATA_PREFIX: &str = "wedjat-index-data-";
/// Sorted list of the distinct words in the index, one per line, for fast lookups of words
/// containing, starting or ending with a given text. Kept with the data. It may hold words
/// that are no longer in any file.
const WORDS_FILE: &str = "wedjat-words.txt";
/// Folder and word list of the first layout.
const OLD_DATA_DIR: &str = "data";
const OLD_WORDS_FILE: &str = "words.txt";
const TOKENIZER: &str = "wedjat";

/// Version of the on-disk layout; an index of another version is rebuilt.
pub const FORMAT_VERSION: u32 = 2;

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

impl IndexDef {
    /// The settings that decide what is stored for a file. When they change, files that did not
    /// change must be read again.
    fn reading_settings(&self) -> String {
        let mut documents = self.documents.clone();
        documents.cache = false;
        documents.cache_dir = None;
        documents.isolate = false;
        documents.timeout_secs = 0;
        documents.ocr.cache = false;
        documents.ocr.tesseract = None;
        documents.ocr.timeout_secs = 0;
        serde_json::json!([
            wedjat_core::READERS_VERSION,
            self.content,
            self.store_text,
            self.max_file_bytes,
            documents,
            self.containers,
        ])
        .to_string()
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
    /// Number of the folder that holds the data.
    pub generation: u64,
    /// The last update was stopped before it had read everything.
    pub incomplete: bool,
    /// Text recognition was wanted, but the Tesseract program was not found.
    pub ocr_missing: bool,
    /// The settings the files were read with.
    pub settings: String,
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
    /// Whether the item's words are in the index (`STATE_…`).
    pub state: tantivy::schema::Field,
}

/// All words are in the index (or the item has no contents, like a folder).
pub(crate) const STATE_WORDS: u64 = 0;
/// Binary data: its words are not in the index.
pub(crate) const STATE_BINARY: u64 = 1;
/// Over the size limit, or not (completely) readable.
pub(crate) const STATE_UNREAD: u64 = 2;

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
        state: b.add_u64_field("state", INDEXED | STORED),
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
        state: f("state")?,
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
    /// Where the data is.
    pub(crate) data: PathBuf,
    /// Why there is no usable data, if so; the next update builds it.
    pub(crate) unusable: Option<String>,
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

/// Creates empty data in a new folder.
fn create_data(data: &Path, store_text: bool) -> Result<(Index, Fields), String> {
    std::fs::create_dir(data).map_err(|e| format!("{}: {e}", data.display()))?;
    let (schema, fields) = schema(store_text);
    let index = Index::create_in_dir(data, schema).map_err(|e| e.to_string())?;
    register_tokenizer(&index);
    Ok((index, fields))
}

fn data_dir(dir: &Path, generation: u64) -> PathBuf {
    dir.join(format!("{DATA_PREFIX}{generation}"))
}

/// The numbers of the data folders in `dir`.
fn generations(dir: &Path) -> Vec<u64> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_prefix(DATA_PREFIX)?
                .parse()
                .ok()
        })
        .collect()
}

/// Whether a file in a data folder was made by the index (and may be deleted with it).
fn is_data_file(name: &str) -> bool {
    matches!(
        name,
        "meta.json" | ".managed.json" | ".tantivy-writer.lock" | ".tantivy-meta.lock"
    ) || name.starts_with(WORDS_FILE)
        || name.starts_with(".tmp")
        || name
            .split_once('.')
            .is_some_and(|(id, _)| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Deletes the index's own files in a data folder, and the folder if nothing else is in it.
fn remove_data(data: &Path) {
    if !std::fs::symlink_metadata(data).is_ok_and(|m| m.is_dir()) {
        return;
    }
    for e in std::fs::read_dir(data).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_file())
            && is_data_file(&e.file_name().to_string_lossy())
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let _ = std::fs::remove_dir(data);
}

/// Makes sure only one program changes an index at a time. Released when dropped.
pub(crate) struct Lock(#[allow(dead_code)] File);

fn lock(dir: &Path) -> Result<Lock, String> {
    let path = dir.join(LOCK_FILE);
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    match file.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => Err(
            "the index is being updated by another program; try again when it has finished".into(),
        ),
        // Some network drives have no locks; the index library's own lock still applies.
        Ok(()) | Err(std::fs::TryLockError::Error(_)) => Ok(Lock(file)),
    }
}

impl WedjatIndex {
    /// Creates a new, empty index in `dir`.
    pub fn create(dir: &Path, def: IndexDef) -> Result<Self, String> {
        if dir.join(DEF_FILE).exists() {
            return Err(format!("{}: an index already exists there", dir.display()));
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        #[cfg(unix)]
        if dir.starts_with(wedjat_core::paths::data_dir()) {
            // An index holds words of the user's files: it is as private as they are.
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let _lock = lock(dir)?;
        let generation = generations(dir).into_iter().max().unwrap_or(0) + 1;
        let data = data_dir(dir, generation);
        let (index, fields) = create_data(&data, def.store_text)?;
        let reader = reader_of(&index)?;
        let me = WedjatIndex {
            dir: dir.to_path_buf(),
            index,
            fields,
            reader,
            data,
            unusable: None,
            words: std::sync::Mutex::new(None),
            def,
        };
        me.save_status(&IndexStatus {
            format_version: FORMAT_VERSION,
            generation,
            incomplete: true,
            settings: me.def.reading_settings(),
            ..IndexStatus::default()
        })?;
        me.save_def()?;
        Ok(me)
    }

    /// Opens the index in `dir`. An index whose data is damaged or from an earlier version can
    /// be opened too; its next update builds it anew.
    pub fn open(dir: &Path) -> Result<Self, String> {
        let def_path = dir.join(DEF_FILE);
        let text = std::fs::read_to_string(&def_path)
            .map_err(|e| format!("{}: not an index ({e})", dir.display()))?;
        let def: IndexDef =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", def_path.display()))?;
        let open_data = || -> Result<(Index, Fields, PathBuf), String> {
            let status = read_status(dir);
            if status.format_version < FORMAT_VERSION {
                return Err("it was made by an earlier version of Wedjat".into());
            }
            if status.format_version > FORMAT_VERSION {
                return Err("it was made by a newer version of Wedjat".into());
            }
            let data = data_dir(dir, status.generation);
            let index =
                Index::open_in_dir(&data).map_err(|e| format!("{}: {e}", data.display()))?;
            register_tokenizer(&index);
            let fields = fields_of(&index.schema())?;
            Ok((index, fields, data))
        };
        // Another program may be replacing the data at this moment.
        let opened = open_data().or_else(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            open_data()
        });
        let (index, fields, data, unusable) = match opened {
            Ok((i, f, d)) => (i, f, d, None),
            Err(e) => {
                let (schema, fields) = schema(def.store_text);
                let index = Index::create_in_ram(schema);
                register_tokenizer(&index);
                (index, fields, PathBuf::new(), Some(e))
            }
        };
        let reader = reader_of(&index)?;
        Ok(WedjatIndex {
            dir: dir.to_path_buf(),
            def,
            index,
            fields,
            reader,
            data,
            unusable,
            words: std::sync::Mutex::new(None),
        })
    }

    /// Writes the definition. Changes take effect at the next update.
    pub fn save_def(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.def).map_err(|e| e.to_string())?;
        wedjat_core::paths::write_atomic(&self.dir.join(DEF_FILE), text.as_bytes())
    }

    pub fn status(&self) -> IndexStatus {
        read_status(&self.dir)
    }

    pub(crate) fn save_status(&self, s: &IndexStatus) -> Result<(), String> {
        let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
        wedjat_core::paths::write_atomic(&self.dir.join(STATUS_FILE), text.as_bytes())
    }

    /// Why the index cannot be searched until it has been updated, if so.
    pub fn problem(&self) -> Option<&str> {
        self.unusable.as_deref()
    }

    /// Whether the data doesn't fit this version or the index's settings (the next update then
    /// reads everything again).
    pub fn needs_rebuild(&self) -> bool {
        self.unusable.is_some() || self.status().settings != self.def.reading_settings()
    }

    /// Number of items (files, folders and container entries) in the index.
    pub fn item_count(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    /// Size of the index on disk, in bytes.
    pub fn size_on_disk(&self) -> u64 {
        std::fs::read_dir(&self.data)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum()
    }
}

fn read_status(dir: &Path) -> IndexStatus {
    std::fs::read_to_string(dir.join(STATUS_FILE))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Writes the list of distinct words of an index into its data folder.
pub(crate) fn write_words(reader: &IndexReader, fields: Fields, data: &Path) -> Result<(), String> {
    let searcher = reader.searcher();
    let mut words: Vec<Vec<u8>> = Vec::new();
    for segment in searcher.segment_readers() {
        let inverted = segment
            .inverted_index(fields.body)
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
    wedjat_core::paths::write_atomic(&data.join(WORDS_FILE), &out)
}

/// Whether the word list (sorted, one word per line) has `word`.
pub(crate) fn has_word(list: &str, word: &str) -> bool {
    let bytes = list.as_bytes();
    // Positions of line breaks before the first and after the last word still possible.
    let (mut lo, mut hi) = (0usize, bytes.len().saturating_sub(1));
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let start = memchr::memrchr(b'\n', &bytes[lo..=mid]).map_or(lo, |i| lo + i) + 1;
        let end = memchr::memchr(b'\n', &bytes[start..]).map_or(bytes.len(), |i| start + i);
        match bytes[start..end].cmp(word.as_bytes()) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => lo = end,
            std::cmp::Ordering::Greater => hi = start - 1,
        }
    }
    false
}

impl WedjatIndex {
    /// Adds words to the word list. Nothing is written when it has them all.
    pub(crate) fn add_words(&self, new: std::collections::HashSet<String>) -> Result<(), String> {
        let Some(list) = self.word_list() else {
            return write_words(&self.reader, self.fields, &self.data);
        };
        let mut new: Vec<String> = new.into_iter().filter(|w| !has_word(&list, w)).collect();
        if new.is_empty() {
            return Ok(());
        }
        new.sort_unstable();
        let mut out =
            String::with_capacity(list.len() + new.iter().map(|w| w.len() + 1).sum::<usize>());
        out.push('\n');
        let mut new = new.into_iter().peekable();
        for w in list.lines().filter(|w| !w.is_empty()) {
            while let Some(n) = new.next_if(|n| n.as_str() < w) {
                out.push_str(&n);
                out.push('\n');
            }
            out.push_str(w);
            out.push('\n');
        }
        for n in new {
            out.push_str(&n);
            out.push('\n');
        }
        wedjat_core::paths::write_atomic(&self.data.join(WORDS_FILE), out.as_bytes())?;
        self.forget_words();
        Ok(())
    }

    pub(crate) fn forget_words(&self) {
        if let Ok(mut w) = self.words.lock() {
            *w = None;
        }
    }

    /// The word list (`None` when it has not been written yet).
    pub(crate) fn word_list(&self) -> Option<std::sync::Arc<String>> {
        let mut guard = self.words.lock().ok()?;
        if guard.is_none() {
            let text = std::fs::read(self.data.join(WORDS_FILE)).ok()?;
            *guard = Some(std::sync::Arc::new(
                String::from_utf8_lossy(&text).into_owned(),
            ));
        }
        guard.clone()
    }
}

/// Deletes the data of the first layout, whose names were not unmistakable: only files that
/// are certainly the index's go.
fn remove_old_layout(dir: &Path) {
    let data = dir.join(OLD_DATA_DIR);
    if data.join("meta.json").is_file() && data.join(".managed.json").is_file() {
        remove_data(&data);
        let words = dir.join(OLD_WORDS_FILE);
        let ours = File::open(&words)
            .and_then(|mut f| {
                let mut b = [0u8; 1];
                std::io::Read::read_exact(&mut f, &mut b).map(|()| b == *b"\n")
            })
            .unwrap_or(false);
        if ours {
            let _ = std::fs::remove_file(words);
        }
    }
}

/// Deletes an index's own files (definition, status and data), and its folder if nothing else
/// is in it. Other files are left alone.
pub fn delete_index_files(dir: &Path) -> Result<(), String> {
    if !is_index_dir(dir) {
        return Err(format!("{}: no index there", dir.display()));
    }
    let lock = lock(dir)?;
    if read_status(dir).format_version < 2 {
        remove_old_layout(dir);
    }
    for g in generations(dir) {
        remove_data(&data_dir(dir, g));
    }
    for f in [STATUS_FILE, DEF_FILE] {
        let p = dir.join(f);
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    drop(lock);
    let _ = std::fs::remove_file(dir.join(LOCK_FILE));
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

/// The text an index stores for a path. Paths that are not valid Unicode are stored as
/// `?raw:` and their bytes in hexadecimal digits, so that the files can still be opened.
pub(crate) fn path_key(path: &Path) -> String {
    path.to_str()
        .map_or_else(|| format!("{RAW}{}", raw_hex(path)), str::to_string)
}

const RAW: &str = "?raw:";

#[cfg(not(windows))]
pub(crate) fn raw_hex(path: &Path) -> String {
    path.as_os_str()
        .as_encoded_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(windows)]
pub(crate) fn raw_hex(path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .map(|u| format!("{u:04x}"))
        .collect()
}

pub(crate) fn key_path(key: &str) -> PathBuf {
    let Some(hex) = key.strip_prefix(RAW) else {
        return PathBuf::from(key);
    };
    let width = if cfg!(windows) { 4 } else { 2 };
    let units: Vec<u16> = hex
        .as_bytes()
        .chunks(width)
        .filter_map(|c| u16::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&units).into()
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let bytes = units
            .into_iter()
            .filter_map(|u| u8::try_from(u).ok())
            .collect();
        std::ffi::OsString::from_vec(bytes).into()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = units;
        PathBuf::from(key)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_list_membership() {
        let list = "\nabc\nbcd\nx\nzebra\n";
        for w in ["abc", "bcd", "x", "zebra"] {
            assert!(has_word(list, w), "{w}");
        }
        for w in ["", "a", "abcd", "bc", "y", "zz"] {
            assert!(!has_word(list, w), "{w}");
        }
        assert!(!has_word("\n", "a"));
    }

    #[test]
    fn creating_and_deleting_leaves_other_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir(d.join("data")).unwrap();
        std::fs::write(d.join("data/mine.txt"), "x").unwrap();
        std::fs::write(d.join("words.txt"), "mine").unwrap();
        drop(WedjatIndex::create(d, IndexDef::default()).unwrap());
        delete_index_files(d).unwrap();
        assert!(d.join("data/mine.txt").is_file() && d.join("words.txt").is_file());
        assert_eq!(std::fs::read_dir(d).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn names_that_are_not_unicode() {
        use std::os::unix::ffi::OsStrExt;
        let p = Path::new(std::ffi::OsStr::from_bytes(b"/a/caf\xe9.txt"));
        assert_eq!(key_path(&path_key(p)), p);
        assert_eq!(path_key(Path::new("/a/b")), "/a/b");
    }
}
