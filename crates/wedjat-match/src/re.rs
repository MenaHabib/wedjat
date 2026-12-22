// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! A regular expression backed either by the linear-time `regex` engine ("classic" syntax)
//! or by `fancy-regex` (Perl-style syntax with look-around and back-references).

thread_local! {
    static LIMIT_HIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn note_limit() {
    LIMIT_HIT.with(|c| c.set(true));
}

/// Whether a regular expression gave up (it needed too many steps) in a match made by this
/// thread since the last call. Its results may then be incomplete.
pub fn take_limit_hit() -> bool {
    LIMIT_HIT.with(|c| c.replace(false))
}

#[derive(Debug, Clone)]
pub(crate) enum Re {
    Std(regex::Regex),
    Fancy(Box<fancy_regex::Regex>),
}

impl Re {
    pub(crate) fn new(
        pattern: &str,
        case_insensitive: bool,
        perl: bool,
        multi_line: bool,
    ) -> Result<Re, String> {
        let mut flags = String::new();
        if case_insensitive {
            flags.push('i');
        }
        if multi_line {
            flags.push('m');
        }
        let full = if flags.is_empty() {
            pattern.to_string()
        } else {
            format!("(?{flags}){pattern}")
        };
        if perl {
            fancy_regex::Regex::new(&full)
                .map(|r| Re::Fancy(Box::new(r)))
                .map_err(|e| format!("invalid regular expression '{pattern}': {e}"))
        } else {
            regex::Regex::new(&full)
                .map(Re::Std)
                .map_err(|e| format!("invalid regular expression '{pattern}': {e}"))
        }
    }

    pub(crate) fn is_match(&self, text: &str) -> bool {
        match self {
            Re::Std(r) => r.is_match(text),
            Re::Fancy(r) => r.is_match(text).unwrap_or_else(|_| {
                note_limit();
                false
            }),
        }
    }

    /// Appends every non-empty match as `(start, end)` byte offsets, shifted by `offset`.
    pub(crate) fn find_into(&self, text: &str, offset: usize, out: &mut Vec<(usize, usize)>) {
        match self {
            Re::Std(r) => {
                for m in r.find_iter(text) {
                    if m.end() > m.start() {
                        out.push((m.start() + offset, m.end() + offset));
                    }
                }
            }
            Re::Fancy(r) => {
                for m in r.find_iter(text) {
                    // The engine gives up on expressions that need too many steps.
                    let Ok(m) = m else {
                        note_limit();
                        break;
                    };
                    if m.end() > m.start() {
                        out.push((m.start() + offset, m.end() + offset));
                    }
                }
            }
        }
    }

    pub(crate) fn is_std(&self) -> bool {
        matches!(self, Re::Std(_))
    }
}
