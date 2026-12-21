// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! File-name wildcard expressions.
//!
//! | Syntax | Meaning |
//! |---|---|
//! | `*` | any run of characters (including none) |
//! | `?` | exactly one character |
//! | `^` (leading), `$` (trailing) | the name must start / end here |
//! | `a;b` or `a|b` | `a` or `b` |
//! | `a&b` | both `a` and `b` |
//! | `!a` | not `a` |
//! | `"…"` | protects `; | & ! ^ $` inside a pattern |
//!
//! A pattern that contains `*` or `?` must match the whole name (`*.txt`, `report-??.csv`);
//! a pattern without them matches anywhere in the name (`invoice`). `&` binds tighter than
//! `;`, so `*.csv&invoice;*.txt` means "CSV files with invoice in the name, or any text file".
//! Special cases: `*` and `*.*` match everything; `*.` matches names without an extension.

use crate::split::{split_outside_quotes, unquote};
use regex::{Regex, RegexBuilder};

/// Matching options for wildcard expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WildcardOptions {
    pub case_sensitive: bool,
}

#[derive(Debug, Clone)]
enum Pattern {
    All,
    NoExtension,
    Regex(Regex),
}

impl Pattern {
    fn is_match(&self, name: &str) -> bool {
        match self {
            Pattern::All => true,
            Pattern::NoExtension => !name.contains('.'),
            Pattern::Regex(re) => re.is_match(name),
        }
    }
}

#[derive(Debug, Clone)]
struct Condition {
    negate: bool,
    pattern: Pattern,
}

/// A compiled wildcard expression: alternatives, each a list of conditions that must all hold.
#[derive(Debug, Clone)]
pub struct WildcardMatcher {
    alternatives: Vec<Vec<Condition>>,
}

impl WildcardMatcher {
    /// Compiles `expr`. An empty expression matches every name.
    pub fn new(expr: &str, opts: WildcardOptions) -> Result<Self, String> {
        let mut alternatives = Vec::new();
        for group in split_outside_quotes(expr, '|') {
            for alt in split_outside_quotes(&group, ';') {
                let conditions = split_outside_quotes(&alt, '&')
                    .iter()
                    .map(|c| {
                        let (negate, body) = match c.strip_prefix('!') {
                            Some(rest) => (true, rest.trim()),
                            None => (false, c.as_str()),
                        };
                        if body.is_empty() {
                            return Err(format!("'{c}' has no pattern"));
                        }
                        Ok(Condition {
                            negate,
                            pattern: compile_pattern(body, opts)?,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                if !conditions.is_empty() {
                    alternatives.push(conditions);
                }
            }
        }
        Ok(WildcardMatcher { alternatives })
    }

    /// Whether `name` matches the expression.
    pub fn is_match(&self, name: &str) -> bool {
        self.alternatives.is_empty()
            || self
                .alternatives
                .iter()
                .any(|conds| conds.iter().all(|c| c.pattern.is_match(name) != c.negate))
    }
}

fn compile_pattern(raw: &str, opts: WildcardOptions) -> Result<Pattern, String> {
    let (inner, quoted) = unquote(raw);
    if !quoted {
        match inner {
            "*" | "*.*" => return Ok(Pattern::All),
            "*." => return Ok(Pattern::NoExtension),
            _ => {}
        }
    }
    let mut body = inner;
    let mut anchor_start = false;
    let mut anchor_end = false;
    if !quoted {
        if let Some(rest) = body.strip_prefix('^') {
            anchor_start = true;
            body = rest;
        }
        if let Some(rest) = body.strip_suffix('$') {
            anchor_end = true;
            body = rest;
        }
    }
    if body.contains(['*', '?']) {
        anchor_start = true;
        anchor_end = true;
    }
    let mut re = String::new();
    if !opts.case_sensitive {
        re.push_str("(?i)");
    }
    if anchor_start {
        re.push('^');
    }
    for c in body.chars() {
        match c {
            '*' => re.push_str(".*"),
            '?' => re.push('.'),
            other => re.push_str(&regex::escape(&other.to_string())),
        }
    }
    if anchor_end {
        re.push('$');
    }
    RegexBuilder::new(&re)
        .build()
        .map(Pattern::Regex)
        .map_err(|e| format!("invalid wildcard pattern '{raw}': {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(expr: &str) -> WildcardMatcher {
        WildcardMatcher::new(expr, WildcardOptions::default()).unwrap()
    }

    #[test]
    fn wildcards_match_whole_names() {
        assert!(m("*.txt").is_match("notes.txt"));
        assert!(!m("*.txt").is_match("notes.txt.old"));
        assert!(m("report-??.csv").is_match("report-07.csv"));
        assert!(!m("report-??.csv").is_match("report-7.csv"));
        assert!(m("budget*2026*").is_match("budget for 2026.xlsx"));
        assert!(!m("budget*2026*").is_match("2026 budget.xlsx"));
    }

    #[test]
    fn plain_words_match_anywhere_unless_anchored() {
        assert!(m("invoice").is_match("March invoice.pdf"));
        assert!(m("^draft").is_match("Draft notes.txt"));
        assert!(!m("^draft").is_match("Old draft.txt"));
        assert!(m("ops$").is_match("cloud ops"));
        assert!(!m("ops$").is_match("opsview"));
        assert!(m("^notes$").is_match("Notes"));
        assert!(!m("^notes$").is_match("Notes2"));
    }

    #[test]
    fn alternatives_conjunctions_and_negation() {
        let e = m("*.csv;*.txt|*.log");
        assert!(e.is_match("a.csv") && e.is_match("b.TXT") && e.is_match("c.log"));
        assert!(!e.is_match("c.logs"));
        let e = m("*.csv&invoice;*.txt");
        assert!(e.is_match("invoice march.csv") && e.is_match("anything.txt"));
        assert!(!e.is_match("receipt march.csv"));
        let e = m("*.jpg&summer&beach");
        assert!(e.is_match("summer at the beach.jpg"));
        assert!(!e.is_match("summer garden.jpg"));
        let e = m("!*.tmp&!*.bak");
        assert!(e.is_match("readme.txt") && !e.is_match("draft.bak"));
        let e = m("report&!*.bak");
        assert!(e.is_match("report.pdf") && !e.is_match("report.bak"));
        assert!(WildcardMatcher::new("!", WildcardOptions::default()).is_err());
    }

    #[test]
    fn quotes_protect_special_characters() {
        let e = m("\"a;b\"");
        assert!(e.is_match("x a;b y"));
        assert!(!e.is_match("a"));
        let e = m("\"^top\"");
        assert!(e.is_match("the ^top file"));
    }

    #[test]
    fn special_cases() {
        assert!(m("*").is_match("anything"));
        assert!(m("*.*").is_match("noext"));
        assert!(m("*.").is_match("Makefile"));
        assert!(!m("*.").is_match("main.rs"));
        assert!(m("").is_match("x"));
    }

    #[test]
    fn case_sensitivity() {
        let cs = WildcardMatcher::new(
            "*.TXT",
            WildcardOptions {
                case_sensitive: true,
            },
        )
        .unwrap();
        assert!(cs.is_match("A.TXT"));
        assert!(!cs.is_match("a.txt"));
    }
}
