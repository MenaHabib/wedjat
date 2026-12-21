// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! File attributes and tri-state attribute filters.
//!
//! Windows exposes every attribute. On macOS and Linux, "hidden" means a name starting with a
//! dot (or the macOS hidden flag), "read-only" means no write permission, and attributes the
//! platform does not have are reported as unknown (`None`).

use std::fs::Metadata;

/// Attributes of a file or folder. `None` = not available on this platform.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Attributes {
    pub archive: Option<bool>,
    pub compressed: Option<bool>,
    pub encrypted: Option<bool>,
    pub indexed: Option<bool>,
    pub folder: bool,
    pub hidden: Option<bool>,
    pub offline: Option<bool>,
    pub read_only: Option<bool>,
    pub system: Option<bool>,
    pub sparse: Option<bool>,
}

/// Reads the attributes of an item from its metadata and file name.
pub fn attributes_of(meta: &Metadata, name: &str) -> Attributes {
    let mut a = Attributes {
        folder: meta.is_dir(),
        read_only: Some(meta.permissions().readonly()),
        hidden: Some(name.starts_with('.')),
        ..Attributes::default()
    };
    platform(meta, &mut a);
    a
}

#[cfg(windows)]
fn platform(meta: &Metadata, a: &mut Attributes) {
    use std::os::windows::fs::MetadataExt;
    let bits = meta.file_attributes();
    let has = |mask: u32| Some(bits & mask != 0);
    a.read_only = has(0x1);
    a.hidden = has(0x2);
    a.system = has(0x4);
    a.archive = has(0x20);
    a.sparse = has(0x200);
    a.compressed = has(0x800);
    a.offline = has(0x1000);
    a.indexed = Some(bits & 0x2000 == 0);
    a.encrypted = has(0x4000);
}

#[cfg(target_os = "macos")]
fn platform(meta: &Metadata, a: &mut Attributes) {
    use std::os::macos::fs::MetadataExt;
    let flags = meta.st_flags();
    if flags & 0x8000 != 0 {
        a.hidden = Some(true);
    }
    a.compressed = Some(flags & 0x20 != 0);
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform(_meta: &Metadata, _a: &mut Attributes) {}

/// One attribute condition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Tri {
    /// Do not filter on this attribute.
    #[default]
    Ignore,
    /// The attribute must be set.
    On,
    /// The attribute must not be set.
    Off,
}

impl Tri {
    fn accepts(self, value: Option<bool>) -> bool {
        match self {
            Tri::Ignore => true,
            Tri::On => value == Some(true),
            Tri::Off => value != Some(true),
        }
    }
}

/// Attribute conditions; an item passes when every condition holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AttributeFilter {
    pub archive: Tri,
    pub compressed: Tri,
    pub encrypted: Tri,
    pub indexed: Tri,
    pub folder: Tri,
    pub hidden: Tri,
    pub offline: Tri,
    pub read_only: Tri,
    pub system: Tri,
    pub sparse: Tri,
}

impl AttributeFilter {
    pub fn is_active(&self) -> bool {
        *self != AttributeFilter::default()
    }

    pub fn matches(&self, a: &Attributes) -> bool {
        self.archive.accepts(a.archive)
            && self.compressed.accepts(a.compressed)
            && self.encrypted.accepts(a.encrypted)
            && self.indexed.accepts(a.indexed)
            && self.folder.accepts(Some(a.folder))
            && self.hidden.accepts(a.hidden)
            && self.offline.accepts(a.offline)
            && self.read_only.accepts(a.read_only)
            && self.system.accepts(a.system)
            && self.sparse.accepts(a.sparse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tri_state() {
        let a = Attributes {
            hidden: Some(true),
            read_only: Some(false),
            ..Attributes::default()
        };
        let mut f = AttributeFilter {
            hidden: Tri::On,
            ..AttributeFilter::default()
        };
        assert!(f.matches(&a));
        f.read_only = Tri::On;
        assert!(!f.matches(&a));
        f.read_only = Tri::Off;
        assert!(f.matches(&a));
        // Unknown attributes never satisfy "On" and always satisfy "Off".
        f.system = Tri::Off;
        assert!(f.matches(&a));
        f.system = Tri::On;
        assert!(!f.matches(&a));
    }

    #[test]
    fn reads_real_metadata() {
        let dir = std::env::temp_dir();
        let meta = std::fs::metadata(&dir).unwrap();
        let a = attributes_of(&meta, ".hidden-name");
        assert!(a.folder);
        #[cfg(not(windows))]
        assert_eq!(a.hidden, Some(true));
    }
}
