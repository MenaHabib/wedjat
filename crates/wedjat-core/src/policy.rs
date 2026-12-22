// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Rules set by an administrator: which folders may be searched, and features that are turned
//! off. Read once per run from:
//!
//! * Windows: the registry keys `HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Wedjat`, then
//!   `HKEY_CURRENT_USER\SOFTWARE\Policies\Wedjat` (values `AllowedSearchPaths` and
//!   `DisabledSearchPaths` as multi-string or `;`-separated text; `DisableScripts`,
//!   `DisableExternalConverters` and `DisableIndexing` as DWORD 1).
//! * macOS: the managed preferences `com.wedjat.policy` (`/Library/Managed Preferences`), or
//!   `/Library/Application Support/Wedjat/policy.json`.
//! * Linux and other systems: `/etc/wedjat/policy.json`.
//!
//! When no such policy exists, the file named by `WEDJAT_POLICY_FILE` is used (this can only
//! narrow what the user can do).

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Policy {
    /// When not empty, only these folders (and what is in them) can be searched.
    pub allowed_search_paths: Vec<String>,
    /// These folders (and what is in them) are never searched.
    pub disabled_search_paths: Vec<String>,
    pub disable_scripts: bool,
    pub disable_external_converters: bool,
    pub disable_indexing: bool,
    /// Where the policy came from, for display.
    #[serde(skip)]
    pub source: Option<String>,
}

/// The policy in force (empty when none is set).
pub fn policy() -> &'static Policy {
    static POLICY: OnceLock<Policy> = OnceLock::new();
    POLICY.get_or_init(|| {
        system_policy()
            .or_else(|| {
                let file = std::env::var_os("WEDJAT_POLICY_FILE")?;
                from_json_file(Path::new(&file))
            })
            .unwrap_or_default()
    })
}

fn from_json_file(path: &Path) -> Option<Policy> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut p: Policy = serde_json::from_str(&text).ok()?;
    p.source = Some(path.display().to_string());
    Some(p)
}

#[cfg(windows)]
fn system_policy() -> Option<Policy> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let mut found = None::<Policy>;
    for (root, name) in [(HKEY_LOCAL_MACHINE, "HKLM"), (HKEY_CURRENT_USER, "HKCU")] {
        let Ok(key) = RegKey::predef(root).open_subkey("SOFTWARE\\Policies\\Wedjat") else {
            continue;
        };
        let list = |value: &str| -> Vec<String> {
            if let Ok(v) = key.get_value::<Vec<String>, _>(value) {
                return v;
            }
            key.get_value::<String, _>(value)
                .map(|s| {
                    s.split(';')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default()
        };
        let flag = |value: &str| key.get_value::<u32, _>(value).is_ok_and(|v| v != 0);
        let p = found.get_or_insert_with(Policy::default);
        p.allowed_search_paths.extend(list("AllowedSearchPaths"));
        p.disabled_search_paths.extend(list("DisabledSearchPaths"));
        p.disable_scripts |= flag("DisableScripts");
        p.disable_external_converters |= flag("DisableExternalConverters");
        p.disable_indexing |= flag("DisableIndexing");
        let src = format!("{name}\\SOFTWARE\\Policies\\Wedjat");
        p.source = Some(match p.source.take() {
            Some(s) => format!("{s}; {src}"),
            None => src,
        });
    }
    found
}

#[cfg(target_os = "macos")]
fn system_policy() -> Option<Policy> {
    for plist_path in [
        "/Library/Managed Preferences/com.wedjat.policy.plist",
        "/Library/Preferences/com.wedjat.policy.plist",
    ] {
        if let Ok(value) = plist::Value::from_file(plist_path)
            && let Some(dict) = value.as_dictionary()
        {
            let list = |k: &str| -> Vec<String> {
                match dict.get(k) {
                    Some(plist::Value::Array(a)) => a
                        .iter()
                        .filter_map(|v| v.as_string().map(String::from))
                        .collect(),
                    Some(plist::Value::String(s)) => s
                        .split(';')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(String::from)
                        .collect(),
                    _ => Vec::new(),
                }
            };
            let flag = |k: &str| {
                dict.get(k)
                    .and_then(plist::Value::as_boolean)
                    .unwrap_or(false)
            };
            return Some(Policy {
                allowed_search_paths: list("AllowedSearchPaths"),
                disabled_search_paths: list("DisabledSearchPaths"),
                disable_scripts: flag("DisableScripts"),
                disable_external_converters: flag("DisableExternalConverters"),
                disable_indexing: flag("DisableIndexing"),
                source: Some(plist_path.to_string()),
            });
        }
    }
    from_json_file(Path::new("/Library/Application Support/Wedjat/policy.json"))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_policy() -> Option<Policy> {
    from_json_file(Path::new("/etc/wedjat/policy.json"))
}

/// Expands `~` and `%NAME%` / `${NAME}` in a policy path.
fn expand(p: &str) -> PathBuf {
    let mut s = p.trim().to_string();
    if let Some(rest) = s.strip_prefix('~')
        && let Some(home) = dirs::home_dir()
    {
        s = format!("{}{rest}", home.display());
    }
    let mut out = String::new();
    let mut rest = s.as_str();
    while !rest.is_empty() {
        let (open, close) = if rest.starts_with('%') {
            ("%", "%")
        } else if rest.starts_with("${") {
            ("${", "}")
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        let body = &rest[open.len()..];
        match body.find(close) {
            Some(end) => {
                let name = &body[..end];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => out.push_str(&rest[..open.len() + end + close.len()]),
                }
                rest = &body[end + close.len()..];
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }
    PathBuf::from(out)
}

pub use wedjat_walk::PathRules;

impl Policy {
    /// The folder rules of this policy, with `~` and environment variables expanded.
    pub fn path_rules(&self) -> PathRules {
        let conv = |v: &[String]| -> Vec<PathBuf> {
            v.iter()
                .filter(|s| !s.trim().is_empty())
                .map(|s| expand(s))
                .collect()
        };
        PathRules::new(
            &conv(&self.allowed_search_paths),
            &conv(&self.disabled_search_paths),
        )
    }
}

/// The folder rules in force.
pub fn path_rules() -> &'static PathRules {
    static RULES: OnceLock<PathRules> = OnceLock::new();
    RULES.get_or_init(|| policy().path_rules())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_and_disabled_folders() {
        let p = Policy {
            allowed_search_paths: vec!["/data".into()],
            disabled_search_paths: vec!["/data/secret".into()],
            ..Policy::default()
        };
        let r = p.path_rules();
        assert!(r.permits(Path::new("/data/a.txt")));
        assert!(!r.permits(Path::new("/data/secret/b.txt")));
        assert!(!r.permits(Path::new("/home/x.txt")));
        assert!(r.may_enter(Path::new("/")));
        assert!(!r.may_enter(Path::new("/home")));
        assert!(!r.may_enter(Path::new("/data/secret")));
        let parsed: Policy =
            serde_json::from_str(r#"{"DisabledSearchPaths":["/x"],"DisableScripts":true}"#)
                .unwrap();
        assert!(parsed.disable_scripts);
    }
}
