// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! One search tab: its criteria, the running search, results, view and selection.

use crate::columns::{Column, ColumnFilter};
use crate::form::CriteriaForm;
use crate::viewer::Viewer;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use wedjat_core::{FileHit, Highlighter, Message, Search, SearchEvent, Stats};

/// Tabs of the detail pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailTab {
    Overview,
    Matches,
    Viewer,
    Gallery,
}

/// How many earlier searches each tab keeps for Back and Forward.
pub const MAX_STEPS: usize = 10;

/// A finished search: its criteria, results and messages. Kept for Back/Forward and saved in
/// tab and workspace files.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Snapshot {
    pub form: CriteriaForm,
    pub results: Vec<FileHit>,
    pub messages: Vec<Message>,
    pub stats: Option<Stats>,
    /// Set when this search was run within the results of the one before it.
    pub refined: bool,
}

pub struct SearchTab {
    pub form: CriteriaForm,
    /// Earlier searches (most recent last) and searches gone back from (most recent last).
    pub back: Vec<Snapshot>,
    pub forward: Vec<Snapshot>,
    /// Whether the current results come from searching within earlier results.
    pub refined: bool,
    /// The index that supplied the candidates of the current search, if any.
    pub via_index: Option<String>,
    /// Document settings used instead of the form's for the next start.
    documents_override: Option<wedjat_core::DocumentOptions>,
    /// Term index (for term colours) of each span of each matching line, by (result, line).
    pub term_cache: HashMap<(usize, u64), Vec<u8>>,
    /// Colour source code in the viewer (from the settings).
    pub syntax_colouring: bool,
    /// Whether the first-result alert was given for the running search.
    pub found_alerted: bool,
    pub title: String,
    search: Option<Search>,
    pub results: Vec<FileHit>,
    pub messages: Vec<Message>,
    pub stats: Option<Stats>,
    pub error: Option<String>,
    /// Indices into `results`, filtered and sorted, in display order.
    pub view: Vec<usize>,
    view_dirty: bool,
    last_rebuild: Instant,
    pub sort: Option<(Column, bool)>,
    pub show_filters: bool,
    pub filter_text: Vec<String>,
    filters: Vec<ColumnFilter>,
    pub filter_errors: Vec<Option<String>>,
    /// Selected result indices (into `results`).
    pub selection: BTreeSet<usize>,
    anchor: Option<usize>,
    pub detail: DetailTab,
    pub viewer: Option<Viewer>,
    /// Matching lines whose surrounding lines are expanded: (result index, line number).
    pub expanded: HashSet<(usize, u64)>,
    highlighter: Option<Highlighter>,
    /// Search locations (absolute), used to show folders relative to them.
    bases: Vec<std::path::PathBuf>,
    /// Document settings of the last search, so the viewer reads files the same way.
    documents: wedjat_core::DocumentOptions,
    /// Archive and mail settings of the last search, to read entries back the same way.
    pub containers: wedjat_core::ContainerOptions,
}

impl SearchTab {
    pub fn new(form: CriteriaForm) -> Self {
        let n = Column::ALL.len();
        SearchTab {
            title: form.title(),
            form,
            back: Vec::new(),
            forward: Vec::new(),
            refined: false,
            via_index: None,
            documents_override: None,
            term_cache: HashMap::new(),
            syntax_colouring: true,
            found_alerted: false,
            search: None,
            results: Vec::new(),
            messages: Vec::new(),
            stats: None,
            error: None,
            view: Vec::new(),
            view_dirty: false,
            last_rebuild: Instant::now(),
            sort: None,
            show_filters: false,
            filter_text: vec![String::new(); n],
            filters: vec![ColumnFilter::None; n],
            filter_errors: vec![None; n],
            selection: BTreeSet::new(),
            anchor: None,
            detail: DetailTab::Matches,
            viewer: None,
            expanded: HashSet::new(),
            highlighter: None,
            bases: Vec::new(),
            documents: wedjat_core::DocumentOptions::default(),
            containers: wedjat_core::ContainerOptions::default(),
        }
    }

    pub fn is_running(&self) -> bool {
        self.search.is_some()
    }

    /// Starts a new search with the current criteria, replacing previous results.
    pub fn start(&mut self) {
        self.start_with(None);
    }

    /// Searches again within the given earlier results (all of them or the selected ones).
    /// Searches the candidates an index found (the results are those of a normal search).
    /// `documents` replaces the form's document settings (an index that recognises text
    /// in pictures has its candidates checked the same way).
    pub fn start_indexed(
        &mut self,
        paths: Vec<PathBuf>,
        index: &str,
        documents: Option<wedjat_core::DocumentOptions>,
    ) {
        self.documents_override = documents;
        self.start_with(Some(paths));
        self.documents_override = None;
        self.refined = false;
        self.via_index = Some(index.to_string());
    }

    pub fn start_within(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            self.error = Some("there are no results to search within".into());
            return;
        }
        self.start_with(Some(paths));
    }

    fn start_with(&mut self, restrict: Option<Vec<PathBuf>>) {
        self.stop();
        let (criteria, mut options) = match self.form.build() {
            Ok(x) => x,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        if let Some(d) = self.documents_override.clone() {
            options.documents = d;
        }
        if let Some(done) = self.snapshot() {
            self.back.push(done);
            if self.back.len() > MAX_STEPS {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        self.search = None;
        self.found_alerted = false;
        self.error = None;
        self.results.clear();
        self.messages.clear();
        self.stats = None;
        self.reset_view();
        self.refined = restrict.is_some();
        self.via_index = None;
        self.apply_form_state(&criteria, &options);
        options.restrict_to = restrict;
        match wedjat_core::start(criteria, options) {
            Ok(s) => self.search = Some(s),
            Err(e) => self.error = Some(e),
        }
    }

    /// Clears the selection, viewer and view caches before showing other results.
    fn reset_view(&mut self) {
        self.view.clear();
        self.selection.clear();
        self.anchor = None;
        self.viewer = None;
        self.expanded.clear();
        self.term_cache.clear();
        self.title = self.form.title();
    }

    /// Sets what the viewer and result list derive from the criteria: highlighting, document
    /// and archive settings, and the base folders used to shorten displayed folders.
    fn apply_form_state(
        &mut self,
        criteria: &wedjat_core::SearchCriteria,
        options: &wedjat_core::SearchOptions,
    ) {
        self.highlighter = Highlighter::new(criteria, options).ok();
        self.documents = options.documents.clone();
        self.containers = options.containers.clone();
        let cwd = std::env::current_dir().unwrap_or_default();
        self.bases = wedjat_expr::locations::parse(&criteria.locations)
            .into_iter()
            .filter_map(|e| match e {
                wedjat_expr::locations::LocationEntry::Path(p) => Some(cwd.join(p)),
                _ => None,
            })
            .collect();
        self.bases
            .sort_by_key(|b| std::cmp::Reverse(b.as_os_str().len()));
    }

    /// The finished search shown now, if any.
    pub fn snapshot(&self) -> Option<Snapshot> {
        if self.is_running() || self.stats.is_none() {
            return None;
        }
        Some(Snapshot {
            form: self.form.clone(),
            results: self.results.clone(),
            messages: self.messages.clone(),
            stats: self.stats,
            refined: self.refined,
        })
    }

    /// Shows a finished search once more, without running it.
    pub fn restore(&mut self, s: Snapshot) {
        self.stop();
        self.search = None;
        self.form = s.form;
        self.results = s.results;
        self.messages = s.messages;
        self.stats = s.stats;
        self.refined = s.refined;
        self.error = None;
        self.reset_view();
        if let Ok((criteria, options)) = self.form.build() {
            self.apply_form_state(&criteria, &options);
        }
        self.force_refresh();
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty() && !self.is_running()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty() && !self.is_running()
    }

    /// Back to the previous search (its results as they were).
    pub fn go_back(&mut self) {
        if !self.can_go_back() {
            return;
        }
        let Some(previous) = self.back.pop() else {
            return;
        };
        if let Some(current) = self.snapshot() {
            self.forward.push(current);
        }
        self.restore(previous);
    }

    pub fn go_forward(&mut self) {
        if !self.can_go_forward() {
            return;
        }
        let Some(next) = self.forward.pop() else {
            return;
        };
        if let Some(current) = self.snapshot() {
            self.back.push(current);
        }
        self.restore(next);
    }

    /// Term index of each span of the `pos`-th matching line of result `result` (computed
    /// once, for term colours).
    pub fn term_indices(&mut self, result: usize, pos: usize) -> Vec<u8> {
        let Some(line) = self.results.get(result).and_then(|h| h.lines.get(pos)) else {
            return Vec::new();
        };
        if let Some(v) = self.term_cache.get(&(result, line.number)) {
            return v.clone();
        }
        let v: Vec<u8> = line
            .spans
            .iter()
            .map(|&span| {
                self.highlighter
                    .as_ref()
                    .and_then(|h| h.term_index(&line.text, span))
                    .map_or(u8::MAX, |i| u8::try_from(i).unwrap_or(u8::MAX))
            })
            .collect();
        self.term_cache.insert((result, line.number), v.clone());
        v
    }

    pub fn stop(&mut self) {
        if let Some(s) = &self.search {
            s.cancel();
        }
    }

    /// Takes the events that arrived since the last frame (within a small time budget).
    /// Returns true when something changed.
    pub fn poll(&mut self) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        let deadline = Instant::now() + Duration::from_millis(8);
        let mut changed = false;
        let mut finished = None;
        while let Ok(event) = search.events().try_recv() {
            changed = true;
            match event {
                SearchEvent::Found(hit) => {
                    self.results.push(*hit);
                    self.view_dirty = true;
                }
                SearchEvent::Message(m) => self.messages.push(m),
                SearchEvent::Finished(stats) => {
                    finished = Some(stats);
                    break;
                }
            }
            if Instant::now() > deadline {
                break;
            }
        }
        if let Some(stats) = finished {
            self.stats = Some(stats);
            self.search = None;
            self.view_dirty = true;
        }
        changed
    }

    /// The folder of `hit` relative to the search location it was found in.
    pub fn display_folder(&self, hit: &FileHit) -> String {
        for base in &self.bases {
            if let Ok(rel) = hit.folder.strip_prefix(base) {
                let name = base
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| base.display().to_string());
                return if rel.as_os_str().is_empty() {
                    name
                } else {
                    format!("{name}{}{}", std::path::MAIN_SEPARATOR, rel.display())
                };
            }
        }
        hit.folder.display().to_string()
    }

    /// Statistics so far (live while running).
    pub fn current_stats(&self) -> Option<Stats> {
        self.search.as_ref().map(Search::stats).or(self.stats)
    }

    /// Recomputes the filtered, sorted view when results or filters changed.
    pub fn refresh_view(&mut self) {
        if !self.view_dirty {
            return;
        }
        let simple =
            self.sort.is_none() && self.filters.iter().all(|f| matches!(f, ColumnFilter::None));
        if simple {
            let start = self.view.len();
            self.view.extend(start..self.results.len());
            self.view_dirty = false;
            return;
        }
        if self.is_running() && self.last_rebuild.elapsed() < Duration::from_millis(250) {
            return;
        }
        self.last_rebuild = Instant::now();
        self.view_dirty = false;
        let results = &self.results;
        let filters = &self.filters;
        let mut view: Vec<usize> = (0..results.len())
            .filter(|&i| {
                Column::ALL
                    .iter()
                    .zip(filters)
                    .all(|(c, f)| f.accepts(*c, &results[i]))
            })
            .collect();
        if let Some((col, ascending)) = self.sort {
            view.sort_by(|&a, &b| {
                let o = col.compare(&results[a], &results[b]);
                if ascending { o } else { o.reverse() }
            });
        }
        self.view = view;
    }

    /// Header click: sort by `col`, toggling the direction on repeated clicks.
    pub fn toggle_sort(&mut self, col: Column) {
        self.sort = match self.sort {
            Some((c, asc)) if c == col => Some((c, !asc)),
            _ => Some((col, true)),
        };
        self.force_refresh();
    }

    pub fn set_filter(&mut self, col: Column, text: String) {
        let i = col.index();
        match ColumnFilter::compile(col, &text) {
            Ok(f) => {
                self.filters[i] = f;
                self.filter_errors[i] = None;
            }
            Err(e) => self.filter_errors[i] = Some(e),
        }
        self.filter_text[i] = text;
        self.force_refresh();
    }

    pub fn clear_filters(&mut self) {
        for col in Column::ALL {
            self.set_filter(col, String::new());
        }
    }

    fn force_refresh(&mut self) {
        self.view_dirty = true;
        self.last_rebuild = Instant::now() - Duration::from_secs(1);
        self.view.clear();
        self.refresh_view();
    }

    /// Row click at display position `pos`, with Ctrl/Cmd (`toggle`) or Shift (`range`).
    pub fn click_row(&mut self, pos: usize, toggle: bool, range: bool) {
        let Some(&idx) = self.view.get(pos) else {
            return;
        };
        if range {
            let from = self.anchor.unwrap_or(pos);
            let (a, b) = if from <= pos {
                (from, pos)
            } else {
                (pos, from)
            };
            if !toggle {
                self.selection.clear();
            }
            self.selection.extend(self.view[a..=b].iter().copied());
        } else if toggle {
            if !self.selection.remove(&idx) {
                self.selection.insert(idx);
            }
            self.anchor = Some(pos);
        } else {
            self.selection.clear();
            self.selection.insert(idx);
            self.anchor = Some(pos);
        }
        self.sync_viewer();
    }

    pub fn select_all(&mut self) {
        self.selection = self.view.iter().copied().collect();
    }

    /// Selected results in display order.
    pub fn selected(&self) -> Vec<&FileHit> {
        self.view
            .iter()
            .filter(|i| self.selection.contains(i))
            .map(|&i| &self.results[i])
            .collect()
    }

    /// The first selected result, in display order.
    pub fn focused(&self) -> Option<&FileHit> {
        self.view
            .iter()
            .find(|i| self.selection.contains(i))
            .map(|&i| &self.results[i])
    }

    /// Loads the focused file into the viewer if the viewer is showing another file.
    pub fn sync_viewer(&mut self) {
        if self.detail != DetailTab::Viewer {
            return;
        }
        let Some(hit) = self.focused() else {
            self.viewer = None;
            return;
        };
        if hit.is_dir {
            self.viewer = None;
            return;
        }
        if self.viewer.as_ref().is_some_and(|v| v.path == hit.path) {
            return;
        }
        let path = hit.path.clone();
        let source = hit.source.clone();
        let size = hit.size;
        self.viewer = Some(Viewer::load(
            path,
            source.as_ref(),
            size,
            self.highlighter.as_ref(),
            &self.documents,
            &self.containers,
            self.syntax_colouring,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn hit(name: &str, size: u64) -> FileHit {
        FileHit {
            path: PathBuf::from("/d").join(name),
            name: name.into(),
            folder: PathBuf::from("/d"),
            is_dir: false,
            size,
            modified: None,
            created: None,
            accessed: None,
            depth: 1,
            hit_count: 0,
            matched_lines: 0,
            lines: Vec::new(),
            encoding: None,
            source: None,
        }
    }

    fn tab_with(names: &[(&str, u64)]) -> SearchTab {
        let mut t = SearchTab::new(CriteriaForm::default());
        t.results = names.iter().map(|(n, s)| hit(n, *s)).collect();
        t.view_dirty = true;
        t.refresh_view();
        t
    }

    #[test]
    fn sorting_and_filtering() {
        let mut t = tab_with(&[("b.txt", 30), ("a.txt", 10), ("c.log", 20)]);
        assert_eq!(t.view, vec![0, 1, 2]);
        t.toggle_sort(Column::Name);
        assert_eq!(t.view, vec![1, 0, 2]);
        t.toggle_sort(Column::Name);
        assert_eq!(t.view, vec![2, 0, 1]);
        t.toggle_sort(Column::Size);
        assert_eq!(t.view, vec![1, 2, 0]);
        t.set_filter(Column::Name, "txt".into());
        assert_eq!(t.view, vec![1, 0]);
        t.set_filter(Column::Name, "(bad".into());
        assert!(t.filter_errors[Column::Name.index()].is_some());
        t.clear_filters();
        assert_eq!(t.view.len(), 3);
    }

    #[test]
    fn selection_with_modifiers() {
        let mut t = tab_with(&[("a", 1), ("b", 2), ("c", 3), ("d", 4)]);
        t.click_row(1, false, false);
        assert_eq!(t.selection.iter().copied().collect::<Vec<_>>(), vec![1]);
        t.click_row(3, false, true);
        assert_eq!(
            t.selection.iter().copied().collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        t.click_row(2, true, false);
        assert_eq!(t.selection.iter().copied().collect::<Vec<_>>(), vec![1, 3]);
        t.select_all();
        assert_eq!(t.selected().len(), 4);
        assert_eq!(t.focused().unwrap().name, "a");
    }
}
