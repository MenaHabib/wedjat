// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Folders that may or may not be searched (set by an administrator's policy).

use std::path::{Path, PathBuf};

/// Path comparison key: components, lower-cased where file names are case-insensitive.
fn key(p: &Path) -> Vec<String> {
    let fold = cfg!(any(windows, target_os = "macos"));
    p.components()
        .map(|c| {
            let s = c.as_os_str().to_string_lossy();
            if fold {
                s.to_lowercase()
            } else {
                s.into_owned()
            }
        })
        .collect()
}

fn under(path: &[String], base: &[String]) -> bool {
    path.len() >= base.len() && path[..base.len()] == *base
}

/// The folder rules of a policy, ready for checking paths.
#[derive(Debug, Clone, Default)]
pub struct PathRules {
    allowed: Vec<Vec<String>>,
    denied: Vec<Vec<String>>,
}

impl PathRules {
    /// Rules from allowed folders (empty: all) and folders that are never searched.
    pub fn new(allowed: &[PathBuf], denied: &[PathBuf]) -> Self {
        PathRules {
            allowed: allowed.iter().map(|p| key(p)).collect(),
            denied: denied.iter().map(|p| key(p)).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.allowed.is_empty() && self.denied.is_empty()
    }

    /// Whether an item may be searched.
    pub fn permits(&self, path: &Path) -> bool {
        let k = key(path);
        (self.allowed.is_empty() || self.allowed.iter().any(|a| under(&k, a)))
            && !self.denied.iter().any(|d| under(&k, d))
    }

    /// Whether a folder must be entered (it is, or leads to, a folder that may be searched).
    pub fn may_enter(&self, dir: &Path) -> bool {
        let k = key(dir);
        !self.denied.iter().any(|d| under(&k, d))
            && (self.allowed.is_empty()
                || self.allowed.iter().any(|a| under(&k, a) || under(a, &k)))
    }
}
