// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Splitting of separator-delimited lists that may contain double-quoted sections.

/// Splits `input` on `sep`, ignoring separators inside double quotes. Pieces are returned
/// verbatim (quotes kept) and trimmed of surrounding whitespace; empty pieces are dropped.
pub fn split_outside_quotes(input: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for c in input.chars() {
        if c == '"' {
            in_quotes = !in_quotes;
            current.push(c);
        } else if c == sep && !in_quotes {
            push_piece(&mut parts, &current);
            current.clear();
        } else {
            current.push(c);
        }
    }
    push_piece(&mut parts, &current);
    parts
}

fn push_piece(parts: &mut Vec<String>, piece: &str) {
    let trimmed = piece.trim();
    if !trimmed.is_empty() {
        parts.push(trimmed.to_string());
    }
}

/// Removes one pair of surrounding double quotes, if present.
pub fn unquote(s: &str) -> (&str, bool) {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        (&s[1..s.len() - 1], true)
    } else {
        (s, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_respects_quotes() {
        assert_eq!(
            split_outside_quotes(r#"*.pdf; "*;*.txt" ;; x"#, ';'),
            vec!["*.pdf", "\"*;*.txt\"", "x"]
        );
    }

    #[test]
    fn unquote_pairs_only() {
        assert_eq!(unquote("\"ab\""), ("ab", true));
        assert_eq!(unquote("\"ab"), ("\"ab", false));
    }
}
