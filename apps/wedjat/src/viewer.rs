// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The file viewer: a whole file with the search's matches and a second, local search
//! highlighted.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use wedjat_core::{ContainerOptions, DocumentOptions, ExprType, Highlighter, VirtualSource};
use wedjat_match::{LineConfig, TextMatchOptions, TextMatcher};

/// Files larger than this are not loaded into the viewer.
pub const MAX_VIEW_BYTES: u64 = 64 * 1024 * 1024;

pub type Spans = Vec<(usize, usize)>;

/// A loaded file.
pub struct ViewText {
    pub lines: Vec<String>,
    /// How the file was read (encoding, or document format).
    pub encoding: String,
    /// Matches of the search, by line index (0-based).
    pub primary: HashMap<usize, Spans>,
}

pub struct Viewer {
    pub path: PathBuf,
    pub content: Result<ViewText, String>,
    /// The second, local search typed in the viewer.
    pub query: String,
    query_applied: String,
    pub secondary: HashMap<usize, Spans>,
    pub show_primary: bool,
    pub show_secondary: bool,
    pub wrap: bool,
    /// Position in [`Viewer::marked_lines`] of the current match.
    pub current: Option<usize>,
    /// Line index to scroll to on the next frame.
    pub scroll_to: Option<usize>,
}

fn split_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect();
    if lines.len() > 1 && lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

fn by_line(hits: Vec<wedjat_match::LineHit>) -> HashMap<usize, Spans> {
    hits.into_iter()
        .filter(|h| h.number >= 1)
        .map(|h| ((h.number - 1) as usize, h.spans))
        .collect()
}

impl Viewer {
    /// Loads `path` (or the container entry `source`) and highlights the search's matches.
    pub fn load(
        path: PathBuf,
        source: Option<&VirtualSource>,
        size: u64,
        highlighter: Option<&Highlighter>,
        docs: &DocumentOptions,
        containers: &ContainerOptions,
    ) -> Self {
        let content = (|| {
            let size = match source {
                Some(_) => size,
                None => std::fs::metadata(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?
                    .len(),
            };
            if size > MAX_VIEW_BYTES {
                return Err(format!(
                    "This file is {} — too large for the viewer.",
                    crate::format::size(size)
                ));
            }
            let (text, encoding) = match source {
                Some(src) => wedjat_core::read_virtual_document(src, docs, containers)?,
                None => wedjat_core::read_document(&path, docs)?,
            };
            let primary = highlighter
                .map(|h| by_line(h.lines(&text)))
                .unwrap_or_default();
            Ok(ViewText {
                lines: split_lines(&text),
                encoding,
                primary,
            })
        })();
        let mut v = Viewer {
            path,
            content,
            query: String::new(),
            query_applied: String::new(),
            secondary: HashMap::new(),
            show_primary: true,
            show_secondary: true,
            wrap: false,
            current: None,
            scroll_to: None,
        };
        v.next_match();
        v
    }

    /// Re-runs the local search if the query changed.
    pub fn apply_query(&mut self) {
        if self.query == self.query_applied {
            return;
        }
        self.query_applied = self.query.clone();
        self.secondary.clear();
        self.current = None;
        let Ok(content) = &self.content else { return };
        if self.query.trim().is_empty() {
            return;
        }
        let Ok(m) = TextMatcher::new(
            &self.query,
            ExprType::Plain,
            &TextMatchOptions::default(),
            None,
        ) else {
            return;
        };
        let cfg = LineConfig {
            max_lines: usize::MAX,
            ..LineConfig::default()
        };
        for (i, line) in content.lines.iter().enumerate() {
            if let Some(found) = m.find(line, &cfg) {
                let spans: Spans = found.lines.into_iter().flat_map(|l| l.spans).collect();
                self.secondary.insert(i, spans);
            }
        }
    }

    /// Line indices that carry a visible highlight, in order.
    pub fn marked_lines(&self) -> Vec<usize> {
        let mut set = BTreeSet::new();
        if let Ok(c) = &self.content
            && self.show_primary
        {
            set.extend(c.primary.keys().copied());
        }
        if self.show_secondary {
            set.extend(self.secondary.keys().copied());
        }
        set.into_iter().collect()
    }

    pub fn next_match(&mut self) {
        let marks = self.marked_lines();
        if marks.is_empty() {
            self.current = None;
            return;
        }
        let next = match self.current {
            Some(i) if i + 1 < marks.len() => i + 1,
            Some(_) => 0,
            None => 0,
        };
        self.current = Some(next);
        self.scroll_to = Some(marks[next]);
    }

    pub fn previous_match(&mut self) {
        let marks = self.marked_lines();
        if marks.is_empty() {
            self.current = None;
            return;
        }
        let prev = match self.current {
            Some(0) | None => marks.len() - 1,
            Some(i) => (i - 1).min(marks.len() - 1),
        };
        self.current = Some(prev);
        self.scroll_to = Some(marks[prev]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_search_and_navigation() {
        let dir = std::env::temp_dir().join(format!("wedjat-viewer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("v.txt");
        std::fs::write(&path, "alpha\r\nbeta\ngamma beta\n").unwrap();
        let mut v = Viewer::load(
            path,
            None,
            0,
            None,
            &DocumentOptions::default(),
            &ContainerOptions::default(),
        );
        assert_eq!(
            v.content.as_ref().unwrap().lines,
            vec!["alpha", "beta", "gamma beta"]
        );
        v.query = "BETA".into();
        v.apply_query();
        assert_eq!(v.marked_lines(), vec![1, 2]);
        v.next_match();
        assert_eq!(v.scroll_to, Some(1));
        v.next_match();
        assert_eq!(v.scroll_to, Some(2));
        v.next_match();
        assert_eq!(v.scroll_to, Some(1));
        v.previous_match();
        assert_eq!(v.scroll_to, Some(2));
        std::fs::remove_dir_all(dir).ok();
    }
}
