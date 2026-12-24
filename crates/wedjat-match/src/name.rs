// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! File-name matching.

use crate::text::{ExprType, TextMatchOptions, TextMatcher};
use wedjat_expr::boolean::{BoolExpr, FileLoader};
use wedjat_expr::wildcard::{WildcardMatcher, WildcardOptions};

/// A compiled file-name expression.
#[derive(Debug, Clone)]
pub enum NameMatcher {
    /// Matches every name (empty expression).
    All,
    Wildcard(WildcardMatcher),
    Text(Box<TextMatcher>),
}

impl NameMatcher {
    /// Compiles a name expression. An empty or whitespace-only expression matches everything.
    pub fn new(
        expr: &str,
        ty: ExprType,
        wildcard: WildcardOptions,
        text: &TextMatchOptions,
        loader: Option<FileLoader<'_>>,
    ) -> Result<Self, String> {
        if expr.trim().is_empty() {
            return Ok(NameMatcher::All);
        }
        match ty {
            ExprType::Wildcard => Ok(NameMatcher::Wildcard(WildcardMatcher::new(expr, wildcard)?)),
            ExprType::FileHash | ExprType::HexBytes => {
                Err("file digests and bytes cannot match names".into())
            }
            _ => {
                let opts = TextMatchOptions {
                    whole_text: false,
                    ..*text
                };
                Ok(NameMatcher::Text(Box::new(TextMatcher::new(
                    expr, ty, &opts, loader,
                )?)))
            }
        }
    }

    /// A name matcher that accepts names matching any of `patterns` (wildcards, one per line),
    /// as loaded from a list file.
    pub fn from_wildcard_lines(contents: &str, wildcard: WildcardOptions) -> Result<Self, String> {
        let joined = contents
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(";");
        if joined.is_empty() {
            return Err("the file-name list is empty".into());
        }
        Ok(NameMatcher::Wildcard(WildcardMatcher::new(
            &joined, wildcard,
        )?))
    }

    /// A name matcher from an already parsed Boolean expression.
    pub fn from_expr(
        expr: BoolExpr,
        ty: ExprType,
        text: &TextMatchOptions,
    ) -> Result<Self, String> {
        let opts = TextMatchOptions {
            whole_text: false,
            ..*text
        };
        Ok(NameMatcher::Text(Box::new(TextMatcher::from_expr(
            expr, ty, &opts,
        )?)))
    }

    pub fn is_match(&self, name: &str) -> bool {
        match self {
            NameMatcher::All => true,
            NameMatcher::Wildcard(w) => w.is_match(name),
            NameMatcher::Text(t) => t.is_match(name),
        }
    }

    pub fn matches_everything(&self) -> bool {
        matches!(self, NameMatcher::All)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(expr: &str, ty: ExprType) -> NameMatcher {
        NameMatcher::new(
            expr,
            ty,
            WildcardOptions::default(),
            &TextMatchOptions::default(),
            None,
        )
        .unwrap()
    }

    #[test]
    fn types() {
        assert!(n("", ExprType::Wildcard).is_match("x"));
        assert!(n("*.txt", ExprType::Wildcard).is_match("a.txt"));
        assert!(n(r"\.(doc|txt|xls)$", ExprType::Regex).is_match("a.xls"));
        assert!(!n(r"\.(doc|txt|xls)$", ExprType::Regex).is_match("a.xlsx"));
        assert!(n("report NOT draft", ExprType::Boolean).is_match("report final.pdf"));
        assert!(!n("report NOT draft", ExprType::Boolean).is_match("report draft.pdf"));
        assert!(n("a.b", ExprType::Plain).is_match("xa.by"));
    }

    #[test]
    fn list_file() {
        let m =
            NameMatcher::from_wildcard_lines("*.c\n*.h\n\n", WildcardOptions::default()).unwrap();
        assert!(m.is_match("x.h") && !m.is_match("x.rs"));
    }
}
