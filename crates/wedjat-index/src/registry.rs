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
        dirs::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Wedjat")
            .join("indexes.json")
    }

    /// The default folder for a new index called `name`.
    pub fn default_index_dir(name: &str) -> PathBuf {
        let safe: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Wedjat")
            .join("indexes")
            .join(safe)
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
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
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
    }
}
