// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Name and content matching for Wedjat.
//!
//! * [`text::TextMatcher`] evaluates Boolean, Boolean-regex, whole-word, fuzzy, plain-text,
//!   regex and multi-line regex expressions against a text, line by line or across the
//!   whole text, and reports matching lines with hit positions.
//! * [`name::NameMatcher`] matches file names with wildcard or text expressions.
//! * [`hash::HashMatcher`] matches files by MD5/SHA digests.
//! * [`binary`] finds exact bytes, and UTF-16 text in binary files.
//! * [`encoding`] decodes file bytes into text.

mod accents;
pub mod binary;
pub mod encoding;
pub mod fuzzy;
pub mod hash;
pub mod name;
mod re;
pub mod text;

pub use binary::HexMatcher;
pub use fuzzy::FuzzySensitivity;
pub use hash::{HashAlgorithm, HashMatcher};
pub use name::NameMatcher;
pub use re::take_limit_hit;
pub use text::{
    ExprType, LineConfig, LineHit, RegexSyntax, TextMatch, TextMatchOptions, TextMatcher,
};
