// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Folders that may or may not be searched (set by an administrator's policy).

use std::path::{Component, Path, PathBuf};

/// Path comparison key: components with `.` and `..` resolved, lower-cased where file names are
/// case-insensitive.
fn key(p: &Path) -> Vec<String> {
    let fold = cfg!(any(windows, target_os = "macos"));
    let mut out: Vec<String> = Vec::new();
    for c in p.components() {
        let s = match c {
            Component::CurDir => continue,
            Component::ParentDir => {
                // `..` of the root is the root.
                if out.last().is_some_and(|l| l != "/" && !l.ends_with(':')) {
                    out.pop();
                }
                continue;
            }
            Component::RootDir => "/".to_string(),
            Component::Prefix(x) => {
                use std::path::Prefix;
                match x.kind() {
                    Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
                        format!("{}:", char::from(d).to_ascii_lowercase())
                    }
                    Prefix::UNC(a, b) | Prefix::VerbatimUNC(a, b) => {
                        format!("//{}/{}:", a.to_string_lossy(), b.to_string_lossy())
                    }
                    _ => x.as_os_str().to_string_lossy().into_owned(),
                }
            }
            Component::Normal(n) => n.to_string_lossy().into_owned(),
        };
        out.push(if fold { s.to_lowercase() } else { s });
    }
    out
}

fn under(path: &[String], base: &[String]) -> bool {
    path.len() >= base.len() && path[..base.len()] == *base
}

/// Where a path really is: links and `..` resolved. The part that doesn't exist is kept.
pub fn real_path(path: &Path) -> PathBuf {
    if let Ok(p) = std::fs::canonicalize(path) {
        return p;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => {
            real_path(parent).join(name)
        }
        _ => path.to_path_buf(),
    }
}

/// The folder rules of a policy, ready for checking paths.
///
/// [`permits`](Self::permits) and [`may_enter`](Self::may_enter) compare the path as given; use
/// [`permits_real`](Self::permits_real) unless links are known to be resolved already.
#[derive(Debug, Clone, Default)]
pub struct PathRules {
    /// Groups of allowed folders; a path must be allowed by every group.
    allowed: Vec<Vec<Vec<String>>>,
    denied: Vec<Vec<String>>,
}

impl PathRules {
    /// Rules from allowed folders (empty: all) and folders that are never searched. Folders
    /// that are links stand for the folders they lead to as well.
    pub fn new(allowed: &[PathBuf], denied: &[PathBuf]) -> Self {
        let keys = |v: &[PathBuf]| -> Vec<Vec<String>> {
            let mut out: Vec<Vec<String>> = Vec::new();
            for p in v {
                for k in [key(p), key(&real_path(p))] {
                    if !out.contains(&k) {
                        out.push(k);
                    }
                }
            }
            out
        };
        PathRules {
            allowed: if allowed.is_empty() {
                Vec::new()
            } else {
                vec![keys(allowed)]
            },
            denied: keys(denied),
        }
    }

    /// Rules that permit only what both rules permit.
    #[must_use]
    pub fn and(mut self, other: PathRules) -> Self {
        self.allowed.extend(other.allowed);
        self.denied.extend(other.denied);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.allowed.is_empty() && self.denied.is_empty()
    }

    /// Whether an item may be searched.
    pub fn permits(&self, path: &Path) -> bool {
        if self.is_empty() {
            return true;
        }
        let k = key(path);
        self.allowed.iter().all(|g| g.iter().any(|a| under(&k, a)))
            && !self.denied.iter().any(|d| under(&k, d))
    }

    /// Whether the item a path leads to may be searched, with links and `..` resolved.
    pub fn permits_real(&self, path: &Path) -> bool {
        self.is_empty() || self.permits(&real_path(path))
    }

    /// Whether a folder must be entered (it is, or leads to, a folder that may be searched).
    pub fn may_enter(&self, dir: &Path) -> bool {
        if self.is_empty() {
            return true;
        }
        let k = key(dir);
        !self.denied.iter().any(|d| under(&k, d))
            && self
                .allowed
                .iter()
                .all(|g| g.iter().any(|a| under(&k, a) || under(a, &k)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_folders_and_groups() {
        let r = PathRules::new(&["/data".into()], &["/data/secret".into()]);
        assert!(r.permits(Path::new("/data/x/../y.txt")));
        assert!(!r.permits(Path::new("/data/x/../secret/y.txt")));
        assert!(!r.permits(Path::new("/data/../etc/passwd")));
        let both = r.and(PathRules::new(
            &["/data/public".into(), "/home".into()],
            &[],
        ));
        assert!(both.permits(Path::new("/data/public/a")));
        assert!(!both.permits(Path::new("/home/a")));
        assert!(!both.permits(Path::new("/data/a")));
        assert!(both.may_enter(Path::new("/data")));
        assert!(!both.may_enter(Path::new("/home")));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_resolved() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("secret")).unwrap();
        std::os::unix::fs::symlink(t.path().join("secret"), t.path().join("link")).unwrap();
        let r = PathRules::new(&[], &[t.path().join("secret")]);
        assert!(!r.permits_real(&t.path().join("link").join("a.txt")));
        assert!(r.permits_real(&t.path().join("other").join("a.txt")));
    }
}
