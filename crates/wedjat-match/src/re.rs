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

/// The places of `^`, `$`, `\A`, `\z` and `\Z` in a regular expression, where they stand for the
/// start or end of a text.
fn anchors(pattern: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut set = false;
    let mut chars = pattern.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                if let Some((_, next)) = chars.next()
                    && !set
                    && matches!(next, 'A' | 'z' | 'Z')
                {
                    found.push(i);
                }
            }
            '[' if !set => {
                set = true;
                // `^` turns the set round, and `]` in the first place is part of it.
                chars.next_if(|c| c.1 == '^');
                chars.next_if(|c| c.1 == ']');
            }
            ']' => set = false,
            '^' | '$' if !set => found.push(i),
            _ => {}
        }
    }
    found
}

/// Whether a regular expression asks for the start or end of a line.
pub(crate) fn has_anchors(pattern: &str) -> bool {
    !anchors(pattern).is_empty()
}

/// Lets `$` match in front of CR LF, too.
fn replace_ends(pattern: &str) -> String {
    let mut out = String::new();
    let mut from = 0;
    for at in anchors(pattern) {
        if pattern[at..].starts_with('$') {
            out.push_str(&pattern[from..at]);
            out.push_str(r"(?=\r?$)");
            from = at + 1;
        }
    }
    out + &pattern[from..]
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
        let mut written = pattern.to_string();
        if multi_line {
            flags.push('m');
            // Lines may end with CR LF, and `$` is in front of both.
            if perl {
                written = replace_ends(pattern);
            } else {
                flags.push('R');
            }
        }
        let full = if flags.is_empty() {
            written
        } else {
            format!("(?{flags}){written}")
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

    /// Calls `found` with the place of every non-empty match, until it returns `false`.
    pub(crate) fn for_each(&self, text: &str, found: &mut dyn FnMut(usize, usize) -> bool) {
        match self {
            Re::Std(r) => {
                for m in r.find_iter(text) {
                    if m.end() > m.start() && !found(m.start(), m.end()) {
                        return;
                    }
                }
            }
            Re::Fancy(r) => {
                for m in r.find_iter(text) {
                    // The engine gives up on expressions that need too many steps.
                    let Ok(m) = m else {
                        note_limit();
                        return;
                    };
                    if m.end() > m.start() && !found(m.start(), m.end()) {
                        return;
                    }
                }
            }
        }
    }

    pub(crate) fn is_std(&self) -> bool {
        matches!(self, Re::Std(_))
    }
}
