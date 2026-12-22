// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Copying found files to a folder or into a ZIP file.
//!
//! Copies never damage what is there: a found file is never replaced by a copy, files are
//! written completely before they take the place of an older one, and an existing ZIP file
//! keeps its contents (the copies are added to it).

use std::borrow::Borrow;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::SystemTime;
use wedjat_core::{ContainerOptions, FileHit, VirtualItem, VirtualSource, safe_file_name};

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
    /// Replace files that were there before the copy. Found files, and copies made in the
    /// same run, are not replaced: those get a number. In a ZIP, a number is added instead.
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
    /// Keep the hidden, system and archive attributes (Windows).
    pub keep_attributes: bool,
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
            keep_attributes: false,
            container_files: false,
            containers: ContainerOptions::default(),
        }
    }
}

/// The outcome of a copy.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopySummary {
    pub copied: usize,
    /// Left out because of [`Duplicates::Skip`], or because the file already is where its
    /// copy would go.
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
pub fn copy_found<H: Borrow<FileHit>>(
    hits: &[H],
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
        let hit = hit.borrow();
        if hit.is_dir {
            summary.folders += 1;
            continue;
        }
        // The results may come from a file saved elsewhere.
        let on_disk = hit.source.as_ref().map_or(&hit.path, |s| &s.container);
        if let Err(e) = wedjat_core::policy::check(on_disk) {
            summary.failed.push((hit.path.clone(), e));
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

/// Tells files apart, whatever path leads to them.
#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = PathBuf;

/// The identity of an existing file (the target, for links).
fn file_id(path: &Path) -> Option<FileId> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        std::fs::canonicalize(path).ok()
    }
}

/// Whether something is at `path`, even a link that leads nowhere.
fn taken(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Calls `each` for every source: files on disk in order, then entries of containers, reading
/// each container only once. `each` returns false to stop.
fn for_each_source(
    sources: &[(Source, PathBuf)],
    opts: &CopyOptions,
    cancel: &AtomicBool,
    mut each: impl FnMut(usize, Option<Result<VirtualItem, String>>) -> bool,
) {
    let mut entries: Vec<(usize, &VirtualSource)> = Vec::new();
    for (i, (source, _)) in sources.iter().enumerate() {
        match source {
            Source::Disk(_) => {
                if cancel.load(Ordering::Relaxed) || !each(i, None) {
                    return;
                }
            }
            Source::Entry(hit) => match &hit.source {
                Some(s) => entries.push((i, s)),
                None => {
                    if !each(i, Some(Err("not a container entry".into()))) {
                        return;
                    }
                }
            },
        }
    }
    let wanted: Vec<&VirtualSource> = entries.iter().map(|(_, s)| *s).collect();
    let stopped = std::cell::Cell::new(false);
    let stop = || stopped.get() || cancel.load(Ordering::Relaxed);
    wedjat_core::read_virtual_many(&wanted, &opts.containers, &stop, &mut |n, item| {
        if !stop() && !each(entries[n].0, Some(item)) {
            stopped.set(true);
        }
    });
}

/// The relative target of an entry, with every part made a valid file name.
fn entry_target(rel: &Path, name: &str, structure: Structure) -> PathBuf {
    if structure == Structure::Flat {
        return PathBuf::from(safe_file_name(name));
    }
    let folder: PathBuf = rel
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .map(|c| safe_file_name(&c.as_os_str().to_string_lossy()))
        .collect();
    folder.join(safe_file_name(name))
}

fn copy_stream(from: &mut dyn Read, to: &mut dyn Write, cancel: &AtomicBool) -> Result<(), String> {
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        match from.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => to.write_all(&buf[..n]).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Creates a new file with a name of its own in `folder`, to be renamed when complete.
fn temporary_in(folder: &Path) -> Result<(PathBuf, File), String> {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = folder.join(format!(".wedjat-copy-{}-{n}.tmp", std::process::id()));
        match File::create_new(&path) {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", folder.display())),
        }
    }
}

/// Writes `target` completely or not at all, replacing a file already there only when
/// `replace` is set.
fn place(
    target: &Path,
    replace: bool,
    fill: impl FnOnce(&mut File) -> Result<(), String>,
) -> Result<(), String> {
    let folder = target.parent().unwrap_or(Path::new(""));
    let (tmp, mut file) = temporary_in(folder)?;
    let r = fill(&mut file).and_then(|()| {
        drop(file);
        if replace {
            #[cfg(windows)]
            if let Ok(m) = std::fs::metadata(target)
                && m.permissions().readonly()
            {
                // Windows doesn't replace read-only files.
                let mut p = m.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(false);
                let _ = std::fs::set_permissions(target, p);
            }
        } else if taken(target) {
            return Err("a file of this name appeared during the copy".into());
        }
        std::fs::rename(&tmp, target).map_err(|e| e.to_string())
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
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
    // Files that must not be replaced: the found files (and the containers of found entries),
    // and the copies made so far.
    let mut protected: HashSet<FileId> = sources
        .iter()
        .filter_map(|(s, _)| match s {
            Source::Disk(p) => file_id(p),
            Source::Entry(hit) => hit.source.as_ref().and_then(|s| file_id(&s.container)),
        })
        .collect();
    for_each_source(sources, opts, cancel, |i, item| {
        done.fetch_add(1, Ordering::Relaxed);
        let (source, from) = &sources[i];
        let item = match item {
            Some(Err(e)) => {
                if !cancel.load(Ordering::Relaxed) {
                    summary.failed.push((from.clone(), e));
                }
                return true;
            }
            Some(Ok(item)) => Some(item),
            None => None,
        };
        let rel = match &item {
            Some(it) => entry_target(&targets[i], &it.file_name, opts.structure),
            None => targets[i].clone(),
        };
        let mut target = root.join(&rel);
        let mut replace = false;
        if taken(&target) {
            let there = file_id(&target);
            let itself =
                matches!(source, Source::Disk(p) if there.is_some() && there == file_id(p));
            let replaceable =
                target.is_file() && there.as_ref().is_some_and(|id| !protected.contains(id));
            match opts.duplicates {
                Duplicates::Skip => {
                    summary.skipped += 1;
                    return true;
                }
                Duplicates::Overwrite if itself => {
                    summary.skipped += 1;
                    return true;
                }
                Duplicates::Overwrite if replaceable => replace = true,
                Duplicates::Overwrite | Duplicates::Number => {
                    let base = target.clone();
                    target = (2..)
                        .map(|n| numbered(&base, n))
                        .find(|c| !taken(c))
                        .unwrap_or(base);
                }
            }
        }
        let r = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(|e| e.to_string())
            .and_then(|()| match (source, item) {
                (Source::Disk(p), _) => copy_disk_file(p, &target, replace, opts, cancel),
                (Source::Entry(hit), Some(item)) => {
                    place(&target, replace, |f| {
                        f.write_all(&item.data).map_err(|e| e.to_string())
                    })?;
                    if opts.keep_times
                        && let Some(m) = hit.modified
                    {
                        set_times(&target, Some(m), None, None);
                    }
                    Ok(())
                }
                (Source::Entry(_), None) => Err("the entry could not be read".into()),
            });
        match r {
            Ok(()) => {
                summary.copied += 1;
                protected.extend(file_id(&target));
            }
            Err(_) if cancel.load(Ordering::Relaxed) => {}
            Err(e) => summary.failed.push((from.clone(), e)),
        }
        true
    });
    summary.cancelled = cancel.load(Ordering::Relaxed);
    Ok(())
}

/// Opens an ordinary file for reading; opening a pipe or device could wait forever.
fn open_file(path: &Path) -> Result<(File, std::fs::Metadata), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not an ordinary file".into());
    }
    File::open(path)
        .map(|f| (f, meta))
        .map_err(|e| e.to_string())
}

fn copy_disk_file(
    from: &Path,
    to: &Path,
    replace: bool,
    opts: &CopyOptions,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let (mut input, meta) = open_file(from)?;
    place(to, replace, |output| {
        #[cfg(unix)]
        {
            // A private file's copy is private too. The owner can always change the copy.
            use std::os::unix::fs::PermissionsExt;
            let mode = (meta.permissions().mode() & 0o777) | 0o600;
            let _ = output.set_permissions(std::fs::Permissions::from_mode(mode));
        }
        copy_stream(&mut input, output, cancel)
    })?;
    if opts.keep_times {
        set_times(
            to,
            meta.modified().ok(),
            meta.accessed().ok(),
            meta.created().ok(),
        );
    }
    #[cfg(windows)]
    if opts.keep_attributes {
        keep_attributes(&meta, to);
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

/// Gives a copy the hidden, system and archive attributes of the original.
#[cfg(windows)]
fn keep_attributes(original: &std::fs::Metadata, copy: &Path) {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
        FILE_ATTRIBUTE_SYSTEM, SetFileAttributesW,
    };
    let kept = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_ARCHIVE;
    let attributes = match original.file_attributes() & kept {
        0 => FILE_ATTRIBUTE_NORMAL,
        some => some,
    };
    let path: Vec<u16> = copy.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `path` ends with a zero and lives longer than the call.
    #[allow(unsafe_code)]
    unsafe {
        SetFileAttributesW(path.as_ptr(), attributes);
    }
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
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let folder = file.parent().unwrap_or(Path::new(""));
    if !folder.as_os_str().is_empty() {
        std::fs::create_dir_all(folder).map_err(|e| at(&e))?;
    }
    let mut used: HashSet<String> = HashSet::new();
    let exists = taken(file);
    if exists {
        // Checked before anything is written: only a real ZIP file is added to.
        let (f, _) = open_file(file).map_err(|e| at(&e))?;
        let archive = zip::ZipArchive::new(f).map_err(|e| {
            at(&format!(
                "already exists and is not a ZIP file, so it was left as it is ({e})"
            ))
        })?;
        used.extend(
            archive
                .file_names()
                .filter_map(Result::ok)
                .map(|n| n.to_lowercase()),
        );
    }
    // Everything is written to a new file, which takes the final name when it is complete.
    let (tmp, mut out) = temporary_in(folder)?;
    let r = (|| -> Result<bool, String> {
        let mut zip = if exists {
            let (mut old, _) = open_file(file)?;
            copy_stream(&mut old, &mut out, cancel)?;
            drop(out);
            let rw = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&tmp)
                .map_err(|e| e.to_string())?;
            zip::ZipWriter::new_append(rw).map_err(|e| e.to_string())?
        } else {
            zip::ZipWriter::new(out)
        };
        let mut broken = None;
        for_each_source(sources, opts, cancel, |i, item| {
            done.fetch_add(1, Ordering::Relaxed);
            match add_to_zip(
                &mut zip,
                &sources[i],
                &targets[i],
                item,
                &mut used,
                opts,
                cancel,
            ) {
                Ok(true) => summary.copied += 1,
                Ok(false) => summary.skipped += 1,
                Err(_) if cancel.load(Ordering::Relaxed) => {}
                Err((e, usable)) => {
                    summary.failed.push((sources[i].1.clone(), e.clone()));
                    if !usable {
                        broken = Some(e);
                        return false;
                    }
                }
            }
            true
        });
        if let Some(e) = broken {
            summary.copied = 0;
            return Err(e);
        }
        zip.finish()
            .and_then(|f| f.sync_all().map_err(Into::into))
            .map_err(|e| e.to_string())?;
        Ok(summary.copied > 0)
    })();
    summary.cancelled = cancel.load(Ordering::Relaxed);
    match r {
        Ok(true) => std::fs::rename(&tmp, file).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            summary.copied = 0;
            at(&e)
        }),
        // Nothing was added.
        Ok(false) => {
            let _ = std::fs::remove_file(&tmp);
            Ok(())
        }
        Err(_) if summary.cancelled => {
            let _ = std::fs::remove_file(&tmp);
            summary.copied = 0;
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(at(&e))
        }
    }
}

/// Adds one source to the ZIP. Returns whether it was added (false: skipped). An error says
/// whether the ZIP can still be used.
fn add_to_zip(
    zip: &mut zip::ZipWriter<File>,
    (source, _): &(Source, PathBuf),
    rel: &Path,
    item: Option<Result<VirtualItem, String>>,
    used: &mut HashSet<String>,
    opts: &CopyOptions,
    cancel: &AtomicBool,
) -> Result<bool, (String, bool)> {
    let usable = |e: String| (e, true);
    let item = item.transpose().map_err(usable)?;
    let (rel, modified, input) = match (source, &item) {
        (Source::Disk(p), _) => {
            let (f, meta) = open_file(p).map_err(usable)?;
            (rel.to_path_buf(), meta.modified().ok(), Some(f))
        }
        (Source::Entry(hit), Some(it)) => (
            entry_target(rel, &it.file_name, opts.structure),
            hit.modified,
            None,
        ),
        (Source::Entry(_), None) => return Err(usable("the entry could not be read".into())),
    };
    let base = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let mut name = base.clone();
    if used.contains(&name.to_lowercase()) {
        if opts.duplicates == Duplicates::Skip {
            return Ok(false);
        }
        name = (2..)
            .map(|n| {
                numbered(Path::new(&base), n)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .find(|n| !used.contains(&n.to_lowercase()))
            .unwrap_or(base);
    }
    let mut options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    if opts.keep_times
        && let Some(t) = modified.and_then(zip_time)
    {
        options = options.last_modified_time(t);
    }
    zip.start_file(name.clone(), options)
        .map_err(|e| (e.to_string(), false))?;
    let r = match (input, item) {
        (Some(mut f), _) => copy_stream(&mut f, zip, cancel),
        (None, Some(it)) => zip.write_all(&it.data).map_err(|e| e.to_string()),
        (None, None) => Ok(()),
    };
    if let Err(e) = r {
        // Take the half-written entry out again.
        let usable = zip.abort_file().is_ok();
        return Err((e, usable));
    }
    used.insert(name.to_lowercase());
    Ok(true)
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
    fn found_files_are_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir(d.join("sub")).unwrap();
        std::fs::write(d.join("x.txt"), "one").unwrap();
        std::fs::write(d.join("sub/x.txt"), "two").unwrap();
        std::fs::write(d.join("y.txt"), "old").unwrap();
        std::fs::write(d.join("sub/y.txt"), "new").unwrap();
        let hits = vec![
            hit(&d.join("sub/x.txt")),
            hit(&d.join("x.txt")),
            hit(&d.join("sub/y.txt")),
        ];
        let opts = CopyOptions {
            duplicates: Duplicates::Overwrite,
            ..CopyOptions::default()
        };
        let (cancel, done) = (AtomicBool::new(false), AtomicUsize::new(0));
        let s = copy_found(&hits, &Destination::Folder(d.into()), &opts, &cancel, &done);
        let read = |p: &str| std::fs::read_to_string(d.join(p)).unwrap();
        assert_eq!((s.copied, s.skipped, s.failed.len()), (2, 1, 0));
        assert_eq!(read("x.txt"), "one");
        assert_eq!(read("x (2).txt"), "two");
        assert_eq!(read("y.txt"), "new");
        // A ZIP keeps what it has; another file is not taken for one.
        let zip = Destination::Zip(d.join("found.zip"));
        for _ in 0..2 {
            let s = copy_found(&hits[..1], &zip, &opts, &cancel, &done);
            assert_eq!(s.copied, 1);
        }
        let archive = zip::ZipArchive::new(File::open(d.join("found.zip")).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        let s = copy_found(
            &hits[..1],
            &Destination::Zip(d.join("y.txt")),
            &opts,
            &cancel,
            &done,
        );
        assert_eq!((s.copied, s.failed.len()), (0, 1));
        assert_eq!(read("y.txt"), "new");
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
