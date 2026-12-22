// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Accented letters inside the ranges of regular expressions: with this option `[a-z]` also
//! finds `é`.

use unicode_normalization::UnicodeNormalization;

/// The accented Latin letters whose plain letter is between `from` and `to`.
fn accented(from: char, to: char) -> impl Iterator<Item = char> {
    ('\u{C0}'..='\u{24F}')
        .chain('\u{1E00}'..='\u{1EFF}')
        .filter(move |c| {
            let plain = std::iter::once(*c).nfd().next().unwrap_or(*c);
            plain != *c && (from..=to).contains(&plain)
        })
}

/// Adds the accented letters to every range of plain letters in the sets of a pattern.
pub(crate) fn widen(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len());
    let mut in_set = false;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        out.push(c);
        i += 1;
        match c {
            '\\' => {
                out.extend(chars.get(i));
                i += 1;
            }
            '[' if !in_set => {
                in_set = true;
                // A caret, and a bracket in the first place, belong to the set.
                for first in ['^', ']'] {
                    if chars.get(i) == Some(&first) {
                        out.push(first);
                        i += 1;
                    }
                }
            }
            // A named class such as `[:alpha:]`.
            '[' if chars.get(i) == Some(&':') => {
                while let Some(&c) = chars.get(i) {
                    out.push(c);
                    i += 1;
                    if c == ']' {
                        break;
                    }
                }
            }
            ']' => in_set = false,
            from if in_set && from.is_ascii_alphabetic() && chars.get(i) == Some(&'-') => {
                if let Some(&to) = chars.get(i + 1).filter(|to| to.is_ascii_alphabetic()) {
                    out.push('-');
                    out.push(to);
                    out.extend(accented(from, to));
                    i += 2;
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::widen;

    fn finds(pattern: &str, text: &str) -> bool {
        regex::Regex::new(&format!("^(?:{})$", widen(pattern)))
            .unwrap()
            .is_match(text)
    }

    #[test]
    fn ranges() {
        assert!(finds("na[a-z]ve", "naïve") && finds("na[a-z]ve", "naive"));
        assert!(finds("[A-F]cole", "École") && !finds("[G-Z]cole", "École"));
        assert!(!finds("na[^a-z]ve", "naïve"));
        assert!(finds("[]a-c]+", "]ça") && finds("[0-9a-f]+", "é1"));
    }

    #[test]
    fn everything_else_stays() {
        for p in [r"\[a-z]", "a-z", "[az-]", "[[:alpha:]_]", r"[\]x]", "[0-9]"] {
            assert_eq!(widen(p), p);
        }
    }
}
