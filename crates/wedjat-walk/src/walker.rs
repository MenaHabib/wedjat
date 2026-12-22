// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Parallel traversal of resolved search roots.

use crate::location::{Resolved, Root};
use ignore::{WalkBuilder, WalkState};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Traversal options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalkOptions {
    pub subfolders: bool,
    pub follow_links: bool,
    /// Worker threads (0 = one per CPU core).
    pub threads: usize,
}

impl Default for WalkOptions {
    fn default() -> Self {
        WalkOptions {
            subfolders: true,
            follow_links: false,
            threads: 0,
        }
    }
}

/// A file or folder found during traversal.
#[derive(Debug)]
pub struct Entry {
    pub path: PathBuf,
    /// Depth below the search root (items directly inside the root have depth 1; a root that
    /// is itself a file has depth 0).
    pub depth: usize,
    pub is_dir: bool,
    pub metadata: Option<Metadata>,
}

/// Something reported by [`walk`].
#[derive(Debug)]
pub enum WalkEvent {
    Entry(Entry),
    Error {
        path: Option<PathBuf>,
        message: String,
    },
}

/// Walks every root of `resolved` and calls `visit` (from several threads) for each item that
/// passes the location rules. Returns early when `cancel` becomes true.
pub fn walk(
    resolved: &Resolved,
    opts: &WalkOptions,
    cancel: &AtomicBool,
    visit: &(dyn Fn(WalkEvent) + Sync),
) {
    let shared = Arc::new(resolved.clone());
    for root_index in 0..shared.roots.len() {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        walk_root(&shared, root_index, opts, cancel, visit);
    }
}

fn walk_root(
    shared: &Arc<Resolved>,
    root_index: usize,
    opts: &WalkOptions,
    cancel: &AtomicBool,
    visit: &(dyn Fn(WalkEvent) + Sync),
) {
    let root: &Root = &shared.roots[root_index];
    if !root.base.exists() {
        visit(WalkEvent::Error {
            path: Some(root.base.clone()),
            message: "location not found".into(),
        });
        return;
    }
    if shared.is_excluded(&root.base) {
        return;
    }
    if !shared.rules.may_enter(&root.base) {
        visit(WalkEvent::Error {
            path: Some(root.base.clone()),
            message: "this location may not be searched (administrator policy)".into(),
        });
        return;
    }
    let parts = root.parts.len();
    // A location that is a single file is reported directly: starting a walker (with its
    // threads) for each of thousands of listed files would cost far more than the search.
    if parts == 0
        && let Ok(metadata) = std::fs::metadata(&root.base)
        && metadata.is_file()
    {
        let allowed = shared.rules.permits(&root.base);
        if allowed
            && (shared.only_under.is_empty()
                || passes_include(shared, &root.base, &root.base, false))
        {
            visit(WalkEvent::Entry(Entry {
                path: root.base.clone(),
                depth: 0,
                is_dir: false,
                metadata: Some(metadata),
            }));
        }
        return;
    }
    let mut builder = WalkBuilder::new(&root.base);
    builder
        .standard_filters(false)
        .follow_links(opts.follow_links)
        .threads(opts.threads)
        .max_depth((!opts.subfolders).then_some(parts + 1));

    let filter_data = Arc::clone(shared);
    builder.filter_entry(move |entry| {
        let depth = entry.depth();
        if depth == 0 {
            return true;
        }
        if filter_data.is_excluded(entry.path()) {
            return false;
        }
        let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
        if !is_dir {
            return filter_data.rules.permits(entry.path());
        }
        if !filter_data.rules.may_enter(entry.path()) {
            return false;
        }
        let name = entry.file_name().to_string_lossy();
        if filter_data.skip.iter().any(|f| f.is_match(&name)) {
            return false;
        }
        let root = &filter_data.roots[root_index];
        if depth <= root.parts.len() {
            return root.parts[depth - 1].is_match(&name);
        }
        true
    });

    let base = root.base.clone();
    let include = !shared.only_under.is_empty();
    builder.build_parallel().run(|| {
        let shared = Arc::clone(shared);
        let base = base.clone();
        Box::new(move |result| {
            if cancel.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let entry = match result {
                Ok(e) => e,
                Err(err) => {
                    visit(WalkEvent::Error {
                        path: None,
                        message: err.to_string(),
                    });
                    return WalkState::Continue;
                }
            };
            let depth = entry.depth();
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            if depth == 0 && is_dir {
                return WalkState::Continue;
            }
            // Regex locations: only report items at or below the fully matched folder level.
            if parts > 0 && (depth < parts || (depth == parts && !is_dir)) {
                return WalkState::Continue;
            }
            if include && !passes_include(&shared, &base, entry.path(), is_dir) {
                return WalkState::Continue;
            }
            if is_dir && !shared.rules.permits(entry.path()) {
                // A folder above an allowed folder: walked through, not reported.
                return WalkState::Continue;
            }
            let metadata = entry.metadata().ok();
            visit(WalkEvent::Entry(Entry {
                path: entry.into_path(),
                depth,
                is_dir,
                metadata,
            }));
            WalkState::Continue
        })
    });
}

/// With `folder:` filters, an item is reported only when some folder on its path below the root
/// (the item itself, if it is a folder) matches one of them.
fn passes_include(shared: &Resolved, base: &Path, path: &Path, is_dir: bool) -> bool {
    let Ok(rel) = path.strip_prefix(base) else {
        return false;
    };
    let mut names: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if !is_dir {
        names.pop();
    }
    names
        .iter()
        .any(|n| shared.only_under.iter().any(|f| f.is_match(n)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::{LocationSyntax, resolve};
    use std::sync::Mutex;

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        for sub in [
            "src/finance",
            "src/.cache",
            "src/other",
            "build/x/stable",
            "build/y/beta",
        ] {
            std::fs::create_dir_all(p.join(sub)).unwrap();
        }
        for f in [
            "top.txt",
            "src/finance/ledger.txt",
            "src/.cache/entries",
            "src/other/notes.txt",
            "build/x/stable/app.bin",
            "build/y/beta/app.bin",
        ] {
            std::fs::write(p.join(f), "x").unwrap();
        }
        dir
    }

    fn collect(locations: &str, ty: LocationSyntax, opts: WalkOptions, cwd: &Path) -> Vec<String> {
        let resolved = resolve(locations, &[], ty, cwd).unwrap();
        let found = Mutex::new(Vec::new());
        walk(&resolved, &opts, &AtomicBool::new(false), &|ev| {
            if let WalkEvent::Entry(e) = ev {
                let rel = e
                    .path
                    .strip_prefix(cwd)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                found.lock().unwrap().push(rel);
            }
        });
        let mut v = found.into_inner().unwrap();
        v.sort();
        v
    }

    #[test]
    fn walks_everything() {
        let t = tree();
        let all = collect(".", LocationSyntax::Plain, WalkOptions::default(), t.path());
        assert!(all.iter().any(|p| p.ends_with("src/.cache/entries")));
        assert!(all.iter().any(|p| p.ends_with("top.txt")));
    }

    #[test]
    fn exclusions_and_filters() {
        let t = tree();
        let found = collect(
            "src;skip:.cache",
            LocationSyntax::Plain,
            WalkOptions::default(),
            t.path(),
        );
        assert!(!found.iter().any(|p| p.contains(".cache")));
        let found = collect(
            "src;folder:finance",
            LocationSyntax::Plain,
            WalkOptions::default(),
            t.path(),
        );
        assert_eq!(found, vec!["src/finance", "src/finance/ledger.txt"]);
        let excl = format!("src;!{}", t.path().join("src").join("other").display());
        let found = collect(
            &excl,
            LocationSyntax::Plain,
            WalkOptions::default(),
            t.path(),
        );
        assert!(!found.iter().any(|p| p.contains("other")));
    }

    #[test]
    fn no_subfolders() {
        let t = tree();
        let opts = WalkOptions {
            subfolders: false,
            ..WalkOptions::default()
        };
        let found = collect(".", LocationSyntax::Plain, opts, t.path());
        assert_eq!(found, vec!["build", "src", "top.txt"]);
    }

    #[test]
    fn regex_location() {
        let t = tree();
        let locations = format!("{}/build/.*/stable", t.path().display()).replace('\\', "/");
        let found = collect(
            &locations,
            LocationSyntax::Regex,
            WalkOptions::default(),
            t.path(),
        );
        assert_eq!(found, vec!["build/x/stable", "build/x/stable/app.bin"]);
    }

    #[test]
    fn single_file_and_missing_location() {
        let t = tree();
        let found = collect(
            "top.txt",
            LocationSyntax::Plain,
            WalkOptions::default(),
            t.path(),
        );
        assert_eq!(found, vec!["top.txt"]);
        let resolved = resolve("missing-dir", &[], LocationSyntax::Plain, t.path()).unwrap();
        let errors = Mutex::new(0);
        walk(
            &resolved,
            &WalkOptions::default(),
            &AtomicBool::new(false),
            &|ev| {
                if let WalkEvent::Error { .. } = ev {
                    *errors.lock().unwrap() += 1;
                }
            },
        );
        assert_eq!(errors.into_inner().unwrap(), 1);
    }
}
