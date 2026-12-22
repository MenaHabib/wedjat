// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Wedjat's own files: saved searches, saved tabs (with results and Back/Forward steps) and
//! workspaces (every tab). They are JSON documents with a `format` and `version` field.

use crate::form::CriteriaForm;
use crate::tab::Snapshot;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SEARCH_EXT: &str = "wedjat-search";
pub const TAB_EXT: &str = "wedjat-tab";
pub const WORKSPACE_EXT: &str = "wedjat-workspace";
const VERSION: u32 = 1;

/// A saved search: its criteria, and optionally every setting of the form.
#[derive(Debug, Serialize, Deserialize)]
pub struct SearchFile {
    pub format: String,
    pub version: u32,
    pub with_settings: bool,
    pub form: CriteriaForm,
}

/// A saved tab: the search shown, plus its Back and Forward steps.
#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TabState {
    pub current: Snapshot,
    pub back: Vec<Snapshot>,
    pub forward: Vec<Snapshot>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TabFile {
    pub format: String,
    pub version: u32,
    pub tab: TabState,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct WorkspaceFile {
    pub format: String,
    pub version: u32,
    pub active: usize,
    pub tabs: Vec<TabState>,
}

impl SearchFile {
    pub fn new(form: CriteriaForm, with_settings: bool) -> Self {
        SearchFile {
            format: SEARCH_EXT.into(),
            version: VERSION,
            with_settings,
            form,
        }
    }
}

impl TabFile {
    pub fn new(tab: TabState) -> Self {
        TabFile {
            format: TAB_EXT.into(),
            version: VERSION,
            tab,
        }
    }
}

impl WorkspaceFile {
    pub fn new(tabs: Vec<TabState>, active: usize) -> Self {
        WorkspaceFile {
            format: WORKSPACE_EXT.into(),
            version: VERSION,
            active,
            tabs,
        }
    }
}

/// A file that was read, before anything in it is used.
pub enum Opened {
    Search(Box<SearchFile>),
    Tab(Box<TabState>),
    Workspace(WorkspaceFile),
}

impl Opened {
    /// Reads a saved search, tab or workspace, by its file type.
    pub fn read(path: &Path) -> Result<Opened, String> {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let mut opened = match ext.as_str() {
            TAB_EXT => Opened::Tab(Box::new(read::<TabFile>(path, TAB_EXT)?.tab)),
            WORKSPACE_EXT => Opened::Workspace(read(path, WORKSPACE_EXT)?),
            _ => Opened::Search(Box::new(read(path, SEARCH_EXT)?)),
        };
        opened.each_form(&mut CriteriaForm::clear_local);
        opened.drop_forbidden();
        Ok(opened)
    }

    /// Takes out saved results that the administrator's policy blocks on this computer.
    fn drop_forbidden(&mut self) {
        let tabs = match self {
            Opened::Search(_) => return,
            Opened::Tab(t) => std::slice::from_mut(&mut **t),
            Opened::Workspace(w) => &mut w.tabs[..],
        };
        for t in tabs {
            for s in [&mut t.current]
                .into_iter()
                .chain(&mut t.back)
                .chain(&mut t.forward)
            {
                s.results.retain(|h| {
                    let on_disk = h.source.as_ref().map_or(&h.path, |s| &s.container);
                    wedjat_core::policy::check(on_disk).is_ok()
                });
            }
        }
    }

    fn each_form(&mut self, f: &mut dyn FnMut(&mut CriteriaForm)) {
        let mut tab = |t: &mut TabState| {
            f(&mut t.current.form);
            for s in t.back.iter_mut().chain(&mut t.forward) {
                f(&mut s.form);
            }
        };
        match self {
            Opened::Tab(t) => tab(t),
            Opened::Workspace(w) => w.tabs.iter_mut().for_each(tab),
            Opened::Search(s) => {
                if !s.with_settings {
                    // Only the criteria of such a file are used.
                    s.form.clear_programs();
                }
                f(&mut s.form);
            }
        }
    }

    /// The programs and scripts that searches of this file would run. A file may come from
    /// anybody, so these are only used when the user agrees.
    pub fn programs(&mut self) -> Vec<String> {
        let mut found = Vec::new();
        self.each_form(&mut |f| {
            for p in f.programs() {
                if !found.contains(&p) {
                    found.push(p);
                }
            }
        });
        found
    }

    pub fn clear_programs(&mut self) {
        self.each_form(&mut CriteriaForm::clear_programs);
    }
}

/// Writes `value` as JSON. Saving a search without settings stores only the criteria fields
/// that matter; the rest are written too but ignored when loading.
pub fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    wedjat_core::paths::write_atomic(path, text.as_bytes())
}

/// Reads a Wedjat file and checks that it is of the expected kind.
pub fn read<T: DeserializeOwned>(path: &Path, format: &str) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("{}: not a Wedjat file ({e})", path.display()))?;
    let found = value.get("format").and_then(|f| f.as_str()).unwrap_or("");
    if found != format {
        return Err(format!(
            "{}: this is not a {} file",
            path.display(),
            describe(format)
        ));
    }
    let version = value
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if version > u64::from(VERSION) {
        return Err(format!(
            "{}: saved by a newer Wedjat (file version {version})",
            path.display()
        ));
    }
    serde_json::from_value(value).map_err(|e| format!("{}: {e}", path.display()))
}

fn describe(format: &str) -> &'static str {
    match format {
        SEARCH_EXT => "saved search",
        TAB_EXT => "saved tab",
        _ => "workspace",
    }
}

/// Asks where to save a file of the given kind; adds the extension when missing.
pub fn ask_save(ext: &str, suggested: &str) -> Option<PathBuf> {
    let mut path = rfd::FileDialog::new()
        .set_title(format!("Save {}", describe(ext)))
        .add_filter(describe(ext), &[ext])
        .set_file_name(format!("{suggested}.{ext}"))
        .save_file()?;
    if path.extension().is_none_or(|e| e != ext) {
        let mut name = path.file_name()?.to_os_string();
        name.push(format!(".{ext}"));
        path.set_file_name(name);
    }
    Some(path)
}

/// Asks for a file of the given kind to open.
pub fn ask_open(ext: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(format!("Open {}", describe(ext)))
        .add_filter(describe(ext), &[ext])
        .add_filter("All files", &["*"])
        .pick_file()
}

/// A file-name-friendly version of a tab title.
pub fn file_stem(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let s = s.trim_matches('_').to_string();
    if s.is_empty() { "search".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_kind_check() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wedjat-search");
        let form = CriteriaForm {
            name: "*.txt".into(),
            ..CriteriaForm::default()
        };
        write(&p, &SearchFile::new(form.clone(), false)).unwrap();
        let back: SearchFile = read(&p, SEARCH_EXT).unwrap();
        assert_eq!(back.form, form);
        assert!(
            read::<TabFile>(&p, TAB_EXT)
                .unwrap_err()
                .contains("not a saved tab")
        );
        assert_eq!(file_stem("a/b: c"), "a_b__c");
        let mut form = form;
        form.script_code = "function file_filter() end".into();
        write(&p, &SearchFile::new(form.clone(), false)).unwrap();
        assert!(Opened::read(&p).unwrap().programs().is_empty());
        write(&p, &SearchFile::new(form, true)).unwrap();
        let mut opened = Opened::read(&p).unwrap();
        assert_eq!(opened.programs().len(), 1);
        opened.clear_programs();
        assert!(opened.programs().is_empty());
    }
}
