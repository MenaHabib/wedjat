// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Result-table columns: cell text, sorting and per-column filters.
//!
//! A filter on a text column is a Boolean expression (`report NOT draft`). Size, match-count
//! and date columns also accept comparisons, all of which must hold: `> 10KB < 2MB`,
//! `>= 3`, `< today -1 week`, `> 2026-01-01`.

use crate::format;
use std::cmp::Ordering;
use std::time::SystemTime;
use wedjat_core::{DateSpec, ExprType, FileHit};
use wedjat_expr::wildcard::WildcardOptions;
use wedjat_match::{NameMatcher, TextMatchOptions};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Folder,
    Size,
    Kind,
    Modified,
    Created,
    Accessed,
    Matches,
}

impl Column {
    pub const ALL: [Column; 8] = [
        Column::Name,
        Column::Folder,
        Column::Matches,
        Column::Size,
        Column::Modified,
        Column::Kind,
        Column::Created,
        Column::Accessed,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Folder => "Folder",
            Column::Size => "Size",
            Column::Kind => "Type",
            Column::Modified => "Modified",
            Column::Created => "Created",
            Column::Accessed => "Accessed",
            Column::Matches => "Matches",
        }
    }

    pub fn index(self) -> usize {
        Column::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    /// Text shown in the cell.
    pub fn text(self, hit: &FileHit) -> String {
        match self {
            Column::Name => hit.name.clone(),
            Column::Folder => hit.folder.to_string_lossy().into_owned(),
            Column::Size if hit.is_dir => String::new(),
            Column::Size => format::size(hit.size),
            Column::Kind => format::kind(&hit.path, hit.is_dir),
            Column::Modified => format::time(hit.modified),
            Column::Created => format::time(hit.created),
            Column::Accessed => format::time(hit.accessed),
            Column::Matches if hit.hit_count == 0 => String::new(),
            Column::Matches => hit.hit_count.to_string(),
        }
    }

    fn time(self, hit: &FileHit) -> Option<SystemTime> {
        match self {
            Column::Modified => hit.modified,
            Column::Created => hit.created,
            Column::Accessed => hit.accessed,
            _ => None,
        }
    }

    fn number(self, hit: &FileHit) -> Option<f64> {
        match self {
            Column::Size => Some(hit.size as f64),
            Column::Matches => Some(hit.hit_count as f64),
            _ => None,
        }
    }

    /// Orders two results by this column; folders always come before files.
    pub fn compare(self, a: &FileHit, b: &FileHit) -> Ordering {
        b.is_dir.cmp(&a.is_dir).then_with(|| match self {
            Column::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Column::Folder => a.folder.cmp(&b.folder),
            Column::Size => a.size.cmp(&b.size),
            Column::Kind => self.text(a).cmp(&self.text(b)),
            Column::Modified | Column::Created | Column::Accessed => {
                self.time(a).cmp(&self.time(b))
            }
            Column::Matches => a.hit_count.cmp(&b.hit_count),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

impl Op {
    fn holds(self, ord: Ordering) -> bool {
        match self {
            Op::Lt => ord == Ordering::Less,
            Op::Le => ord != Ordering::Greater,
            Op::Gt => ord == Ordering::Greater,
            Op::Ge => ord != Ordering::Less,
            Op::Eq => ord == Ordering::Equal,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Value {
    Number(f64),
    Time(SystemTime),
}

/// A compiled filter for one column.
#[derive(Debug, Clone)]
pub enum ColumnFilter {
    None,
    Text(Box<NameMatcher>),
    Compare(Vec<(Op, Value)>),
}

impl ColumnFilter {
    /// Compiles `input` for `column`. Returns an error message for invalid input.
    pub fn compile(column: Column, input: &str) -> Result<Self, String> {
        let input = input.trim();
        if input.is_empty() {
            return Ok(ColumnFilter::None);
        }
        let comparable = matches!(
            column,
            Column::Size | Column::Matches | Column::Modified | Column::Created | Column::Accessed
        );
        if comparable && input.starts_with(['<', '>', '=']) {
            return parse_comparisons(column, input).map(ColumnFilter::Compare);
        }
        NameMatcher::new(
            input,
            ExprType::Boolean,
            WildcardOptions::default(),
            &TextMatchOptions::default(),
            None,
        )
        .map(|m| ColumnFilter::Text(Box::new(m)))
    }

    pub fn accepts(&self, column: Column, hit: &FileHit) -> bool {
        match self {
            ColumnFilter::None => true,
            ColumnFilter::Text(m) => m.is_match(&column.text(hit)),
            ColumnFilter::Compare(conds) => conds.iter().all(|(op, value)| {
                let ord = match value {
                    Value::Number(n) => column.number(hit).and_then(|v| v.partial_cmp(n)),
                    Value::Time(t) => column.time(hit).map(|v| v.cmp(t)),
                };
                ord.is_some_and(|o| op.holds(o))
            }),
        }
    }
}

fn parse_comparisons(column: Column, input: &str) -> Result<Vec<(Op, Value)>, String> {
    let mut out = Vec::new();
    let mut rest = input.trim();
    while !rest.is_empty() {
        let (op, after) = if let Some(r) = rest.strip_prefix(">=") {
            (Op::Ge, r)
        } else if let Some(r) = rest.strip_prefix("<=") {
            (Op::Le, r)
        } else if let Some(r) = rest.strip_prefix('>') {
            (Op::Gt, r)
        } else if let Some(r) = rest.strip_prefix('<') {
            (Op::Lt, r)
        } else if let Some(r) = rest.strip_prefix('=') {
            (Op::Eq, r)
        } else {
            return Err(format!("expected <, >, <=, >= or = before '{rest}'"));
        };
        let end = after.find(['<', '>', '=']).unwrap_or(after.len());
        let raw = after[..end].trim();
        if raw.is_empty() {
            return Err("a comparison needs a value".into());
        }
        let value = match column {
            Column::Size => Value::Number(wedjat_expr::size::parse_size(raw)? as f64),
            Column::Matches => Value::Number(
                raw.parse::<f64>()
                    .map_err(|_| format!("'{raw}' is not a number"))?,
            ),
            _ => {
                let spec = DateSpec::parse(raw)?;
                let zoned = spec.resolve(&jiff::ZonedDateTime::now())?;
                Value::Time(SystemTime::try_from(zoned.timestamp()).map_err(|e| e.to_string())?)
            }
        };
        out.push((op, value));
        rest = after[end..].trim_start();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Duration;

    fn hit(name: &str, size: u64, hits: u64, is_dir: bool) -> FileHit {
        FileHit {
            path: PathBuf::from("/data").join(name),
            name: name.into(),
            folder: PathBuf::from("/data"),
            is_dir,
            size,
            modified: Some(SystemTime::now() - Duration::from_secs(3600)),
            created: None,
            accessed: None,
            depth: 1,
            hit_count: hits,
            matched_lines: hits,
            lines: Vec::new(),
            encoding: None,
            source: None,
        }
    }

    #[test]
    fn text_filters_are_boolean() {
        let f = ColumnFilter::compile(Column::Name, "report NOT draft").unwrap();
        assert!(f.accepts(Column::Name, &hit("report final.pdf", 1, 0, false)));
        assert!(!f.accepts(Column::Name, &hit("report draft.pdf", 1, 0, false)));
        assert!(ColumnFilter::compile(Column::Name, "(open").is_err());
    }

    #[test]
    fn numeric_ranges_with_units() {
        let f = ColumnFilter::compile(Column::Size, "> 1KB < 2MB").unwrap();
        assert!(f.accepts(Column::Size, &hit("a", 4096, 0, false)));
        assert!(!f.accepts(Column::Size, &hit("a", 10, 0, false)));
        let f = ColumnFilter::compile(Column::Matches, ">=3").unwrap();
        assert!(f.accepts(Column::Matches, &hit("a", 1, 3, false)));
        assert!(!f.accepts(Column::Matches, &hit("a", 1, 2, false)));
        assert!(ColumnFilter::compile(Column::Size, "> lots").is_err());
    }

    #[test]
    fn date_ranges_including_relative() {
        let f = ColumnFilter::compile(Column::Modified, "> today -1 week").unwrap();
        assert!(f.accepts(Column::Modified, &hit("a", 1, 0, false)));
        let f = ColumnFilter::compile(Column::Modified, "< 2000-01-01").unwrap();
        assert!(!f.accepts(Column::Modified, &hit("a", 1, 0, false)));
    }

    #[test]
    fn folders_sort_first() {
        let dir = hit("zeta", 0, 0, true);
        let file = hit("alpha", 5, 0, false);
        assert_eq!(Column::Name.compare(&dir, &file), Ordering::Less);
        assert_eq!(Column::Size.compare(&file, &dir), Ordering::Greater);
    }
}
