// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Opening files and showing them in the system file manager.

use std::path::Path;
use std::process::Command;

/// Opens `path` with its default application.
pub fn open(path: &Path) -> Result<(), String> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]).arg(path);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(path);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot open {}: {e}", path.display()))
}

/// Shows `path` in the file manager, selected where the platform supports it.
pub fn reveal(path: &Path) -> Result<(), String> {
    let result = if cfg!(windows) {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        Command::new("explorer").arg(arg).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg("-R").arg(path).spawn()
    } else {
        let folder = path.parent().unwrap_or(path);
        Command::new("xdg-open").arg(folder).spawn()
    };
    result
        .map(|_| ())
        .map_err(|e| format!("cannot show {}: {e}", path.display()))
}
