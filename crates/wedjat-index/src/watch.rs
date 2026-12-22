// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Watching an index's locations for changes, so it can be kept up to date while Wedjat runs.

use crate::WedjatIndex;
use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};
use std::path::PathBuf;
use std::time::Duration;

/// What a watcher saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// These paths changed.
    Paths(Vec<PathBuf>),
    /// Too much changed at once to be told apart: the index needs a full update.
    Everything,
}

/// Watches folders; changes are reported in batches after things settle. Stops when dropped.
pub struct Watcher {
    _debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
}

/// The folders an index covers (the bases of its locations).
pub fn roots_of(ix: &WedjatIndex) -> Result<Vec<PathBuf>, String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let r = wedjat_walk::resolve(&ix.def.locations, &[], ix.def.location_syntax, &cwd)?;
    Ok(r.roots
        .into_iter()
        .map(|root| root.base)
        .filter(|b| b.exists())
        .collect())
}

/// Starts watching `roots`. `changed` receives the changed paths (deduplicated) about two
/// seconds after the last change in a burst; `failed` receives watcher errors. Changes below
/// `ignore` (the index's own folder, at least) are not reported.
pub fn watch(
    roots: &[PathBuf],
    ignore: Vec<PathBuf>,
    changed: impl Fn(Change) + Send + 'static,
    failed: impl Fn(String) + Send + 'static,
) -> Result<Watcher, String> {
    let mut debouncer = new_debouncer(
        Duration::from_secs(2),
        None,
        move |result: DebounceEventResult| match result {
            Ok(events) => {
                if events.iter().any(|e| e.event.need_rescan()) {
                    changed(Change::Everything);
                    return;
                }
                let mut paths: Vec<PathBuf> = events
                    .into_iter()
                    // Reading files is no change.
                    .filter(|e| !e.event.kind.is_access())
                    .flat_map(|e| e.event.paths)
                    .filter(|p| !ignore.iter().any(|i| wedjat_walk::path_starts_with(p, i)))
                    .collect();
                paths.sort();
                paths.dedup();
                if !paths.is_empty() {
                    changed(Change::Paths(paths));
                }
            }
            Err(errors) => {
                for e in errors {
                    failed(e.to_string());
                }
            }
        },
    )
    .map_err(|e| e.to_string())?;
    for root in roots {
        debouncer
            .watch(root, RecursiveMode::Recursive)
            .map_err(|e| format!("{}: {e}", root.display()))?;
    }
    Ok(Watcher {
        _debouncer: debouncer,
    })
}
