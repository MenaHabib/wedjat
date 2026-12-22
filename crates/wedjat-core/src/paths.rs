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

/// Replaces a file in one step: readers see the old or the new contents, never a part, and a
/// failed write leaves the old file.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // A link stays a link: the file it leads to is replaced.
    let real = std::fs::canonicalize(path);
    let path = real.as_deref().unwrap_or(path);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}-{n}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        if let Ok(old) = std::fs::metadata(path) {
            std::fs::set_permissions(&tmp, old.permissions())?;
        }
        // On Windows another program may have the file open for a moment.
        let mut tries = if cfg!(windows) { 20 } else { 0 };
        loop {
            match std::fs::rename(&tmp, path) {
                Err(_) if tries > 0 => tries -= 1,
                done => return done,
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// How long temporary copies are kept: the programs they were opened with may still use them.
const TEMP_KEPT: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);
const TEMP_PREFIX: &str = "wedjat-open-";

/// This run's folder for temporary copies that other programs open. Only this user can read
/// it, and its name can't be guessed. Folders of earlier runs are removed after a week.
pub fn private_temp_dir() -> Result<PathBuf, String> {
    static DIR: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    DIR.get_or_init(|| {
        remove_old_temp(&std::env::temp_dir());
        // On Unix the folder is created with access for its owner only.
        tempfile::Builder::new()
            .prefix(TEMP_PREFIX)
            .tempdir()
            .map(tempfile::TempDir::keep)
            .map_err(|e| format!("cannot create a temporary folder: {e}"))
    })
    .clone()
}

fn remove_old_temp(temp: &Path) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for e in entries.flatten() {
        let ours = e.file_name().to_string_lossy().starts_with(TEMP_PREFIX)
            && e.file_type().is_ok_and(|t| t.is_dir());
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > TEMP_KEPT);
        if ours && old {
            #[cfg(windows)]
            make_writable(&e.path());
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Windows doesn't delete read-only files.
#[cfg(windows)]
fn make_writable(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            make_writable(&e.path());
        } else if m.permissions().readonly() {
            let mut p = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            let _ = std::fs::set_permissions(e.path(), p);
        }
    }
}

/// The desktop app's settings file, when it is not in the system's default place (`None`
/// in standard mode: the toolkit's usual location is kept).
pub fn app_settings_file() -> Option<PathBuf> {
    mode().base().map(|b| b.join("config").join("app.ron"))
}
