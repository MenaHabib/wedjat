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

/// How file contents are shown.
#[derive(Debug, Clone, Copy)]
pub struct Showing {
    /// Colour source code.
    pub syntax: bool,
    pub tab_width: usize,
}

/// A loaded file.
pub struct ViewText {
    pub lines: Vec<String>,
    /// How the file was read (encoding, or document format).
    pub encoding: String,
    /// Matches of the search, by line index (0-based), each with its search term's index.
    pub primary: HashMap<usize, Vec<(usize, usize, u8)>>,
    /// Source-code colours per line (empty when off or not source code).
    pub syntax: Vec<Vec<crate::syntax::Span>>,
}

impl ViewText {
    /// Replaces tab characters with spaces up to the next tab stop.
    fn expand_tabs(&mut self, width: usize) {
        for (i, line) in self.lines.iter_mut().enumerate() {
            if !line.contains('\t') {
                continue;
            }
            let mut out = String::with_capacity(line.len() + 16);
            // How much longer the text is after each tab: (place in the old text, longer by).
            let mut moved: Vec<(usize, usize)> = Vec::new();
            let mut column = 0;
            for (at, c) in line.char_indices() {
                if c == '\t' {
                    let n = width - column % width;
                    out.extend(std::iter::repeat_n(' ', n));
                    column += n;
                    moved.push((at + 1, out.len() - at - 1));
                } else {
                    out.push(c);
                    column += 1;
                }
            }
            let place = |old: usize| {
                let n = moved.partition_point(|m| m.0 <= old);
                old + n.checked_sub(1).map_or(0, |n| moved[n].1)
            };
            for (from, to, _) in self.primary.get_mut(&i).into_iter().flatten() {
                (*from, *to) = (place(*from), place(*to));
            }
            for span in self.syntax.get_mut(i).into_iter().flatten() {
                (span.0, span.1) = (place(span.0), place(span.1));
            }
            *line = out;
        }
    }
}

/// Files larger than this are shown without source-code colours.
const MAX_SYNTAX_BYTES: usize = 4 * 1024 * 1024;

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

fn by_line(
    hits: Vec<wedjat_match::LineHit>,
    h: &Highlighter,
) -> HashMap<usize, Vec<(usize, usize, u8)>> {
    hits.into_iter()
        .filter(|l| l.number >= 1)
        .map(|l| {
            let spans = l
                .spans
                .iter()
                .map(|&(s, e)| {
                    let term = h
                        .term_index(&l.text, (s, e))
                        .map_or(u8::MAX, |i| u8::try_from(i).unwrap_or(u8::MAX));
                    (s, e, term)
                })
                .collect();
            ((l.number - 1) as usize, spans)
        })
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
        showing: Showing,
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
                .map(|h| by_line(h.lines(&text), h))
                .unwrap_or_default();
            let lines = split_lines(&text);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let syntax = match crate::syntax::lang_for(&name) {
                Some(lang) if showing.syntax && text.len() <= MAX_SYNTAX_BYTES => {
                    crate::syntax::colour(&lines, lang, 4000)
                }
                _ => Vec::new(),
            };
            let mut text = ViewText {
                lines,
                encoding,
                primary,
                syntax,
            };
            text.expand_tabs(showing.tab_width.max(1));
            Ok(text)
        })();
        let mut v = Viewer {
            content,
            ..Viewer::failed(path, "")
        };
        v.next_match();
        v
    }

    /// A viewer that only shows why there is nothing to see.
    pub fn failed(path: PathBuf, why: &str) -> Self {
        Viewer {
            path,
            content: Err(why.into()),
            query: String::new(),
            query_applied: String::new(),
            secondary: HashMap::new(),
            show_primary: true,
            show_secondary: true,
            wrap: false,
            current: None,
            scroll_to: None,
        }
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
            Showing {
                syntax: false,
                tab_width: 4,
            },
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

    #[test]
    fn tabs_reach_to_the_next_stop() {
        let mut t = ViewText {
            lines: vec!["a\tbé\tcd".into()],
            encoding: String::new(),
            // The "bé" and the "d".
            primary: HashMap::from([(0, vec![(2, 5, 0), (7, 8, 0)])]),
            syntax: Vec::new(),
        };
        t.expand_tabs(4);
        assert_eq!(t.lines[0], "a   bé  cd");
        let found: Vec<&str> = t.primary[&0]
            .iter()
            .map(|&(from, to, _)| &t.lines[0][from..to])
            .collect();
        assert_eq!(found, ["bé", "d"]);
    }
}
