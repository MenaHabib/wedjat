// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Search engine core for Wedjat.
//!
//! Build a [`SearchCriteria`] (what to find) and [`SearchOptions`] (how to search), call
//! [`start`], and read [`SearchEvent`]s from the returned [`Search`] until
//! [`SearchEvent::Finished`] arrives.

mod containers;
mod documents;
mod engine;
mod model;
pub mod paths;
pub mod policy;
mod view;

pub use containers::{
    EntryText, VirtualItem, extract_virtual_temp, for_each_entry, opens, read_virtual,
    read_virtual_document, read_virtual_many, safe_file_name, save_virtual,
};
pub use documents::{DocumentReader, READERS_VERSION, read_document};
pub use engine::{Highlighter, Lookup, LookupFn, Search, run_to_end, start, start_with_lookup};
pub use model::*;
pub use view::{View, view};
pub use wedjat_container::Kind as ContainerKind;
pub use wedjat_extract::Format as DocumentFormat;

pub use wedjat_expr::date::DateSpec;
pub use wedjat_match::{ExprType, FuzzySensitivity, HashAlgorithm, LineHit, RegexSyntax};
pub use wedjat_walk::{AttributeFilter, LocationSyntax, Tri};

/// The Wedjat version, taken from the workspace manifest at build time.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Returns the human-readable product banner, e.g. `Wedjat 0.1.0`.
pub fn banner() -> String {
    format!("Wedjat {VERSION}")
}
