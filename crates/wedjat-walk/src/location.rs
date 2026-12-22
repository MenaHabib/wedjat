// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Turning a location list into search roots, exclusions and folder filters.

use regex::{Regex, RegexBuilder};
use std::path::{Path, PathBuf};
use wedjat_expr::locations::{self, LocationEntry};
use wedjat_expr::wildcard::WildcardOptions;
use wedjat_match::{ExprType, NameMatcher, TextMatchOptions};

/// How folder filters (`folder:`, `skip:`) and path segments are interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum LocationSyntax {
    /// Filters match folder names containing the text (case-insensitive).
    #[default]
    Plain,
    /// Filters are regular expressions, and path segments of locations that contain regex
    /// syntax are matched as anchored regular expressions.
    Regex,
    /// Filters are Boolean expressions.
    Boolean,
}

/// A folder-name filter.
#[derive(Debug, Clone)]
pub struct Filter {
    pub source: String,
    matcher: NameMatcher,
}

impl Filter {
    fn new(source: &str, ty: LocationSyntax) -> Result<Self, String> {
        let expr_type = match ty {
            LocationSyntax::Plain => ExprType::Plain,
            LocationSyntax::Regex => ExprType::Regex,
            LocationSyntax::Boolean => ExprType::Boolean,
        };
        let matcher = NameMatcher::new(
            source,
            expr_type,
            WildcardOptions::default(),
            &TextMatchOptions::default(),
            None,
        )?;
        Ok(Filter {
            source: source.to_string(),
            matcher,
        })
    }

    /// Whether a folder name matches the filter.
    pub fn is_match(&self, folder_name: &str) -> bool {
        self.matcher.is_match(folder_name)
    }
}

/// A search root: a base path plus, for regex locations, anchored patterns that the next
/// folder levels below the base must match.
#[derive(Debug, Clone)]
pub struct Root {
    pub base: PathBuf,
    pub parts: Vec<Regex>,
}

/// A fully resolved location list.
#[derive(Debug, Clone, Default)]
pub struct Resolved {
    pub roots: Vec<Root>,
    pub excludes: Vec<PathBuf>,
    pub only_under: Vec<Filter>,
    pub skip: Vec<Filter>,
    /// Folders that may not be searched (an administrator's policy).
    pub rules: crate::PathRules,
}

impl Resolved {
    /// Whether `path` is an excluded location or lies inside one.
    pub fn is_excluded(&self, path: &Path) -> bool {
        self.excludes.iter().any(|e| path_starts_with(path, e))
    }

    /// Whether a walk of these locations would report `path`, decided from the path alone.
    /// Used for items known from elsewhere (an index), which are not walked to.
    pub fn accepts(&self, path: &Path, is_dir: bool, subfolders: bool) -> bool {
        if self.is_excluded(path) || !self.rules.permits_real(path) {
            return false;
        }
        self.roots.iter().any(|root| {
            let Some(rel) = relative_to(path, &root.base) else {
                return false;
            };
            if rel.is_empty() {
                // The location itself: reported when it is a file.
                return !is_dir && root.parts.is_empty() && self.only_under.is_empty();
            }
            let parts = root.parts.len();
            if rel.len() < parts || (rel.len() == parts && parts > 0 && !is_dir) {
                return false;
            }
            if !subfolders && rel.len() > parts + 1 {
                return false;
            }
            let folders = if is_dir {
                &rel[..]
            } else {
                &rel[..rel.len() - 1]
            };
            if folders
                .iter()
                .any(|n| self.skip.iter().any(|f| f.is_match(n)))
            {
                return false;
            }
            root.parts.iter().zip(&rel).all(|(re, n)| re.is_match(n))
                && (self.only_under.is_empty()
                    || folders
                        .iter()
                        .any(|n| self.only_under.iter().any(|f| f.is_match(n))))
        })
    }
}

impl Resolved {
    /// Whether items below the folder `dir` could be reported, for folders that are not
    /// reported themselves.
    pub fn may_hold(&self, dir: &Path) -> bool {
        !self.is_excluded(dir)
            && self
                .roots
                .iter()
                .any(|r| path_starts_with(dir, &r.base) || path_starts_with(&r.base, dir))
    }
}

/// The names below `base` on the way to `path`, or `None` when it isn't there.
fn relative_to(path: &Path, base: &Path) -> Option<Vec<String>> {
    path_starts_with(path, base).then(|| {
        path.components()
            .skip(base.components().count())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect()
    })
}

/// Whether `path` is `prefix` or inside it, comparing whole names and ignoring case where the
/// system's file names do.
#[cfg(any(windows, target_os = "macos"))]
pub fn path_starts_with(path: &Path, prefix: &Path) -> bool {
    let mut a = path.components();
    for pc in prefix.components() {
        match a.next() {
            Some(c) if c.as_os_str().eq_ignore_ascii_case(pc.as_os_str()) => {}
            _ => return false,
        }
    }
    true
}

/// Whether `path` is `prefix` or inside it, comparing whole names.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn path_starts_with(path: &Path, prefix: &Path) -> bool {
    path.starts_with(prefix)
}

/// Resolves a location list (plus global filters, each itself a location list).
/// Relative paths are taken relative to `cwd`.
pub fn resolve(
    locations: &str,
    global: &[String],
    ty: LocationSyntax,
    cwd: &Path,
) -> Result<Resolved, String> {
    let mut entries = locations::parse(locations);
    for p in global {
        entries.extend(locations::parse(p));
    }
    let mut out = Resolved::default();
    add_entries(&mut out, entries, ty, cwd, 0)?;
    if out.roots.is_empty() {
        return Err("no location to search (the location list is empty)".into());
    }
    Ok(out)
}

fn add_entries(
    out: &mut Resolved,
    entries: Vec<LocationEntry>,
    ty: LocationSyntax,
    cwd: &Path,
    depth: usize,
) -> Result<(), String> {
    if depth > 8 {
        return Err("location lists are nested too deeply".into());
    }
    for entry in entries {
        match entry {
            LocationEntry::Path(loc) => {
                if loc.trim() == "<AllDrives>" {
                    for drive in all_local_drives() {
                        out.roots.push(Root {
                            base: drive,
                            parts: Vec::new(),
                        });
                    }
                    continue;
                }
                if loc.trim() == "<Mail>" {
                    let folders = mail_folders();
                    if folders.is_empty() {
                        return Err("no mail folders were found on this computer".into());
                    }
                    out.roots.extend(folders.into_iter().map(|base| Root {
                        base,
                        parts: Vec::new(),
                    }));
                    continue;
                }
                let expanded = locations::expand(&loc, &folder_value)?;
                out.roots.push(make_root(&expanded, ty, cwd)?);
            }
            LocationEntry::Exclude(p) => {
                let expanded = locations::expand(&p, &folder_value)?;
                out.excludes.push(absolute(&expanded, cwd));
            }
            LocationEntry::OnlyUnder(f) => out.only_under.push(Filter::new(&f, ty)?),
            LocationEntry::Skip(f) => out.skip.push(Filter::new(&f, ty)?),
            LocationEntry::ListFile(file) => {
                let expanded = locations::expand(&file, &folder_value)?;
                let path = absolute(&expanded, cwd);
                let contents = std::fs::read_to_string(&path)
                    .map_err(|e| format!("cannot read location list '{}': {e}", path.display()))?;
                add_entries(out, locations::parse_lines(&contents), ty, cwd, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn absolute(p: &str, cwd: &Path) -> PathBuf {
    let path = PathBuf::from(p);
    let full = if path.is_absolute() || p.starts_with("\\\\") {
        path
    } else {
        cwd.join(path)
    };
    resolve_parents(full)
}

/// Resolves `..`, so that exclusions, indexes and policies see the folder that is meant.
fn resolve_parents(path: PathBuf) -> PathBuf {
    use std::path::Component;
    if !path.components().any(|c| c == Component::ParentDir) {
        return path;
    }
    // Elsewhere than on Windows, `..` after a link leads out of the link's target.
    if !cfg!(windows)
        && let Ok(real) = std::fs::canonicalize(&path)
    {
        return real;
    }
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn is_separator(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

fn has_regex_syntax(segment: &str) -> bool {
    segment.contains(['*', '+', '?', '[', ']', '(', ')', '{', '}', '|', '^', '$'])
}

fn make_root(location: &str, ty: LocationSyntax, cwd: &Path) -> Result<Root, String> {
    if ty != LocationSyntax::Regex || !location.split(is_separator).any(has_regex_syntax) {
        return Ok(Root {
            base: absolute(location, cwd),
            parts: Vec::new(),
        });
    }
    // Split on separators by hand: on Windows `\` is a separator, not a regex escape, here.
    let segments: Vec<&str> = location.split(is_separator).collect();
    let first_pattern = segments
        .iter()
        .position(|s| has_regex_syntax(s))
        .unwrap_or(segments.len());
    let mut base_str = segments[..first_pattern].join(std::path::MAIN_SEPARATOR_STR);
    if base_str.is_empty() && location.starts_with(is_separator) {
        base_str = std::path::MAIN_SEPARATOR_STR.to_string();
    }
    if cfg!(windows) && base_str.ends_with(':') {
        base_str.push('\\');
    }
    let parts = segments[first_pattern..]
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| {
            RegexBuilder::new(&format!("^(?:{s})$"))
                .case_insensitive(true)
                .build()
                .map_err(|e| format!("invalid location pattern '{s}': {e}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Root {
        base: absolute(&base_str, cwd),
        parts,
    })
}

/// The folders where mail programs keep mailboxes that can be searched (MBOX and PST files).
fn mail_folders() -> Vec<PathBuf> {
    let below =
        |dir: Option<PathBuf>, parts: &[&str]| dir.map(|d| parts.iter().fold(d, |d, p| d.join(p)));
    let (home, config, local) = (dirs::home_dir(), dirs::config_dir(), dirs::data_local_dir());
    let documents = own(dirs::document_dir(), "Documents");
    let candidates = if cfg!(windows) {
        vec![
            below(config, &["Thunderbird", "Profiles"]),
            below(local, &["Microsoft", "Outlook"]),
            below(documents, &["Outlook Files"]),
        ]
    } else if cfg!(target_os = "macos") {
        vec![below(home, &["Library", "Thunderbird", "Profiles"])]
    } else {
        vec![
            below(home.clone(), &[".thunderbird"]),
            below(
                home.clone(),
                &["snap", "thunderbird", "common", ".thunderbird"],
            ),
            below(
                home.clone(),
                &[".var", "app", "org.mozilla.Thunderbird", ".thunderbird"],
            ),
            below(local, &["evolution", "mail"]),
            below(home, &["Mail"]),
        ]
    };
    candidates
        .into_iter()
        .flatten()
        .filter(|p| p.is_dir())
        .collect()
}

fn all_local_drives() -> Vec<PathBuf> {
    if cfg!(windows) {
        (b'A'..=b'Z')
            .map(|d| PathBuf::from(format!("{}:\\", char::from(d))))
            .filter(|p| p.exists())
            .collect()
    } else {
        vec![PathBuf::from("/")]
    }
}

fn path_string(p: Option<PathBuf>) -> Option<String> {
    p.map(|p| p.to_string_lossy().into_owned())
}

fn drive_of(p: Option<PathBuf>) -> Option<String> {
    let p = p?;
    let root: PathBuf = p
        .components()
        .take_while(|c| {
            matches!(
                c,
                std::path::Component::Prefix(_) | std::path::Component::RootDir
            )
        })
        .collect();
    path_string(Some(root))
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from)
}

/// A folder of the user. Linux systems without a desktop don't say where it is: then the folder
/// with the usual name is taken, if there is one.
fn own(known: Option<PathBuf>, name: &str) -> Option<PathBuf> {
    known.or_else(|| Some(dirs::home_dir()?.join(name)).filter(|p| p.is_dir()))
}

/// Path of a standard folder (`<Documents>`, ...) on this computer, or `None` if unknown.
pub fn folder_value(name: &str) -> Option<String> {
    let exe_dir = || {
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
    };
    match name {
        "Documents" => path_string(own(dirs::document_dir(), name)),
        "DocumentsDrive" => drive_of(own(dirs::document_dir(), "Documents")),
        "Desktop" => path_string(own(dirs::desktop_dir(), name)),
        "Home" => path_string(dirs::home_dir()),
        "Music" => path_string(own(dirs::audio_dir(), name)),
        "Pictures" => path_string(own(dirs::picture_dir(), name)),
        "Videos" => path_string(own(dirs::video_dir(), name)),
        "Downloads" => path_string(own(dirs::download_dir(), name)),
        "Config" => path_string(dirs::config_dir()),
        "ConfigDrive" => drive_of(dirs::config_dir()),
        "LocalData" => path_string(dirs::data_local_dir()),
        "Fonts" => path_string(dirs::font_dir()),
        "Templates" => path_string(dirs::template_dir()),
        "Temp" => path_string(Some(std::env::temp_dir())),
        "ProgramFiles" => path_string(env_path("ProgramFiles")),
        "ProgramData" => path_string(env_path("ProgramData")),
        "PublicDocuments" => path_string(env_path("PUBLIC").map(|p| p.join("Documents"))),
        "Windows" => path_string(env_path("SystemRoot").or_else(|| env_path("windir"))),
        "System" => path_string(env_path("SystemRoot").map(|p| p.join("System32"))),
        "SystemDrive" => drive_of(env_path("SystemRoot")),
        "AppFolder" => path_string(exe_dir()),
        "AppDrive" => drive_of(exe_dir()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_entries() {
        let cwd = std::env::temp_dir();
        let r = resolve(
            "a;!a/skip;folder:finance;skip:.cache",
            &["skip:target".to_string()],
            LocationSyntax::Plain,
            &cwd,
        )
        .unwrap();
        assert_eq!(r.roots[0].base, cwd.join("a"));
        assert!(r.is_excluded(&cwd.join("a").join("skip").join("x.txt")));
        assert!(!r.is_excluded(&cwd.join("a").join("skipped")));
        assert!(r.only_under[0].is_match("Finance-2026"));
        assert_eq!(r.skip.len(), 2);
        assert!(resolve("", &[], LocationSyntax::Plain, &cwd).is_err());
    }

    #[test]
    fn accepts_like_a_walk() {
        let cwd = std::env::temp_dir();
        let r = |l: &str| resolve(l, &[], LocationSyntax::Plain, &cwd).unwrap();
        let at = |p: &str| cwd.join(p);
        assert!(r("a").accepts(&at("a/x/y.txt"), false, true));
        assert!(!r("a").accepts(&at("a/x/y.txt"), false, false));
        assert!(!r("a").accepts(&at("ab/y.txt"), false, true));
        assert!(!r("a;skip:x").accepts(&at("a/x/y.txt"), false, true));
        // A file's own name isn't a folder name.
        assert!(r("a;skip:y").accepts(&at("a/x/y.txt"), false, true));
        assert!(!r("a;!a/x").accepts(&at("a/x/y.txt"), false, true));
        assert!(!r("a;folder:z").accepts(&at("a/x/y.txt"), false, true));
        assert!(r("a;folder:x").accepts(&at("a/x/y.txt"), false, true));
        assert_eq!(r("a/../b").roots[0].base, at("b"));
    }

    #[test]
    fn regex_roots() {
        let cwd = std::env::temp_dir();
        let r = resolve("/opt/build/.*/stable", &[], LocationSyntax::Regex, &cwd).unwrap();
        let root = &r.roots[0];
        #[cfg(not(windows))]
        assert_eq!(
            root.base,
            PathBuf::from(format!("{0}opt{0}build", std::path::MAIN_SEPARATOR))
        );
        assert_eq!(root.parts.len(), 2);
        assert!(root.parts[1].is_match("Stable"));
        assert!(!root.parts[1].is_match("stables"));
    }

    #[test]
    fn location_list_file() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("list.txt");
        std::fs::write(&list, "one\ntwo\nskip:.git\n").unwrap();
        let r = resolve(
            &format!("@{}", list.display()),
            &[],
            LocationSyntax::Plain,
            dir.path(),
        )
        .unwrap();
        assert_eq!(r.roots.len(), 2);
        assert_eq!(r.skip[0].source, ".git");
    }

    #[test]
    fn standard_folders() {
        assert!(folder_value("Temp").is_some());
        assert!(folder_value("NoSuchFolder").is_none());
        assert!(resolve("<NoSuchFolder>", &[], LocationSyntax::Plain, Path::new("/")).is_err());
    }
}
