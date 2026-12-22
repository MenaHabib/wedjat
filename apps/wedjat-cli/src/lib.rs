// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The command-line options of `wedjat-cli`, also used by the C API so that programs can pass
//! the same options.

pub mod args;

use wedjat_core::{Search, SearchCriteria, SearchOptions};

/// The program's arguments as text.
pub fn arguments() -> Result<Vec<String>, String> {
    std::env::args_os()
        .skip(1)
        .map(|a| {
            a.into_string()
                .map_err(|a| format!("this argument is not valid Unicode text: {}", a.display()))
        })
        .collect()
}

/// Starts the search that the options describe, with an index if one was named.
pub fn start(
    criteria: SearchCriteria,
    options: SearchOptions,
    index: Option<&str>,
    check_all: bool,
) -> Result<Search, String> {
    let Some(name) = index else {
        return wedjat_core::start(criteria, options);
    };
    let registry = wedjat_index::Registry::load(&wedjat_index::Registry::default_path())?;
    wedjat_index::start_search(registry.resolve(name)?, criteria, options, check_all, None)
}
