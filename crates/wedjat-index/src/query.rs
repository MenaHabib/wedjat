// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Using an index: turning a search's criteria into an index query that returns every file
//! that could match (never fewer), and a quick ranked search for the as-you-type window.
//!
//! Text terms in Wedjat match inside words ("serial" finds "deserialize"), and Boolean
//! expressions are evaluated line by line, so the translation is deliberately generous: a
//! term becomes "a word containing it", `NEAR` becomes `AND`, and `NOT` is not used to rule
//! files out. The candidates are then checked by the normal search engine.

use crate::build::regex_escape;
use crate::registry::{IndexEntry, PathMap};
use crate::{STATE_BINARY, STATE_UNREAD, WedjatIndex, key_path, path_key};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tantivy::collector::{DocSetCollector, TopDocs};
use tantivy::query::{AllQuery, BooleanQuery, Occur, Query, RegexQuery, TermQuery, TermSetQuery};
use tantivy::schema::{IndexRecordOption, Value};
use tantivy::{TantivyDocument, Term};
use wedjat_core::{
    ContainerKind, DocumentReader, ExprType, Lookup, Message, MessageLevel, Preset, Search,
    SearchCriteria, SearchOptions,
};
use wedjat_expr::boolean::{BoolExpr, Node, TermKind};
use wedjat_walk::path_starts_with;

/// One word of a search term, with whether the text may continue before or after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Piece {
    pub word: String,
    pub open_before: bool,
    pub open_after: bool,
}

/// Splits a term the way the index splits text (runs of letters and digits, lower case).
/// `wildcards` treats `*` and `?` as "anything here". So are the few letters that searches
/// match in more forms than the index stores.
pub(crate) fn pieces(text: &str, open_ends: bool, wildcards: bool) -> Vec<Piece> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let varies = |c: char| "ςσΣµμΜſİı".contains(c);
    let in_word = |c: char| c.is_alphanumeric() && !varies(c);
    while i < chars.len() {
        if !in_word(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && in_word(chars[i]) {
            i += 1;
        }
        let word: String = chars[start..i]
            .iter()
            .flat_map(|c| c.to_lowercase())
            .collect();
        let before = if start == 0 {
            None
        } else {
            Some(chars[start - 1])
        };
        let after = chars.get(i).copied();
        let wild =
            |c: Option<char>| c.is_some_and(|c| varies(c) || (wildcards && matches!(c, '*' | '?')));
        out.push(Piece {
            word,
            open_before: (before.is_none() && open_ends) || wild(before),
            open_after: (after.is_none() && open_ends) || wild(after),
        });
    }
    out
}

/// Above this many matching words, a term does not narrow the search (it matches nearly
/// everything anyway).
const MAX_WORDS: usize = 200_000;

/// The words of `list` (one per line, with a line break before the first and after each)
/// that contain, start with or end with `word`.
pub(crate) fn matching_words<'a>(list: &'a str, p: &Piece) -> Vec<&'a str> {
    let bytes = list.as_bytes();
    let needle = format!(
        "{}{}{}",
        if p.open_before { "" } else { "\n" },
        p.word,
        if p.open_after { "" } else { "\n" }
    );
    let mut out = Vec::new();
    let mut last_start = usize::MAX;
    for pos in memchr::memmem::find_iter(bytes, needle.as_bytes()) {
        let at = if p.open_before { pos } else { pos + 1 };
        let start = memchr::memrchr(b'\n', &bytes[..at]).map_or(0, |i| i + 1);
        if start == last_start {
            continue;
        }
        let end = memchr::memchr(b'\n', &bytes[at..]).map_or(bytes.len(), |i| at + i);
        last_start = start;
        if let Some(w) = list.get(start..end)
            && !w.is_empty()
        {
            out.push(w);
        }
    }
    out
}

impl WedjatIndex {
    fn piece_query(&self, p: &Piece) -> Box<dyn Query> {
        let f = self.fields.body;
        if !p.open_before && !p.open_after {
            return Box::new(TermQuery::new(
                Term::from_field_text(f, &p.word),
                IndexRecordOption::Basic,
            ));
        }
        if let Some(list) = self.word_list() {
            let words = matching_words(&list, p);
            if words.len() > MAX_WORDS {
                return Box::new(AllQuery);
            }
            return Box::new(TermSetQuery::new(
                words.into_iter().map(|w| Term::from_field_text(f, w)),
            ));
        }
        let pattern = format!(
            "{}{}{}",
            if p.open_before { ".*" } else { "" },
            regex_escape(&p.word),
            if p.open_after { ".*" } else { "" }
        );
        match RegexQuery::from_pattern(&pattern, f) {
            Ok(q) => Box::new(q),
            Err(_) => Box::new(AllQuery),
        }
    }

    /// A query for files that may contain `text` as a term (`None`: the index cannot narrow).
    fn term_query(&self, text: &str, open_ends: bool, wildcards: bool) -> Option<Box<dyn Query>> {
        let ps = pieces(text, open_ends, wildcards);
        if ps.is_empty() {
            return None;
        }
        if ps.len() == 1 {
            return Some(self.piece_query(&ps[0]));
        }
        Some(Box::new(BooleanQuery::new(
            ps.iter()
                .map(|p| (Occur::Must, self.piece_query(p)))
                .collect(),
        )))
    }

    fn node_query(
        &self,
        expr: &BoolExpr,
        node: &Node,
        ty: ExprType,
        wildcards: bool,
    ) -> Option<Box<dyn Query>> {
        let term = |i: usize| -> Option<Box<dyn Query>> {
            let t = expr.terms.get(i)?;
            match (&t.kind, ty) {
                (TermKind::Regex | TermKind::Fuzzy, _) => None,
                (_, ExprType::WholeWord) => self.term_query(&t.text, false, false),
                (TermKind::Plain, ExprType::Boolean) => self.term_query(&t.text, true, wildcards),
                (TermKind::Quoted, ExprType::Boolean) => self.term_query(&t.text, true, false),
                _ => None,
            }
        };
        match node {
            Node::Term(i) => term(*i),
            Node::Near { left, right, .. } => match (term(*left), term(*right)) {
                (Some(a), Some(b)) => Some(Box::new(BooleanQuery::new(vec![
                    (Occur::Must, a),
                    (Occur::Must, b),
                ]))),
                (Some(a), None) | (None, Some(a)) => Some(a),
                (None, None) => None,
            },
            Node::And(a, b) => match (
                self.node_query(expr, a, ty, wildcards),
                self.node_query(expr, b, ty, wildcards),
            ) {
                (Some(x), Some(y)) => Some(Box::new(BooleanQuery::new(vec![
                    (Occur::Must, x),
                    (Occur::Must, y),
                ]))),
                (Some(x), None) | (None, Some(x)) => Some(x),
                (None, None) => None,
            },
            Node::Or(a, b) => match (
                self.node_query(expr, a, ty, wildcards),
                self.node_query(expr, b, ty, wildcards),
            ) {
                (Some(x), Some(y)) => Some(Box::new(BooleanQuery::new(vec![
                    (Occur::Should, x),
                    (Occur::Should, y),
                ]))),
                _ => None,
            },
            // Lines are evaluated one by one, so a file containing the negated term elsewhere
            // can still match: NOT never rules a file out here.
            Node::Not(_) => None,
            Node::Lines { inner, .. } => self.node_query(expr, inner, ty, wildcards),
        }
    }

    /// The index query for the text criterion (`None`: the index cannot narrow by text).
    fn content_query(&self, c: &SearchCriteria, o: &SearchOptions) -> Option<Box<dyn Query>> {
        let text = c.content.trim();
        if text.is_empty()
            || !self.def.content
            || text.starts_with('@')
            // Names and paths are not among the words.
            || o.include_name_in_content
            || o.include_path_in_content
        {
            return None;
        }
        match c.content_type {
            ExprType::Plain => self.term_query(text, true, false),
            ExprType::Boolean | ExprType::WholeWord => {
                let expr = wedjat_expr::boolean::parse(text, None).ok()?;
                self.node_query(&expr, &expr.root, c.content_type, o.boolean_wildcards)
            }
            _ => None,
        }
    }

    /// File types a simple name pattern (`*.pdf;*.docx`) or a type preset allows.
    fn type_query(&self, c: &SearchCriteria) -> Option<Box<dyn Query>> {
        let f = self.fields;
        match c.preset {
            Some(Preset::FoldersOnly) => {
                return Some(Box::new(TermQuery::new(
                    Term::from_field_u64(f.is_dir, 1),
                    IndexRecordOption::Basic,
                )));
            }
            Some(Preset::FilesOnly) => {
                return Some(Box::new(TermQuery::new(
                    Term::from_field_u64(f.is_dir, 0),
                    IndexRecordOption::Basic,
                )));
            }
            Some(p) => {
                let terms = p
                    .extensions()
                    .iter()
                    .map(|e| Term::from_field_text(f.ext, e));
                return Some(Box::new(TermSetQuery::new(terms)));
            }
            None => {}
        }
        if c.file_name_exclude || c.file_name_type != ExprType::Wildcard {
            return None;
        }
        let mut exts = Vec::new();
        for part in c.file_name.split(';').map(str::trim) {
            let ext = part.strip_prefix("*.")?;
            if ext.is_empty() || !ext.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return None;
            }
            exts.push(ext.to_lowercase());
        }
        if exts.is_empty() {
            return None;
        }
        Some(Box::new(TermSetQuery::new(
            exts.iter().map(|e| Term::from_field_text(f.ext, e)),
        )))
    }

    /// The indexed items that could match the criteria, limited to the criteria's locations.
    /// `maps` turns the index's paths into this computer's. With `all`, files whose words are
    /// not in the index are included.
    fn candidates(
        &self,
        c: &SearchCriteria,
        o: &SearchOptions,
        maps: &[PathMap],
        all: bool,
        cancel: &AtomicBool,
    ) -> Result<Candidates, String> {
        if let Some(p) = &self.unusable {
            return Err(format!("{p}; update the index to use it"));
        }
        let searcher = self.reader.searcher();
        let run = |parts: Vec<(Occur, Box<dyn Query>)>| {
            let query: Box<dyn Query> = if parts.is_empty() {
                Box::new(AllQuery)
            } else {
                Box::new(BooleanQuery::new(parts))
            };
            searcher
                .search(&*query, &DocSetCollector)
                .map_err(|e| e.to_string())
        };
        let cwd = o
            .working_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let mut resolved =
            wedjat_walk::resolve(&c.locations, &o.global_filters, c.location_syntax, &cwd)?;
        resolved.rules = wedjat_core::policy::path_rules().clone();
        let f = self.fields;
        // The path of an item the search would come across, and its name.
        let judge = |doc: &TantivyDocument| -> Option<PathBuf> {
            let text = |f| doc.get_first(f).and_then(|v: _| v.as_str());
            let path = PathMap::apply(maps, &key_path(text(f.path)?));
            let on_disk = text(f.container).filter(|s| !s.is_empty());
            if let Some(container) = on_disk {
                // Entries are judged by the container file that holds them.
                let container = PathMap::apply(maps, &key_path(container));
                let kind = ContainerKind::for_path(&container)?;
                let open = wedjat_core::opens(&o.containers, kind);
                return (open && resolved.accepts(&container, false, c.subfolders)).then_some(path);
            }
            let is_dir = doc.get_first(f.is_dir).and_then(|v| v.as_u64()) == Some(1);
            resolved
                .accepts(&path, is_dir, c.subfolders)
                .then_some(path)
        };
        let content = self.content_query(c, o);
        let narrowed = content.is_some();
        let mut parts = Vec::new();
        if let Some(q) = content {
            parts.push((Occur::Must, q));
        }
        if let Some(q) = self.type_query(c) {
            parts.push((Occur::Must, q));
        }
        let docs = run(parts)?;
        let mut out = Candidates::default();
        for &addr in &docs {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let doc: TantivyDocument = searcher.doc(addr).map_err(|e| e.to_string())?;
            out.paths.extend(judge(&doc));
        }
        if !narrowed {
            return Ok(out);
        }
        // Files the word lookup cannot decide about: read differently by the search than by
        // the index, or without words in the index.
        let (mine, theirs) = (
            DocumentReader::new(&self.def.documents),
            DocumentReader::new(&o.documents),
        );
        let utf8: Vec<String> = o
            .utf8_default_extensions
            .iter()
            .map(|e| e.trim_start_matches('.').to_lowercase())
            .collect();
        let same = |name: &str| {
            let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
            mine.reads_like(&theirs, Path::new(name)) && !ext.is_some_and(|e| utf8.contains(&e))
        };
        let differs = !utf8.is_empty() || !same_reading(&self.def.documents, &o.documents);
        let mut parts: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        if let Some(q) = self.type_query(c) {
            parts.push((Occur::Must, q));
        }
        if !differs {
            parts.push((
                Occur::Must,
                Box::new(TermSetQuery::new(
                    [STATE_BINARY, STATE_UNREAD]
                        .into_iter()
                        .map(|s| Term::from_field_u64(f.state, s)),
                )),
            ));
        }
        for addr in run(parts)? {
            if docs.contains(&addr) {
                continue;
            }
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            let doc: TantivyDocument = searcher.doc(addr).map_err(|e| e.to_string())?;
            let number = |f| doc.get_first(f).and_then(|v: _| v.as_u64()).unwrap_or(0);
            if number(f.is_dir) == 1 {
                continue;
            }
            let state = number(f.state);
            let name = doc.get_first(f.name).and_then(|v| v.as_str()).unwrap_or("");
            let other_text = differs && !same(name);
            if state == STATE_BINARY && o.exclude_binary && !other_text {
                continue;
            }
            if state != STATE_BINARY && state != STATE_UNREAD && !other_text {
                continue;
            }
            let Some(path) = judge(&doc) else { continue };
            if other_text || all {
                out.paths.push(path);
            } else if state == STATE_BINARY {
                out.binary += 1;
            } else {
                out.unread += 1;
            }
        }
        Ok(out)
    }

    /// Where the index's files are, as this computer sees them.
    fn roots(&self, maps: &[PathMap]) -> Vec<PathBuf> {
        if maps.is_empty() {
            let cwd = std::env::current_dir().unwrap_or_default();
            return wedjat_walk::resolve(&self.def.locations, &[], self.def.location_syntax, &cwd)
                .map(|r| r.roots.into_iter().map(|r| r.base).collect())
                .unwrap_or_default();
        }
        // Paths of another computer, which may write them differently.
        wedjat_expr::locations::parse(&self.def.locations)
            .into_iter()
            .filter_map(|e| match e {
                wedjat_expr::locations::LocationEntry::Path(p) => {
                    Some(PathMap::apply(maps, Path::new(&p)))
                }
                _ => None,
            })
            .collect()
    }

    /// What the index leaves out by its settings, in words.
    fn leaves_out(&self, o: &SearchOptions) -> Vec<String> {
        let mut out = Vec::new();
        if !self.def.file_names.trim().is_empty() {
            out.push(format!("holds only files named {}", self.def.file_names));
        }
        let cwd = std::env::current_dir().unwrap_or_default();
        if let Ok(r) =
            wedjat_walk::resolve(&self.def.locations, &[], self.def.location_syntax, &cwd)
            && !(r.excludes.is_empty() && r.only_under.is_empty() && r.skip.is_empty())
        {
            out.push("leaves out some folders".into());
        }
        let (mine, theirs) = (&self.def.containers, &o.containers);
        if theirs.archives && !mine.archives {
            out.push("has nothing from inside archives".into());
        }
        if theirs.mail && !mine.mail {
            out.push("has nothing from inside mail files".into());
        }
        out
    }
}

/// Whether documents are read the same way with both settings.
fn same_reading(a: &wedjat_core::DocumentOptions, b: &wedjat_core::DocumentOptions) -> bool {
    let plain = |d: &wedjat_core::DocumentOptions| wedjat_core::DocumentOptions {
        enabled: d.enabled,
        disabled_formats: d.disabled_formats.clone(),
        html_text_only: d.html_text_only,
        raw_fallback: d.raw_fallback,
        converters: d.converters.clone(),
        ocr: wedjat_core::OcrOptions {
            tesseract: None,
            cache: true,
            timeout_secs: 0,
            ..d.ocr.clone()
        },
        ..wedjat_core::DocumentOptions::default()
    };
    plain(a) == plain(b)
}

/// What an index found for a search.
#[derive(Debug, Default)]
struct Candidates {
    paths: Vec<PathBuf>,
    /// Binary files, whose words are not in the index.
    binary: u64,
    /// Files over the index's size limit or not readable at the last update.
    unread: u64,
}

impl WedjatIndex {
    /// A quick ranked search of names and text, for typing in the index search window. The
    /// last word is treated as the start of a word.
    pub fn quick_search(&self, text: &str, limit: usize) -> Result<Vec<QuickHit>, String> {
        if let Some(e) = &wedjat_core::policy::policy().error {
            return Err(e.clone());
        }
        if let Some(p) = &self.unusable {
            return Err(format!("{p}; update the index to use it"));
        }
        let rules = wedjat_core::policy::path_rules();
        let words = pieces(text, false, false);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let f = self.fields;
        let last = words.len() - 1;
        let mut must: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        for (i, w) in words.iter().enumerate() {
            let one = |field| -> Box<dyn Query> {
                if i == last {
                    match RegexQuery::from_pattern(&format!("{}.*", regex_escape(&w.word)), field) {
                        Ok(q) => Box::new(q),
                        Err(_) => Box::new(AllQuery),
                    }
                } else {
                    Box::new(TermQuery::new(
                        Term::from_field_text(field, &w.word),
                        IndexRecordOption::WithFreqs,
                    ))
                }
            };
            must.push((
                Occur::Must,
                Box::new(BooleanQuery::new(vec![
                    (Occur::Should, one(f.name)),
                    (Occur::Should, one(f.body)),
                ])),
            ));
        }
        let query = BooleanQuery::new(must);
        let searcher = self.reader.searcher();
        let top = searcher
            .search(&query, &TopDocs::with_limit(limit).order_by_score())
            .map_err(|e| e.to_string())?;
        let stored_text = searcher.schema().get_field_entry(f.body).is_stored();
        let snippets = if stored_text {
            tantivy::snippet::SnippetGenerator::create(&searcher, &query, f.body).ok()
        } else {
            None
        };
        let mut out = Vec::new();
        for (score, addr) in top {
            let doc: TantivyDocument = searcher.doc(addr).map_err(|e| e.to_string())?;
            let path = key_path(doc.get_first(f.path).and_then(|v| v.as_str()).unwrap_or(""));
            // Entries of containers are judged by the container file.
            let container = doc
                .get_first(f.container)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(key_path);
            if !rules.permits_real(container.as_deref().unwrap_or(&path)) {
                continue;
            }
            let snippet = snippets.as_ref().map(|g| {
                let s = g.snippet_from_doc(&doc);
                (s.fragment().to_string(), s.highlighted().to_vec())
            });
            out.push(QuickHit {
                path,
                is_dir: doc.get_first(f.is_dir).and_then(|v| v.as_u64()) == Some(1),
                size: doc.get_first(f.size).and_then(|v| v.as_u64()).unwrap_or(0),
                score,
                snippet,
            });
        }
        Ok(out)
    }
}

/// A result of the quick search.
#[derive(Debug, Clone)]
pub struct QuickHit {
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub score: f32,
    /// A passage of the stored text and the byte ranges of the words found in it (only for
    /// indexes that keep the text).
    pub snippet: Option<(String, Vec<std::ops::Range<usize>>)>,
}

/// Receives the settings an indexed search is run with, once they are known: they differ from
/// the ones given when an index recognises text in pictures.
pub type SettingsFn = Box<dyn FnOnce(&SearchOptions) + Send>;

/// Starts a search of the files that one or more indexes (an index group) find for it. The
/// lookup runs in the background, like the search itself. Messages tell what the indexes could
/// not cover. With `check_all`, files whose words are not in an index are searched too.
pub fn start_search(
    entries: Vec<IndexEntry>,
    criteria: SearchCriteria,
    options: SearchOptions,
    check_all: bool,
    settings: Option<SettingsFn>,
) -> Result<Search, String> {
    let (c, o) = (criteria.clone(), options.clone());
    wedjat_core::start_with_lookup(
        criteria,
        &options,
        Box::new(move |cancel| {
            let found = lookup(&entries, &c, o, check_all, cancel)?;
            if let Some(f) = settings {
                f(&found.options);
            }
            Ok(found)
        }),
    )
}

fn lookup(
    entries: &[IndexEntry],
    c: &SearchCriteria,
    mut o: SearchOptions,
    check_all: bool,
    cancel: &AtomicBool,
) -> Result<Lookup, String> {
    let mut messages = Vec::new();
    let mut say = |level, path: Option<&Path>, text: String| {
        messages.push(Message {
            level,
            path: path.map(Path::to_path_buf),
            text,
        });
    };
    let mut open = Vec::new();
    let mut problems = Vec::new();
    for e in entries {
        match WedjatIndex::open(&e.dir) {
            Ok(ix) => open.push((e, ix)),
            Err(err) => problems.push(format!("index '{}': {err}", e.name)),
        }
    }
    // An index that recognises text in pictures: the check of its results must too. Nothing
    // else is taken from an index, which may have been made by somebody else.
    if o.documents.enabled
        && !o.documents.ocr.enabled
        && let Some((_, ix)) = open
            .iter()
            .find(|(_, ix)| ix.def.content && ix.def.documents.ocr.enabled)
    {
        let theirs = &ix.def.documents.ocr;
        o.documents.ocr.enabled = true;
        o.documents.ocr.languages = theirs.languages.clone();
        o.documents.ocr.images = theirs.images;
        o.documents.ocr.pdfs = theirs.pdfs;
        o.documents.ocr.skip_pdfs_with_text = theirs.skip_pdfs_with_text;
    }
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    let mut roots = Vec::new();
    let mut usable = 0;
    for (e, ix) in &open {
        let found = match ix.candidates(c, &o, &e.path_map, check_all, cancel) {
            Ok(found) => found,
            Err(err) => {
                problems.push(format!("index '{}': {err}", e.name));
                continue;
            }
        };
        usable += 1;
        roots.extend(ix.roots(&e.path_map));
        paths.extend(found.paths.into_iter().filter(|p| seen.insert(path_key(p))));
        let status = ix.status();
        if status.last_update.is_none() || status.incomplete {
            say(
                MessageLevel::Warning,
                None,
                format!(
                    "the index '{}' has not been filled completely; update it for all results",
                    e.name
                ),
            );
        } else if ix.needs_rebuild() {
            say(
                MessageLevel::Warning,
                None,
                format!(
                    "the settings of the index '{}' were changed; update it for all results",
                    e.name
                ),
            );
        }
        for what in ix.leaves_out(&o) {
            say(
                MessageLevel::Info,
                None,
                format!("the index '{}' {what}", e.name),
            );
        }
        if found.unread > 0 {
            say(
                MessageLevel::Warning,
                None,
                format!(
                    "{} file(s) were not searched: the index '{}' has no words for them (over its \
                     size limit, or not readable)",
                    found.unread, e.name
                ),
            );
        }
        if found.binary > 0 {
            say(
                MessageLevel::Info,
                None,
                format!(
                    "{} binary file(s) were not searched: the index '{}' has no words for them",
                    found.binary, e.name
                ),
            );
        }
    }
    if usable == 0 {
        return Err(if problems.is_empty() {
            "no index to search with".into()
        } else {
            problems.join("; ")
        });
    }
    for p in problems {
        say(MessageLevel::Error, None, p);
    }
    // Locations of the search that the indexes don't have.
    let cwd = o
        .working_dir
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();
    let wanted = wedjat_walk::resolve(&c.locations, &[], c.location_syntax, &cwd)?;
    for base in wanted.roots.iter().map(|r| &r.base) {
        if roots.iter().any(|r| path_starts_with(base, r)) {
            continue;
        }
        let parts: Vec<String> = roots
            .iter()
            .filter(|r| path_starts_with(r, base))
            .map(|r| r.display().to_string())
            .collect();
        say(
            MessageLevel::Warning,
            Some(base),
            if parts.is_empty() {
                "not searched: this location is not in the index".into()
            } else {
                format!("only partly searched: the index holds {}", parts.join("; "))
            },
        );
    }
    o.restrict_to = Some(paths);
    Ok(Lookup {
        options: o,
        messages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_pieces() {
        let p = pieces("serial", true, false);
        assert_eq!(
            p,
            vec![Piece {
                word: "serial".into(),
                open_before: true,
                open_after: true
            }]
        );
        let p = pieces("-foo bar", true, false);
        assert!(!p[0].open_before && !p[0].open_after);
        assert!(!p[1].open_before && p[1].open_after);
        let p = pieces("inv*ce", true, true);
        assert!(p[0].open_after && p[1].open_before);
        let p = pieces("Word", false, false);
        assert_eq!(p[0].word, "word");
        assert!(!p[0].open_before && !p[0].open_after);
    }

    #[test]
    fn word_list_lookups() {
        let list = "\nabc\nbcd\nxabcx\nzzz\n";
        let p = |w: &str, b, a| Piece {
            word: w.into(),
            open_before: b,
            open_after: a,
        };
        assert_eq!(
            matching_words(list, &p("bc", true, true)),
            vec!["abc", "bcd", "xabcx"]
        );
        assert_eq!(matching_words(list, &p("bc", false, true)), vec!["bcd"]);
        assert_eq!(matching_words(list, &p("bc", true, false)), vec!["abc"]);
        assert_eq!(matching_words(list, &p("zz", true, true)), vec!["zzz"]);
    }

    #[test]
    fn build_query_and_check() {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("files");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("a.txt"), "the deserializer runs").unwrap();
        std::fs::write(files.join("b.txt"), "nothing to see").unwrap();
        std::fs::write(files.join("c.md"), "serialize me").unwrap();
        let def = crate::IndexDef {
            name: "t".into(),
            locations: files.display().to_string(),
            ..crate::IndexDef::default()
        };
        let mut ix = WedjatIndex::create(&dir.path().join("ix"), def).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let s = ix
            .update(crate::UpdateMode::Incremental, &|_| {}, &cancel)
            .unwrap();
        assert_eq!(s.added, 3);
        let c = SearchCriteria {
            locations: files.display().to_string(),
            content: "serial".into(),
            ..SearchCriteria::default()
        };
        let find = |ix: &WedjatIndex, c: &SearchCriteria, all| {
            let o = SearchOptions::default();
            ix.candidates(c, &o, &[], all, &cancel).unwrap()
        };
        let mut got = find(&ix, &c, false).paths;
        got.sort();
        assert_eq!(got, vec![files.join("a.txt"), files.join("c.md")]);
        let typed = SearchCriteria {
            file_name: "*.md".into(),
            ..c.clone()
        };
        assert_eq!(find(&ix, &typed, false).paths, vec![files.join("c.md")]);
        std::fs::remove_file(files.join("b.txt")).unwrap();
        let s = ix
            .update(crate::UpdateMode::Incremental, &|_| {}, &cancel)
            .unwrap();
        assert_eq!((s.removed, s.unchanged), (1, 2));
        assert_eq!(ix.quick_search("deser", 10).unwrap().len(), 1);

        // Files without words in the index are counted, or searched when asked for.
        std::fs::write(files.join("d.bin"), b"\0\0serial\0\x01").unwrap();
        let s = ix.update_paths(&[files.join("d.bin")]).unwrap();
        assert_eq!(s.updated, 1);
        assert_eq!(find(&ix, &c, false).binary, 1);
        assert_eq!(find(&ix, &c, true).paths.len(), 3);
        // Nothing changed: nothing is written.
        let s = ix.update_paths(&[files.join("d.bin"), files.join("no")]);
        let s = s.unwrap();
        assert_eq!((s.updated, s.removed), (0, 0));
        // New words are found, and deleted files forgotten.
        std::fs::write(files.join("e.txt"), "xylophone").unwrap();
        std::fs::remove_file(files.join("a.txt")).unwrap();
        ix.update_paths(&[files.join("e.txt"), files.join("a.txt")])
            .unwrap();
        let c = SearchCriteria {
            content: "loph".into(),
            ..typed.clone()
        };
        let c = SearchCriteria {
            file_name: String::new(),
            ..c
        };
        assert_eq!(find(&ix, &c, false).paths, vec![files.join("e.txt")]);

        // A location that is gone does not empty the index, not even in a rebuild.
        let items = ix.item_count();
        std::fs::rename(&files, dir.path().join("away")).unwrap();
        let s = ix
            .update(crate::UpdateMode::Incremental, &|_| {}, &cancel)
            .unwrap();
        assert_eq!(s.removed, 0);
        assert!(!s.errors.is_empty());
        assert!(
            ix.update(crate::UpdateMode::Rebuild, &|_| {}, &cancel)
                .is_err()
        );
        std::fs::create_dir(&files).unwrap();
        ix.update(crate::UpdateMode::Incremental, &|_| {}, &cancel)
            .unwrap();
        assert_eq!(ix.item_count(), items);
    }
}
