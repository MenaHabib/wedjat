// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! File-system traversal for Wedjat: resolving location lists into search roots and
//! filters, walking them in parallel, and reading file attributes.

mod attributes;
pub mod details;
mod location;
pub mod priority;
mod walker;

pub use attributes::{AttributeFilter, Attributes, Tri, attributes_of};
mod rules;
pub use location::{
    Filter, LocationSyntax, Resolved, Root, folder_value, path_starts_with, resolve,
};
pub use rules::{PathRules, real_path};
pub use walker::{Entry, WalkEvent, WalkOptions, walk};
