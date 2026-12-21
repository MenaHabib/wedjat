// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Recently used values for the criteria fields.

/// Most values kept per field.
pub const MAX_ENTRIES: usize = 100;

const SEPARATOR: char = '\u{1f}';

/// Most-recent-first list of values for one field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recent {
    items: Vec<String>,
}

impl Recent {
    /// Moves `value` to the front (adding it if new) and keeps at most `max` values.
    pub fn push(&mut self, value: &str, max: usize) {
        let value = value.trim();
        if value.is_empty() || max == 0 {
            return;
        }
        self.items.retain(|v| v != value);
        self.items.insert(0, value.to_string());
        self.items.truncate(max);
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Serialises to a single string for the settings store.
    pub fn save(&self) -> String {
        self.items
            .iter()
            .map(|s| s.replace(SEPARATOR, " "))
            .collect::<Vec<_>>()
            .join(&SEPARATOR.to_string())
    }

    pub fn load(stored: &str) -> Self {
        let mut items: Vec<String> = stored
            .split(SEPARATOR)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        items.truncate(MAX_ENTRIES);
        Recent { items }
    }
}

/// Recent values for every criteria field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    pub names: Recent,
    pub texts: Recent,
    pub locations: Recent,
}

impl History {
    pub fn clear(&mut self) {
        self.names.clear();
        self.texts.clear();
        self.locations.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn most_recent_first_without_duplicates() {
        let mut r = Recent::default();
        r.push("a", 20);
        r.push("b", 20);
        r.push("a", 20);
        r.push("  ", 20);
        assert_eq!(r.items(), ["a", "b"]);
        for i in 0..30 {
            r.push(&i.to_string(), 20);
        }
        assert_eq!(r.items().len(), 20);
        assert_eq!(r.items()[0], "29");
    }

    #[test]
    fn round_trip() {
        let mut r = Recent::default();
        r.push("one two", 20);
        r.push("*.rs;*.toml", 20);
        assert_eq!(Recent::load(&r.save()), r);
        assert_eq!(Recent::load(""), Recent::default());
    }
}
