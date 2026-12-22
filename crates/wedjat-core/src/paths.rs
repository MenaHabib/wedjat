// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Where Wedjat keeps its settings, data (indexes) and caches.
//!
//! * Portable mode: a file named `wedjat-portable` next to the program puts everything in a
//!   `WedjatData` folder beside it (for running from a USB drive).
//! * The `WEDJAT_HOME` environment variable puts everything in that folder.
//! * Otherwise the system's usual folders are used.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The file that switches on portable mode when placed next to the program.
pub const PORTABLE_MARKER: &str = "wedjat-portable";

/// How the folders were chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Next to the program (portable mode).
    Portable(PathBuf),
    /// From the `WEDJAT_HOME` environment variable.
    Custom(PathBuf),
    /// The system's usual folders.
    Standard,
}

impl Mode {
    pub fn describe(&self) -> String {
        match self {
            Mode::Portable(p) => format!("portable ({})", p.display()),
            Mode::Custom(p) => format!("WEDJAT_HOME ({})", p.display()),
            Mode::Standard => "the system's usual folders".into(),
        }
    }

    fn base(&self) -> Option<&Path> {
        match self {
            Mode::Portable(p) | Mode::Custom(p) => Some(p),
            Mode::Standard => None,
        }
    }
}

/// The folder mode, decided once per run.
pub fn mode() -> &'static Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    MODE.get_or_init(|| {
        if let Some(home) = std::env::var_os("WEDJAT_HOME").filter(|h| !h.is_empty()) {
            return Mode::Custom(PathBuf::from(home));
        }
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
            && dir.join(PORTABLE_MARKER).exists()
        {
            return Mode::Portable(dir.join("WedjatData"));
        }
        Mode::Standard
    })
}

fn system(dir: Option<PathBuf>) -> PathBuf {
    dir.unwrap_or_else(std::env::temp_dir).join("Wedjat")
}

/// Settings, history, favourites and the list of indexes.
pub fn config_dir() -> PathBuf {
    match mode().base() {
        Some(b) => b.join("config"),
        None => system(dirs::config_dir()),
    }
}

/// Indexes.
pub fn data_dir() -> PathBuf {
    match mode().base() {
        Some(b) => b.join("data"),
        None => system(dirs::data_dir()),
    }
}

/// Converted and recognised text.
pub fn cache_dir() -> PathBuf {
    match mode().base() {
        Some(b) => b.join("cache"),
        None => wedjat_cache::CacheConfig::default_dir(),
    }
}

/// The desktop app's settings file, when it is not in the system's default place (`None`
/// in standard mode: the toolkit's usual location is kept).
pub fn app_settings_file() -> Option<PathBuf> {
    mode().base().map(|b| b.join("config").join("app.ron"))
}
