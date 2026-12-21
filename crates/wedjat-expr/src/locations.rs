// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Location list syntax: entries separated by `;`.
//!
//! | Entry | Meaning |
//! |---|---|
//! | `path` | a folder or file to search |
//! | `!path` | exclude this folder or file |
//! | `folder:NAME` | only report items below a folder whose name matches `NAME` |
//! | `skip:NAME` | skip folders whose name matches `NAME`, with everything below them |
//! | `@file` | read more entries from `file`, one per line |
//!
//! Paths may contain standard-folder names such as `<Documents>` and environment variables
//! written `%VAR%` or `${VAR}`. Entries may be double-quoted to protect a `;`.

use crate::split::{split_outside_quotes, unquote};

/// One parsed location entry, before folder names, variables and lists are expanded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocationEntry {
    Path(String),
    Exclude(String),
    OnlyUnder(String),
    Skip(String),
    ListFile(String),
}

/// Parses a location string into entries.
pub fn parse(input: &str) -> Vec<LocationEntry> {
    split_outside_quotes(input, ';')
        .iter()
        .map(|raw| parse_entry(raw))
        .collect()
}

/// Parses the lines of a location list file. Each line may itself be a `;`-separated list.
pub fn parse_lines(contents: &str) -> Vec<LocationEntry> {
    contents.lines().flat_map(parse).collect()
}

fn parse_entry(raw: &str) -> LocationEntry {
    let (s, _) = unquote(raw);
    let rest = |n: usize| unquote(s[n..].trim()).0.to_string();
    let lower = s.to_ascii_lowercase();
    if s.starts_with('!') {
        LocationEntry::Exclude(rest(1))
    } else if lower.starts_with("folder:") {
        LocationEntry::OnlyUnder(rest("folder:".len()))
    } else if lower.starts_with("skip:") {
        LocationEntry::Skip(rest("skip:".len()))
    } else if s.starts_with('@') {
        LocationEntry::ListFile(rest(1))
    } else {
        LocationEntry::Path(s.to_string())
    }
}

/// Expands `<Name>` standard folders and `%VAR%` / `${VAR}` environment variables in `input`.
///
/// `folder_value` returns the path of a standard-folder name, or `None` if it is unknown.
/// Unknown names and undefined variables are errors.
pub fn expand(
    input: &str,
    folder_value: &dyn Fn(&str) -> Option<String>,
) -> Result<String, String> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let env = |name: &str| {
        std::env::var(name).map_err(|_| format!("environment variable '{name}' is not set"))
    };
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('<') {
            let Some(end) = after.find('>') else {
                return Err(format!("unterminated folder name in '{input}'"));
            };
            let name = &after[..end];
            let value =
                folder_value(name).ok_or_else(|| format!("unknown folder name <{name}>"))?;
            out.push_str(&value);
            rest = &after[end + 1..];
        } else if let Some(after) = rest.strip_prefix("${") {
            let Some(end) = after.find('}') else {
                return Err(format!("unterminated variable in '{input}'"));
            };
            out.push_str(&env(&after[..end])?);
            rest = &after[end + 1..];
        } else if let Some(after) = rest.strip_prefix('%') {
            match after.find('%') {
                Some(end) if end > 0 && !after[..end].contains(char::is_whitespace) => {
                    out.push_str(&env(&after[..end])?);
                    rest = &after[end + 1..];
                }
                _ => {
                    out.push('%');
                    rest = after;
                }
            }
        } else {
            let c = rest.chars().next().unwrap_or_default();
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use LocationEntry::*;

    #[test]
    fn parses_all_entry_kinds() {
        assert_eq!(
            parse(
                r"d:\data\reports;!d:\data\reports\archive;folder:finance;skip:.cache;@d:\lists\places.txt"
            ),
            vec![
                Path(r"d:\data\reports".into()),
                Exclude(r"d:\data\reports\archive".into()),
                OnlyUnder("finance".into()),
                Skip(".cache".into()),
                ListFile(r"d:\lists\places.txt".into()),
            ]
        );
    }

    #[test]
    fn quoted_entries() {
        assert_eq!(
            parse("\"/tmp/a;b\"; !\"/tmp/a;b/x\""),
            vec![Path("/tmp/a;b".into()), Exclude("/tmp/a;b/x".into())]
        );
    }

    #[test]
    fn list_file_lines() {
        assert_eq!(
            parse_lines("/srv/src\n/srv/tools\nfolder:finance\nskip:.cache\n"),
            vec![
                Path("/srv/src".into()),
                Path("/srv/tools".into()),
                OnlyUnder("finance".into()),
                Skip(".cache".into()),
            ]
        );
    }

    #[test]
    fn expands_folders_and_variables() {
        let folders = |n: &str| (n == "Documents").then(|| "/home/u/Documents".to_string());
        assert_eq!(
            expand("<Documents>/x", &folders).unwrap(),
            "/home/u/Documents/x"
        );
        assert!(expand("<Nope>", &folders).is_err());
        assert_eq!(expand("100% sure", &folders).unwrap(), "100% sure");
        let path = std::env::var("PATH").unwrap();
        assert_eq!(expand("%PATH%", &folders).unwrap(), path);
        assert_eq!(expand("${PATH}", &folders).unwrap(), path);
        assert!(expand("%WEDJAT_SURELY_UNSET_VAR%", &folders).is_err());
    }
}
