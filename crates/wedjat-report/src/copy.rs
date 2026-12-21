// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Copying found files to a folder or into a ZIP file.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::SystemTime;
use wedjat_core::{ContainerOptions, FileHit};

/// Where the copies go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    Folder(PathBuf),
    Zip(PathBuf),
}

impl Destination {
    /// A ZIP file when the path ends in `.zip`, otherwise a folder.
    pub fn from_path(path: PathBuf) -> Self {
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            Destination::Zip(path)
        } else {
            Destination::Folder(path)
        }
    }
}

/// How copied files are arranged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Structure {
    /// Every file directly in the destination.
    #[default]
    Flat,
    /// The whole folder path of each file is recreated (without the drive or root).
    FullPath,
    /// Folders are recreated below the deepest folder all files share.
    FromCommonFolder,
}

/// What to do when a file of the same name is already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Duplicates {
    /// Add a number: `name (2).ext`.
    #[default]
    Number,
    /// Replace it (in a ZIP, a number is added instead).
    Overwrite,
    /// Keep the existing file and skip this one.
    Skip,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CopyOptions {
    pub structure: Structure,
    pub duplicates: Duplicates,
    /// Keep modification and access times (and creation times on Windows).
    pub keep_times: bool,
    /// Keep the read-only flag.
    pub keep_read_only: bool,
    /// For entries of archives and mail files, copy the archive or mail file itself.
    pub container_files: bool,
    /// How archive and mail entries are read.
    pub containers: ContainerOptions,
}

impl Default for CopyOptions {
    fn default() -> Self {
        CopyOptions {
            structure: Structure::Flat,
            duplicates: Duplicates::Number,
            keep_times: true,
            keep_read_only: false,
            container_files: false,
            containers: ContainerOptions::default(),
        }
    }
}

/// The outcome of a copy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopySummary {
    pub copied: usize,
    pub skipped: usize,
    /// Folders among the results are not copied.
    pub folders: usize,
    pub failed: Vec<(PathBuf, String)>,
    pub cancelled: bool,
}

/// One thing to copy: a file on disk or an entry of a container.
enum Source<'a> {
    Disk(PathBuf),
    Entry(&'a FileHit),
}

/// Relative path of `path` without its drive or root.
fn without_root(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Prefix(p) => {
                // `C:` becomes `C`; network shares become `server/share`.
                let s = p.as_os_str().to_string_lossy();
                let cleaned: String = s
                    .trim_start_matches(['\\', '/', '?', '.'])
                    .replace(':', "")
                    .replace(['\\', '/'], std::path::MAIN_SEPARATOR_STR);
                for part in cleaned
                    .split(std::path::MAIN_SEPARATOR)
                    .filter(|p| !p.is_empty())
                {
                    out.push(part);
                }
            }
            Component::Normal(n) => out.push(n),
            Component::RootDir | Component::CurDir | Component::ParentDir => {}
        }
    }
    out
}

/// The deepest folder shared by all `paths`.
fn common_folder(paths: &[PathBuf]) -> PathBuf {
    let mut iter = paths.iter().filter_map(|p| p.parent());
    let Some(first) = iter.next() else {
        return PathBuf::new();
    };
    let mut common: Vec<Component> = first.components().collect();
    for p in iter {
        let n = common
            .iter()
            .zip(p.components())
            .take_while(|(a, b)| *a == b)
            .count();
        common.truncate(n);
    }
    common.iter().collect()
}

/// Relative target path of each source, by the chosen structure.
fn plan(paths: &[PathBuf], structure: Structure) -> Vec<PathBuf> {
    let common = common_folder(paths);
    paths
        .iter()
        .map(|p| {
            let name = p
                .file_name()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("item"));
            match structure {
                Structure::Flat => name,
                Structure::FullPath => without_root(p),
                Structure::FromCommonFolder => {
                    let rel = p.strip_prefix(&common).unwrap_or(p);
                    let rel = without_root(rel);
                    if rel.as_os_str().is_empty() {
                        name
                    } else {
                        rel
                    }
                }
            }
        })
        .collect()
}

fn numbered(path: &Path, n: usize) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    path.with_file_name(format!("{stem} ({n}){ext}"))
}

fn zip_time(t: SystemTime) -> Option<zip::DateTime> {
    let ts = jiff::Timestamp::try_from(t).ok()?;
    let dt = ts
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .datetime();
    zip::DateTime::from_date_and_time(
        u16::try_from(dt.year()).ok()?,
        u8::try_from(dt.month()).ok()?,
        u8::try_from(dt.day()).ok()?,
        u8::try_from(dt.hour()).ok()?,
        u8::try_from(dt.minute()).ok()?,
        u8::try_from(dt.second()).ok()?,
    )
    .ok()
}

/// Copies the found files. `done` counts processed items for progress; setting `cancel` stops
/// the copy after the current file.
pub fn copy_found(
    hits: &[FileHit],
    dest: &Destination,
    opts: &CopyOptions,
    cancel: &AtomicBool,
    done: &AtomicUsize,
) -> CopySummary {
    let mut summary = CopySummary::default();
    // Collect sources, keeping each container file only once.
    let mut sources: Vec<(Source, PathBuf)> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for hit in hits {
        if hit.is_dir {
            summary.folders += 1;
            continue;
        }
        match &hit.source {
            Some(src) if opts.container_files => {
                if seen.insert(src.container.clone()) {
                    sources.push((Source::Disk(src.container.clone()), src.container.clone()));
                }
            }
            Some(_) => sources.push((Source::Entry(hit), hit.path.clone())),
            None => {
                if seen.insert(hit.path.clone()) {
                    sources.push((Source::Disk(hit.path.clone()), hit.path.clone()));
                }
            }
        }
    }
    let paths: Vec<PathBuf> = sources.iter().map(|(_, p)| p.clone()).collect();
    let targets = plan(&paths, opts.structure);
    let result = match dest {
        Destination::Folder(root) => {
            to_folder(root, &sources, &targets, opts, cancel, done, &mut summary)
        }
        Destination::Zip(file) => {
            to_zip(file, &sources, &targets, opts, cancel, done, &mut summary)
        }
    };
    if let Err(e) = result {
        let path = match dest {
            Destination::Folder(p) | Destination::Zip(p) => p.clone(),
        };
        summary.failed.push((path, e));
    }
    summary
}

fn entry_bytes(hit: &FileHit, opts: &CopyOptions) -> Result<(Vec<u8>, String), String> {
    let src = hit.source.as_ref().ok_or("not a container entry")?;
    let item = wedjat_core::read_virtual(src, &opts.containers)?;
    Ok((item.data, item.file_name))
}

#[allow(clippy::too_many_arguments)]
fn to_folder(
    root: &Path,
    sources: &[(Source, PathBuf)],
    targets: &[PathBuf],
    opts: &CopyOptions,
    cancel: &AtomicBool,
    done: &AtomicUsize,
    summary: &mut CopySummary,
) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    for ((source, from), rel) in sources.iter().zip(targets) {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        done.fetch_add(1, Ordering::Relaxed);
        let payload = match source {
            Source::Disk(_) => None,
            Source::Entry(hit) => match entry_bytes(hit, opts) {
                Ok(p) => Some(p),
                Err(e) => {
                    summary.failed.push((from.clone(), e));
                    continue;
                }
            },
        };
        let rel = match &payload {
            Some((_, name)) if opts.structure == Structure::Flat => PathBuf::from(name),
            _ => rel.clone(),
        };
        let mut target = root.join(&rel);
        if target.exists() {
            match opts.duplicates {
                Duplicates::Skip => {
                    summary.skipped += 1;
                    continue;
                }
                Duplicates::Overwrite => {}
                Duplicates::Number => {
                    let base = target.clone();
                    target = (2..)
                        .map(|n| numbered(&base, n))
                        .find(|c| !c.exists())
                        .unwrap_or(base);
                }
            }
        }
        if let Some(parent) = target.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            summary.failed.push((from.clone(), e.to_string()));
            continue;
        }
        let r = match (source, payload) {
            (Source::Disk(p), _) => copy_disk_file(p, &target, opts),
            (Source::Entry(hit), Some((data, _))) => std::fs::write(&target, data)
                .map_err(|e| e.to_string())
                .map(|()| {
                    if opts.keep_times
                        && let Some(m) = hit.modified
                    {
                        set_times(&target, Some(m), None, None);
                    }
                }),
            (Source::Entry(_), None) => Err("the entry could not be read".into()),
        };
        match r {
            Ok(()) => summary.copied += 1,
            Err(e) => summary.failed.push((from.clone(), e)),
        }
    }
    Ok(())
}

fn copy_disk_file(from: &Path, to: &Path, opts: &CopyOptions) -> Result<(), String> {
    let meta = std::fs::metadata(from).map_err(|e| e.to_string())?;
    if to.exists() {
        // Overwriting: a read-only target cannot be replaced otherwise.
        if let Ok(m) = std::fs::metadata(to)
            && m.permissions().readonly()
        {
            let mut p = m.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            let _ = std::fs::set_permissions(to, p);
        }
    }
    let mut input = File::open(from).map_err(|e| e.to_string())?;
    let mut output = File::create(to).map_err(|e| e.to_string())?;
    io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
    drop(output);
    if opts.keep_times {
        set_times(
            to,
            meta.modified().ok(),
            meta.accessed().ok(),
            meta.created().ok(),
        );
    }
    if opts.keep_read_only && meta.permissions().readonly() {
        let mut p = std::fs::metadata(to)
            .map_err(|e| e.to_string())?
            .permissions();
        p.set_readonly(true);
        std::fs::set_permissions(to, p).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn set_times(
    path: &Path,
    modified: Option<SystemTime>,
    accessed: Option<SystemTime>,
    created: Option<SystemTime>,
) {
    let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) else {
        return;
    };
    let mut times = std::fs::FileTimes::new();
    if let Some(m) = modified {
        times = times.set_modified(m);
    }
    if let Some(a) = accessed {
        times = times.set_accessed(a);
    }
    #[cfg(windows)]
    if let Some(c) = created {
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(c);
    }
    #[cfg(not(windows))]
    let _ = created;
    let _ = file.set_times(times);
}

#[allow(clippy::too_many_arguments)]
fn to_zip(
    file: &Path,
    sources: &[(Source, PathBuf)],
    targets: &[PathBuf],
    opts: &CopyOptions,
    cancel: &AtomicBool,
    done: &AtomicUsize,
    summary: &mut CopySummary,
) -> Result<(), String> {
    if let Some(parent) = file.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let out = File::create(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut zip = zip::ZipWriter::new(out);
    let mut used: HashMap<String, usize> = HashMap::new();
    for ((source, from), rel) in sources.iter().zip(targets) {
        if cancel.load(Ordering::Relaxed) {
            summary.cancelled = true;
            break;
        }
        done.fetch_add(1, Ordering::Relaxed);
        let (data, modified, rel) = match source {
            Source::Disk(p) => (
                None,
                std::fs::metadata(p).ok().and_then(|m| m.modified().ok()),
                rel.clone(),
            ),
            Source::Entry(hit) => match entry_bytes(hit, opts) {
                Ok((data, name)) => {
                    let rel = if opts.structure == Structure::Flat {
                        PathBuf::from(name)
                    } else {
                        rel.clone()
                    };
                    (Some(data), hit.modified, rel)
                }
                Err(e) => {
                    summary.failed.push((from.clone(), e));
                    continue;
                }
            },
        };
        let mut name = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let key = name.to_lowercase();
        if let Some(count) = used.get(&key).copied() {
            if opts.duplicates == Duplicates::Skip {
                summary.skipped += 1;
                continue;
            }
            let n = count + 1;
            used.insert(key, n);
            name = numbered(Path::new(&name), n)
                .to_string_lossy()
                .replace('\\', "/");
            used.insert(name.to_lowercase(), 1);
        } else {
            used.insert(key, 1);
        }
        let mut options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true);
        if opts.keep_times
            && let Some(t) = modified.and_then(zip_time)
        {
            options = options.last_modified_time(t);
        }
        let r = (|| -> Result<(), String> {
            zip.start_file(name.clone(), options)
                .map_err(|e| e.to_string())?;
            match (data, source) {
                (Some(d), _) => zip.write_all(&d).map_err(|e| e.to_string())?,
                (None, Source::Disk(p)) => {
                    let mut f = File::open(p).map_err(|e| e.to_string())?;
                    io::copy(&mut f, &mut zip).map_err(|e| e.to_string())?;
                }
                (None, Source::Entry(_)) => {}
            }
            Ok(())
        })();
        match r {
            Ok(()) => summary.copied += 1,
            Err(e) => summary.failed.push((from.clone(), e)),
        }
    }
    zip.finish()
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(path: &Path) -> FileHit {
        FileHit {
            path: path.to_path_buf(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            folder: path.parent().unwrap().to_path_buf(),
            ..FileHit::default()
        }
    }

    #[test]
    fn structures() {
        let paths = vec![PathBuf::from("/a/b/c/x.txt"), PathBuf::from("/a/b/d/y.txt")];
        assert_eq!(
            plan(&paths, Structure::Flat),
            vec![PathBuf::from("x.txt"), PathBuf::from("y.txt")]
        );
        assert_eq!(
            plan(&paths, Structure::FromCommonFolder),
            vec![PathBuf::from("c/x.txt"), PathBuf::from("d/y.txt")]
        );
        assert_eq!(
            plan(&paths, Structure::FullPath)[0],
            PathBuf::from("a/b/c/x.txt")
        );
        assert_eq!(
            numbered(Path::new("d/x.txt"), 2),
            PathBuf::from("d/x (2).txt")
        );
    }

    #[test]
    fn copies_with_numbering_and_into_zip() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("one")).unwrap();
        std::fs::create_dir_all(src.join("two")).unwrap();
        std::fs::write(src.join("one/x.txt"), "1").unwrap();
        std::fs::write(src.join("two/x.txt"), "2").unwrap();
        let hits = vec![hit(&src.join("one/x.txt")), hit(&src.join("two/x.txt"))];
        let out = dir.path().join("out");
        let (cancel, done) = (AtomicBool::new(false), AtomicUsize::new(0));
        let s = copy_found(
            &hits,
            &Destination::Folder(out.clone()),
            &CopyOptions::default(),
            &cancel,
            &done,
        );
        assert_eq!(s.copied, 2);
        assert_eq!(std::fs::read_to_string(out.join("x (2).txt")).unwrap(), "2");
        let zip_path = dir.path().join("found.zip");
        let opts = CopyOptions {
            structure: Structure::FromCommonFolder,
            ..CopyOptions::default()
        };
        let s = copy_found(
            &hits,
            &Destination::from_path(zip_path.clone()),
            &opts,
            &cancel,
            &done,
        );
        assert_eq!(s.copied, 2);
        let archive = zip::ZipArchive::new(File::open(zip_path).unwrap()).unwrap();
        let mut names: Vec<String> = archive
            .file_names()
            .filter_map(Result::ok)
            .map(|n| n.into_owned())
            .collect();
        names.sort_unstable();
        assert_eq!(names, vec!["one/x.txt", "two/x.txt"]);
    }
}
