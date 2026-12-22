// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! `wedjat-reader FORMAT PATH`: converts one document to text on standard output.
//!
//! Wedjat runs this helper when readers are isolated, so that a damaged or hostile file can
//! at worst end this process (or be stopped after a time limit) instead of the search.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let (Some(format), Some(path)) = (args.first(), args.get(1)) else {
        eprintln!("usage: wedjat-reader FORMAT PATH");
        return ExitCode::from(2);
    };
    let Some(format) = format.to_str().and_then(wedjat_extract::Format::from_id) else {
        eprintln!("unknown format '{}'", format.display());
        return ExitCode::from(2);
    };
    let path = Path::new(path);
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot read {}: {e}", path.display());
            return ExitCode::from(1);
        }
    };
    match wedjat_extract::extract(format, &bytes, path) {
        Ok(text) => {
            let mut out = std::io::stdout().lock();
            if out
                .write_all(text.as_bytes())
                .and_then(|()| out.flush())
                .is_err()
            {
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
