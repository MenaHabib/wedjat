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

use crate::WedjatIndex;
use crate::build::regex_escape;
use crate::registry::{IndexEntry, PathMap};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tantivy::collector::{DocSetCollector, TopDocs};
use tantivy::query::{AllQuery, BooleanQuery, Occur, Query, RegexQuery, TermQuery, TermSetQuery};
use tantivy::schema::{IndexRecordOption, Value};
use tantivy::{TantivyDocument, Term};
use wedjat_core::{ExprType, Preset, SearchCriteria, SearchOptions};
use wedjat_expr::boolean::{BoolExpr, Node, TermKind};

/// One word of a search term, with whether the text may continue before or after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Piece {
    pub word: String,
    pub open_before: bool,
    pub open_after: bool,
}

/// Splits a term the way the index splits text (runs of letters and digits, lower case).
/// `wildcards` treats `*` and `?` as "anything here".
pub(crate) fn pieces(text: &str, open_ends: bool, wildcards: bool) -> Vec<Piece> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_alphanumeric() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_alphanumeric() {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect::<String>().to_lowercase();
        let before = if start == 0 {
            None
        } else {
            Some(chars[start - 1])
        };
        let after = chars.get(i).copied();
        let wild = |c: Option<char>| wildcards && matches!(c, Some('*' | '?'));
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
        if text.is_empty() || !self.def.content || text.starts_with('@') {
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
            if ext.is_empty() || ext.contains(['*', '?', '.', '|', '!', '^', '$']) {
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

    /// Paths of every indexed item that could match the criteria, limited to the criteria's
    /// locations. Check them with the normal search engine for the exact results.
    pub fn candidates(
        &self,
        c: &SearchCriteria,
        o: &SearchOptions,
    ) -> Result<Vec<PathBuf>, String> {
        let mut parts: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        if let Some(q) = self.content_query(c, o) {
            parts.push((Occur::Must, q));
        }
        if let Some(q) = self.type_query(c) {
            parts.push((Occur::Must, q));
        }
        let query: Box<dyn Query> = if parts.is_empty() {
            Box::new(AllQuery)
        } else {
            Box::new(BooleanQuery::new(parts))
        };
        let searcher = self.reader.searcher();
        let docs = searcher
            .search(&*query, &DocSetCollector)
            .map_err(|e| e.to_string())?;
        let cwd = o
            .working_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let resolved =
            wedjat_walk::resolve(&c.locations, &o.global_filters, c.location_syntax, &cwd)?;
        let f = self.fields;
        let mut out = Vec::with_capacity(docs.len());
        for addr in docs {
            let doc: TantivyDocument = searcher.doc(addr).map_err(|e| e.to_string())?;
            let Some(path) = doc.get_first(f.path).and_then(|v| v.as_str()) else {
                continue;
            };
            let path = PathBuf::from(path);
            // Entries are judged by the container file that holds them.
            let on_disk = doc
                .get_first(f.container)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map_or_else(|| path.clone(), PathBuf::from);
            let inside = resolved.roots.iter().any(|r| {
                on_disk.starts_with(&r.base)
                    && (c.subfolders
                        || on_disk.parent() == Some(r.base.as_path())
                        || on_disk == r.base)
            });
            if inside && !resolved.is_excluded(&on_disk) {
                out.push(path);
            }
        }
        Ok(out)
    }

    /// A quick ranked search of names and text, for typing in the index search window. The
    /// last word is treated as the start of a word.
    pub fn quick_search(&self, text: &str, limit: usize) -> Result<Vec<QuickHit>, String> {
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
            let path = doc.get_first(f.path).and_then(|v| v.as_str()).unwrap_or("");
            let snippet = snippets.as_ref().map(|g| {
                let s = g.snippet_from_doc(&doc);
                (s.fragment().to_string(), s.highlighted().to_vec())
            });
            out.push(QuickHit {
                path: PathBuf::from(path),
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

/// Candidates from several indexes (an index group), with each reference's path mapping
/// applied. Returns the candidates and one message per index that could not be used.
pub fn candidates_from(
    entries: &[IndexEntry],
    c: &SearchCriteria,
    o: &SearchOptions,
) -> (Vec<PathBuf>, Vec<String>) {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for e in entries {
        match WedjatIndex::open(&e.dir).and_then(|ix| ix.candidates(c, o)) {
            Ok(paths) => {
                for p in paths {
                    let p = PathMap::apply(&e.path_map, &p);
                    if seen.insert(p.clone()) {
                        out.push(p);
                    }
                }
            }
            Err(err) => problems.push(format!("index '{}': {err}", e.name)),
        }
    }
    (out, problems)
}

/// Adjusts a search's options for checking candidates from these indexes: when an index
/// recognises text in pictures (OCR) and the search does not, the check does too, with the
/// index's languages, so text found through the index is also confirmed in the files.
pub fn options_for(entries: &[IndexEntry], options: &mut SearchOptions) {
    if options.documents.ocr.enabled {
        return;
    }
    for e in entries {
        if let Ok(ix) = WedjatIndex::open(&e.dir)
            && ix.def.content
            && ix.def.documents.ocr.enabled
        {
            options.documents.enabled = true;
            options.documents.ocr = ix.def.documents.ocr.clone();
            return;
        }
    }
}

/// Whether a path is covered by an index's locations (used to tell the user when a search's
/// locations are only partly indexed).
pub fn covers(ix: &WedjatIndex, location: &Path) -> bool {
    let cwd = std::env::current_dir().unwrap_or_default();
    wedjat_walk::resolve(&ix.def.locations, &[], ix.def.location_syntax, &cwd)
        .map(|r| r.roots.iter().any(|root| location.starts_with(&root.base)))
        .unwrap_or(false)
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
        let mut got = ix.candidates(&c, &SearchOptions::default()).unwrap();
        got.sort();
        assert_eq!(got, vec![files.join("a.txt"), files.join("c.md")]);
        let typed = SearchCriteria {
            file_name: "*.md".into(),
            ..c
        };
        assert_eq!(
            ix.candidates(&typed, &SearchOptions::default()).unwrap(),
            vec![files.join("c.md")]
        );
        std::fs::remove_file(files.join("b.txt")).unwrap();
        let s = ix
            .update(crate::UpdateMode::Incremental, &|_| {}, &cancel)
            .unwrap();
        assert_eq!((s.removed, s.unchanged), (1, 2));
        assert_eq!(ix.quick_search("deser", 10).unwrap().len(), 1);
    }
}
