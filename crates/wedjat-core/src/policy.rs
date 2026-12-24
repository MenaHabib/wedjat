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
//!   `DisableExternalConverters`, `DisableIndexing` and `DisableUpdates` as DWORD 1).
//! * macOS: the managed preferences `com.wedjat.policy` (`/Library/Managed Preferences`), or
//!   `/Library/Application Support/Wedjat/policy.json`.
//! * Linux and other systems: `/etc/wedjat/policy.json`.
//!
//! When no such policy exists, the file named by `WEDJAT_POLICY_FILE` is used (this can only
//! narrow what the user can do). On Windows the current user's key can only narrow the
//! computer's: a folder must be allowed by both.
//!
//! A policy that exists but can't be read or understood blocks every search, with a message
//! saying what is wrong: ignoring it would silently switch the rules off.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "PascalCase", deny_unknown_fields)]
pub struct Policy {
    /// When not empty, only these folders (and what is in them) can be searched.
    pub allowed_search_paths: Vec<String>,
    /// These folders (and what is in them) are never searched.
    pub disabled_search_paths: Vec<String>,
    pub disable_scripts: bool,
    pub disable_external_converters: bool,
    pub disable_indexing: bool,
    /// Wedjat neither looks for new versions nor offers to.
    pub disable_updates: bool,
    /// Where the policy came from, for display.
    #[serde(skip)]
    pub source: Option<String>,
    /// What is wrong with the policy. Nothing can be searched until it is corrected.
    #[serde(skip)]
    pub error: Option<String>,
    /// Another policy that applies as well.
    #[serde(skip)]
    pub and: Option<Box<Policy>>,
}

/// The policy in force (empty when none is set).
pub fn policy() -> &'static Policy {
    static POLICY: OnceLock<Policy> = OnceLock::new();
    POLICY.get_or_init(|| {
        let mut p = system_policy()
            .or_else(|| {
                let file = std::env::var_os("WEDJAT_POLICY_FILE").filter(|f| !f.is_empty())?;
                let file = Path::new(&file);
                Some(from_json_file(file).unwrap_or_else(|| {
                    Policy::broken(&file.display().to_string(), "the file does not exist")
                }))
            })
            .unwrap_or_default();
        if p.error.is_none()
            && let Err(e) = p.checked_rules()
        {
            let source = p.source.clone().unwrap_or_default();
            p = Policy::broken(&source, &e);
        }
        p
    })
}

/// An error when a file may not be read under the policy in force.
pub fn check(path: &Path) -> Result<(), String> {
    if let Some(e) = &policy().error {
        return Err(e.clone());
    }
    if path_rules().permits_real(path) {
        Ok(())
    } else {
        Err("this location may not be searched (administrator policy)".into())
    }
}

/// The policy in a file; `None` when there is no such file.
fn from_json_file(path: &Path) -> Option<Policy> {
    let source = path.display().to_string();
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => return Some(Policy::broken(&source, &e.to_string())),
    };
    match serde_json::from_str::<Policy>(text.trim_start_matches('\u{feff}')) {
        Ok(mut p) => {
            p.source = Some(source);
            Some(p)
        }
        Err(e) => Some(Policy::broken(&source, &e.to_string())),
    }
}

/// Splits `;`-separated text into a list.
#[cfg(any(windows, target_os = "macos"))]
fn split_list(s: &str) -> Vec<String> {
    s.split(';')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect()
}

#[cfg(windows)]
fn system_policy() -> Option<Policy> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let user = registry_policy(HKEY_CURRENT_USER, "HKCU");
    match (registry_policy(HKEY_LOCAL_MACHINE, "HKLM"), user) {
        (Some(mut machine), Some(user)) => {
            machine.disable_scripts |= user.disable_scripts;
            machine.disable_external_converters |= user.disable_external_converters;
            machine.disable_indexing |= user.disable_indexing;
            machine.disable_updates |= user.disable_updates;
            machine.error = machine.error.take().or_else(|| user.error.clone());
            if let (Some(a), Some(b)) = (&machine.source, &user.source) {
                machine.source = Some(format!("{a}; {b}"));
            }
            machine.and = Some(Box::new(user));
            Some(machine)
        }
        (a, b) => a.or(b),
    }
}

#[cfg(windows)]
fn registry_policy(root: winreg::HKEY, name: &str) -> Option<Policy> {
    use std::io::ErrorKind::NotFound;
    const PATH: &str = "SOFTWARE\\Policies\\Wedjat";
    let source = format!("{name}\\{PATH}");
    let key = match winreg::RegKey::predef(root).open_subkey(PATH) {
        Ok(k) => k,
        Err(e) if e.kind() == NotFound => return None,
        Err(e) => return Some(Policy::broken(&source, &e.to_string())),
    };
    let list = |value: &str| -> Result<Vec<String>, String> {
        match key.get_raw_value(value) {
            Err(e) if e.kind() == NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("{value}: {e}")),
            Ok(_) => {}
        }
        // Text first: a single string also reads as a list of one, unsplit.
        match key.get_raw_value(value).map(|v| v.vtype) {
            Ok(winreg::enums::REG_MULTI_SZ) => key
                .get_value::<Vec<String>, _>(value)
                .map(|v| v.into_iter().filter(|s| !s.trim().is_empty()).collect()),
            _ => key.get_value::<String, _>(value).map(|s| split_list(&s)),
        }
        .map_err(|_| format!("{value} is not a multi-string or text value"))
    };
    let flag = |value: &str| match key.get_value::<u32, _>(value) {
        Ok(v) => Ok(v != 0),
        Err(e) if e.kind() == NotFound => Ok(false),
        Err(_) => Err(format!("{value} is not a DWORD value")),
    };
    let read = || -> Result<Policy, String> {
        Ok(Policy {
            allowed_search_paths: list("AllowedSearchPaths")?,
            disabled_search_paths: list("DisabledSearchPaths")?,
            disable_scripts: flag("DisableScripts")?,
            disable_external_converters: flag("DisableExternalConverters")?,
            disable_indexing: flag("DisableIndexing")?,
            disable_updates: flag("DisableUpdates")?,
            source: Some(source.clone()),
            ..Policy::default()
        })
    };
    Some(read().unwrap_or_else(|e| Policy::broken(&source, &e)))
}

#[cfg(target_os = "macos")]
fn system_policy() -> Option<Policy> {
    for file in [
        "/Library/Managed Preferences/com.wedjat.policy.plist",
        "/Library/Preferences/com.wedjat.policy.plist",
    ] {
        if !Path::new(file).exists() {
            continue;
        }
        return Some(plist_policy(file).unwrap_or_else(|e| Policy::broken(file, &e)));
    }
    from_json_file(Path::new("/Library/Application Support/Wedjat/policy.json"))
}

#[cfg(target_os = "macos")]
fn plist_policy(file: &str) -> Result<Policy, String> {
    let value = plist::Value::from_file(file).map_err(|e| e.to_string())?;
    let dict = value.as_dictionary().ok_or("not a dictionary")?;
    let list = |k: &str| -> Result<Vec<String>, String> {
        match dict.get(k) {
            None => Ok(Vec::new()),
            Some(plist::Value::Array(a)) => a
                .iter()
                .map(|v| v.as_string().map(String::from))
                .collect::<Option<_>>()
                .ok_or_else(|| format!("{k} has a value that is not text")),
            Some(plist::Value::String(s)) => Ok(split_list(s)),
            Some(_) => Err(format!("{k} is not a list")),
        }
    };
    let flag = |k: &str| match dict.get(k) {
        None => Ok(false),
        Some(v) => v
            .as_boolean()
            .ok_or_else(|| format!("{k} is not a yes/no value")),
    };
    Ok(Policy {
        allowed_search_paths: list("AllowedSearchPaths")?,
        disabled_search_paths: list("DisabledSearchPaths")?,
        disable_scripts: flag("DisableScripts")?,
        disable_external_converters: flag("DisableExternalConverters")?,
        disable_indexing: flag("DisableIndexing")?,
        disable_updates: flag("DisableUpdates")?,
        source: Some(file.to_string()),
        ..Policy::default()
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_policy() -> Option<Policy> {
    from_json_file(Path::new("/etc/wedjat/policy.json"))
}

/// Expands `~` and `%NAME%` / `${NAME}` in a policy path. Rules that name an unknown variable
/// are an error: they would otherwise never apply.
fn expand(p: &str) -> Result<PathBuf, String> {
    let mut s = p.trim().to_string();
    if let Some(rest) = s.strip_prefix('~') {
        let home = dirs::home_dir().ok_or("the home folder is unknown")?;
        s = format!("{}{rest}", home.display());
    }
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some(c) = rest.chars().next() {
        let (open, close) = if c == '%' {
            ("%", "%")
        } else if rest.starts_with("${") {
            ("${", "}")
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        let body = &rest[open.len()..];
        let Some(end) = body.find(close) else {
            out.push_str(rest);
            break;
        };
        let name = &body[..end];
        let value = std::env::var(name)
            .map_err(|_| format!("'{p}' names the unknown variable '{name}'"))?;
        out.push_str(&value);
        rest = &body[end + close.len()..];
    }
    let path = PathBuf::from(out);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(format!("'{p}' is not a full path"))
    }
}

pub use wedjat_walk::PathRules;

impl Policy {
    fn broken(source: &str, why: &str) -> Policy {
        Policy {
            disable_scripts: true,
            disable_external_converters: true,
            disable_indexing: true,
            source: Some(source.to_string()),
            error: Some(format!(
                "the administrator's policy ({source}) is not valid, so nothing can be searched \
                 until it is corrected: {why}"
            )),
            ..Policy::default()
        }
    }

    fn checked_rules(&self) -> Result<PathRules, String> {
        let conv = |v: &[String]| -> Result<Vec<PathBuf>, String> {
            v.iter()
                .filter(|s| !s.trim().is_empty())
                .map(|s| expand(s))
                .collect()
        };
        let rules = PathRules::new(
            &conv(&self.allowed_search_paths)?,
            &conv(&self.disabled_search_paths)?,
        );
        match &self.and {
            Some(p) => Ok(rules.and(p.checked_rules()?)),
            None => Ok(rules),
        }
    }

    /// The folder rules of this policy, with `~` and environment variables expanded. An
    /// invalid policy permits nothing.
    pub fn path_rules(&self) -> PathRules {
        // Every path is inside its file system's root, so denying the roots denies all.
        let nothing = || {
            let mut roots = vec![PathBuf::from("/")];
            if cfg!(windows) {
                roots.extend((b'A'..=b'Z').map(|d| format!("{}:\\", char::from(d)).into()));
            }
            PathRules::new(&[], &roots)
        };
        if self.error.is_some() {
            return nothing();
        }
        self.checked_rules().unwrap_or_else(|_| nothing())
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
        // Windows paths are only complete with a drive.
        let at = |path: &str| format!("{}{path}", if cfg!(windows) { "C:" } else { "" });
        let p = Policy {
            allowed_search_paths: vec![at("/data")],
            disabled_search_paths: vec![at("/data/secret")],
            ..Policy::default()
        };
        let r = p.path_rules();
        assert!(r.permits(at("/data/a.txt").as_ref()));
        assert!(!r.permits(at("/data/secret/b.txt").as_ref()));
        assert!(!r.permits(at("/home/x.txt").as_ref()));
        assert!(r.may_enter(at("/").as_ref()));
        assert!(!r.may_enter(at("/home").as_ref()));
        assert!(!r.may_enter(at("/data/secret").as_ref()));
        let parsed: Policy =
            serde_json::from_str(r#"{"DisabledSearchPaths":["/x"],"DisableScripts":true}"#)
                .unwrap();
        assert!(parsed.disable_scripts);
        // Misspelt or malformed rules are errors, not "no rules".
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("policy.json");
        assert!(from_json_file(&file).is_none());
        for text in [r#"{"DisabledPaths":["/x"]}"#, "{", ""] {
            std::fs::write(&file, text).unwrap();
            let p = from_json_file(&file).unwrap();
            assert!(p.error.is_some());
            assert!(!p.path_rules().permits(Path::new("/x")));
        }
    }
}
