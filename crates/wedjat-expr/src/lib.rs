// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Expression parsers used by Wedjat's search criteria.
//!
//! * [`boolean`]: Boolean content/name expressions (`AND`, `OR`, `NOT`, `NEAR`, `FUZZY`,
//!   `REGEX`, `LINERANGE`, `@file` term lists, quoted phrases, parentheses).
//! * [`wildcard`]: file-name wildcard expressions (`* ? ^ $ ; | & !`).
//! * [`locations`]: the location list syntax.
//! * [`date`]: fixed and relative date/time values.
//! * [`size`]: file sizes with units.

pub mod boolean;
pub mod date;
pub mod locations;
pub mod size;
pub mod split;
pub mod wildcard;

/// Replaces typographic ("smart") quotes with plain ASCII quotes, so expressions pasted from
/// word processors parse as intended.
pub fn normalize_quotes(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{00AB}' | '\u{00BB}' => '"',
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn smart_quotes_become_ascii() {
        assert_eq!(
            super::normalize_quotes("\u{201C}blue sky\u{201D} it\u{2019}s"),
            "\"blue sky\" it's"
        );
    }
}
