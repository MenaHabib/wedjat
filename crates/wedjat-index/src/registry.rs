// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The list of indexes Wedjat knows: its own indexes, references to indexes kept elsewhere
//! (for example on a network drive, updated by another computer), and groups of indexes.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Rewrites paths stored in a referenced index (`from`) to how this computer sees them (`to`),
/// e.g. `\\server\share` to `/mnt/share`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PathMap {
    pub from: String,
    pub to: String,
}

impl PathMap {
    pub fn apply(maps: &[PathMap], path: &Path) -> PathBuf {
        let s = path.to_string_lossy();
        for m in maps {
            if !m.from.is_empty()
                && let Some(rest) = s.strip_prefix(&m.from)
                // `/data` stands for `/data/x`, not for `/database`.
                && (rest.is_empty()
                    || rest.starts_with(['/', '\\'])
                    || m.from.ends_with(['/', '\\']))
            {
                let rest = rest.trim_start_matches(['/', '\\']);
                let mut out = PathBuf::from(&m.to);
                for part in rest.split(['/', '\\']).filter(|p| !p.is_empty()) {
                    out.push(part);
                }
                return out;
            }
        }
        path.to_path_buf()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexEntry {
    pub name: String,
    pub dir: PathBuf,
    /// A reference to an index updated elsewhere: searched, never updated from here.
    pub reference: bool,
    pub path_map: Vec<PathMap>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub name: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Registry {
    pub indexes: Vec<IndexEntry>,
    pub groups: Vec<Group>,
}

impl Registry {
    /// Where the list is kept (shared by the desktop app and the command-line tools).
    pub fn default_path() -> PathBuf {
        wedjat_core::paths::config_dir().join("indexes.json")
    }

    /// The default folder for a new index called `name`.
    pub fn default_index_dir(name: &str) -> PathBuf {
        let mut safe: String = name
            .chars()
            .take(80)
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if safe != name {
            // Different names must not lead to the same folder.
            let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
            safe.push_str(&format!("-{:08x}", hash as u32));
        }
        wedjat_core::paths::data_dir()
            .join("indexes")
            .join(wedjat_core::safe_file_name(&safe))
    }

    pub fn load(path: &Path) -> Result<Registry, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Registry::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        wedjat_core::paths::write_atomic(path, text.as_bytes())
    }

    /// Changes the list on disk, with other programs kept from changing it at the same time.
    /// Nothing is written when `change` fails.
    pub fn update<T>(
        path: &Path,
        change: impl FnOnce(&mut Registry) -> Result<T, String>,
    ) -> Result<(T, Registry), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let lock_path = path.with_extension("lock");
        let lock = std::fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(|e| format!("{}: {e}", lock_path.display()))?;
        // Held for a moment only; released when the file is closed. Drives without locks
        // still work.
        let _ = lock.lock();
        let mut r = Registry::load(path)?;
        let value = change(&mut r)?;
        r.save(path)?;
        Ok((value, r))
    }

    /// Applies the changes made between `base` and `mine` to this list, which may have been
    /// changed elsewhere in the meantime.
    pub fn apply_changes(&mut self, base: &Registry, mine: &Registry) {
        fn merge<T: Clone + PartialEq>(
            now: &mut Vec<T>,
            base: &[T],
            mine: &[T],
            name: fn(&T) -> &str,
        ) {
            let find = |v: &[T], n: &str| v.iter().position(|x| name(x).eq_ignore_ascii_case(n));
            now.retain(|x| find(base, name(x)).is_none() || find(mine, name(x)).is_some());
            for m in mine {
                if base.contains(m) {
                    continue;
                }
                match find(now, name(m)) {
                    Some(i) => now[i] = m.clone(),
                    None => now.push(m.clone()),
                }
            }
        }
        merge(&mut self.indexes, &base.indexes, &mine.indexes, |i| &i.name);
        merge(&mut self.groups, &base.groups, &mine.groups, |g| &g.name);
    }

    pub fn find(&self, name: &str) -> Option<&IndexEntry> {
        self.indexes
            .iter()
            .find(|i| i.name.eq_ignore_ascii_case(name))
    }

    /// The indexes a name stands for: one index, or every member of a group.
    pub fn resolve(&self, name: &str) -> Result<Vec<IndexEntry>, String> {
        if let Some(e) = self.find(name) {
            return Ok(vec![e.clone()]);
        }
        if let Some(g) = self
            .groups
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(name))
        {
            return g
                .members
                .iter()
                .map(|m| {
                    self.find(m)
                        .cloned()
                        .ok_or_else(|| format!("group '{}' names an unknown index '{m}'", g.name))
                })
                .collect();
        }
        Err(format!("no index or group named '{name}'"))
    }

    pub fn add(&mut self, entry: IndexEntry) -> Result<(), String> {
        if self.find(&entry.name).is_some()
            || self
                .groups
                .iter()
                .any(|g| g.name.eq_ignore_ascii_case(&entry.name))
        {
            return Err(format!("the name '{}' is already used", entry.name));
        }
        self.indexes.push(entry);
        Ok(())
    }

    /// Forgets an index (its files are kept) and removes it from groups.
    pub fn remove(&mut self, name: &str) -> Option<IndexEntry> {
        let pos = self
            .indexes
            .iter()
            .position(|i| i.name.eq_ignore_ascii_case(name))?;
        let e = self.indexes.remove(pos);
        for g in &mut self.groups {
            g.members.retain(|m| !m.eq_ignore_ascii_case(name));
        }
        Some(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_and_path_maps() {
        let mut r = Registry::default();
        r.add(IndexEntry {
            name: "docs".into(),
            dir: "/i/docs".into(),
            ..IndexEntry::default()
        })
        .unwrap();
        r.add(IndexEntry {
            name: "mail".into(),
            dir: "/i/mail".into(),
            ..IndexEntry::default()
        })
        .unwrap();
        assert!(
            r.add(IndexEntry {
                name: "DOCS".into(),
                ..IndexEntry::default()
            })
            .is_err()
        );
        r.groups.push(Group {
            name: "all".into(),
            members: vec!["docs".into(), "mail".into()],
        });
        assert_eq!(r.resolve("all").unwrap().len(), 2);
        r.remove("mail");
        assert_eq!(r.groups[0].members, vec!["docs"]);
        let maps = [PathMap {
            from: r"\\srv\share".into(),
            to: "/mnt/share".into(),
        }];
        assert_eq!(
            PathMap::apply(&maps, Path::new(r"\\srv\share\a\b.txt")),
            PathBuf::from("/mnt/share/a/b.txt")
        );
        assert_eq!(
            PathMap::apply(&maps, Path::new(r"\\srv\shared\b.txt")),
            PathBuf::from(r"\\srv\shared\b.txt")
        );
    }

    #[test]
    fn changes_from_two_programs_are_merged() {
        let entry = |n: &str| IndexEntry {
            name: n.into(),
            ..IndexEntry::default()
        };
        let list = |names: &[&str]| Registry {
            indexes: names.iter().map(|n| entry(n)).collect(),
            groups: Vec::new(),
        };
        let base = list(&["a", "b"]);
        let mut disk = list(&["a", "b", "theirs"]);
        disk.apply_changes(&base, &list(&["a", "mine"]));
        assert_eq!(disk, list(&["a", "theirs", "mine"]));
        assert_ne!(
            Registry::default_index_dir("a b"),
            Registry::default_index_dir("a_b")
        );
    }
}
