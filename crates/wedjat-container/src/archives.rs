// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Archive readers.

use crate::{Control, Item, Kind, Options, civil_to_system};
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TOO_LARGE: &str = "larger than the size limit for container entries";
const TOO_MUCH: &str = "the container unpacks to more than the size limit";
const ENCRYPTED: &str = "the entry is encrypted";

/// What was read of an entry.
struct Contents {
    data: Vec<u8>,
    complete: bool,
    problem: Option<String>,
}

impl Contents {
    fn none(problem: Option<&str>) -> Self {
        Contents {
            data: Vec::new(),
            complete: false,
            problem: problem.map(String::from),
        }
    }
}

/// Reads at most `limit` bytes of an entry, taking them from the container's `budget`. Data
/// before a read error is kept: the readable part of a damaged entry can still be searched.
fn read_limited(r: &mut dyn Read, limit: u64, budget: &mut u64, ctl: Control<'_>) -> Contents {
    let mut out = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if (ctl.stop)() {
            return Contents::none(None);
        }
        match r.read(&mut buf) {
            Ok(0) => {
                return Contents {
                    data: out,
                    complete: true,
                    problem: None,
                };
            }
            Ok(n) => {
                if n as u64 > *budget {
                    *budget = 0;
                    return Contents::none(Some(TOO_MUCH));
                }
                *budget -= n as u64;
                if out.len() as u64 + n as u64 > limit {
                    return Contents::none(Some(TOO_LARGE));
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Contents {
                    complete: !out.is_empty(),
                    problem: Some(format!(
                        "the entry is damaged; only its first {} bytes could be read ({e})",
                        out.len()
                    )),
                    data: out,
                };
            }
        }
    }
}

/// Skips the rest of an entry. Returns false when the budget ran out or reading should stop.
fn skip_rest(r: &mut dyn Read, budget: &mut u64, ctl: Control<'_>) -> bool {
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if (ctl.stop)() {
            return false;
        }
        match r.read(&mut buf) {
            Ok(0) => return true,
            Ok(n) if n as u64 > *budget => {
                *budget = 0;
                return false;
            }
            Ok(n) => *budget -= n as u64,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // The archive reader reports the damage itself.
            Err(_) => return true,
        }
    }
}

fn clean_inner(name: &str) -> String {
    name.replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_string()
}

fn last_part(inner: &str) -> String {
    inner.rsplit('/').next().unwrap_or(inner).to_string()
}

/// An entry's modification time: the exact time many programs add, otherwise the ZIP format's
/// own local date and time.
fn zip_modified<R: Read>(file: &zip::read::ZipFile<'_, R>) -> Option<SystemTime> {
    let exact = file.extra_data_fields().find_map(|f| match f {
        zip::ExtraField::ExtendedTimestamp(t) => t.mod_time(),
        _ => None,
    });
    if let Some(secs) = exact {
        return Some(UNIX_EPOCH + Duration::from_secs(u64::from(secs)));
    }
    let d = file.last_modified()?;
    civil_to_system(
        i16::try_from(d.year()).ok()?,
        i8::try_from(d.month()).ok()?,
        i8::try_from(d.day()).ok()?,
        i8::try_from(d.hour()).ok()?,
        i8::try_from(d.minute()).ok()?,
        i8::try_from(d.second()).ok()?,
    )
}

pub fn zip(
    bytes: &[u8],
    opts: &Options,
    ctl: Control<'_>,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("not a valid ZIP archive: {e}"))?;
    let mut budget = opts.max_total_bytes;
    let mut unreadable = 0;
    for i in 0..archive.len() {
        if (ctl.stop)() {
            return Ok(());
        }
        // The entry's description first: it is readable even when its contents are not.
        let (inner, modified, is_dir, size, encrypted) = {
            let Ok(file) = archive.by_index_raw(i) else {
                unreadable += 1;
                continue;
            };
            let Ok(raw_name) = file.name() else {
                unreadable += 1;
                continue;
            };
            (
                clean_inner(&raw_name),
                zip_modified(&file),
                file.is_dir(),
                file.size(),
                file.encrypted(),
            )
        };
        if inner.is_empty() {
            continue;
        }
        let contents = if is_dir || !(ctl.need)(&inner) {
            Contents::none(None)
        } else if encrypted {
            Contents::none(Some(ENCRYPTED))
        } else if size > opts.max_entry_bytes {
            Contents::none(Some(TOO_LARGE))
        } else if budget == 0 {
            Contents::none(Some(TOO_MUCH))
        } else {
            match archive.by_index(i) {
                Ok(mut file) => read_limited(&mut file, opts.max_entry_bytes, &mut budget, ctl),
                Err(e) => Contents::none(Some(&format!("the entry cannot be read ({e})"))),
            }
        };
        let item = Item {
            name: last_part(&inner),
            inner,
            size,
            modified,
            is_dir,
            data: contents.data,
            complete: contents.complete,
            problem: contents.problem,
            message: false,
        };
        if !visit(item) {
            return Ok(());
        }
    }
    if unreadable > 0 {
        return Err(format!(
            "{unreadable} entries of this archive cannot be read"
        ));
    }
    Ok(())
}

pub fn tar(
    source: &mut dyn Read,
    opts: &Options,
    ctl: Control<'_>,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    /// Counts what is unpacked, and ends with an error at the limit or when asked to stop.
    struct Guard<'a> {
        inner: &'a mut dyn Read,
        left: u64,
        stop: &'a dyn Fn() -> bool,
    }
    impl Read for Guard<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if (self.stop)() {
                return Err(std::io::Error::other("stopped"));
            }
            let n = self.inner.read(buf)?;
            self.left = self
                .left
                .checked_sub(n as u64)
                .ok_or_else(|| std::io::Error::other(TOO_MUCH))?;
            Ok(n)
        }
    }
    let mut archive = tar::Archive::new(Guard {
        inner: source,
        left: opts.max_total_bytes,
        stop: ctl.stop,
    });
    let entries = archive
        .entries()
        .map_err(|e| format!("not a valid TAR archive: {e}"))?;
    for (count, entry) in entries.enumerate() {
        if (ctl.stop)() {
            return Ok(());
        }
        let mut entry = entry.map_err(|e| {
            if count == 0 {
                format!("not a readable TAR archive: {e}")
            } else {
                format!("the archive is damaged or cut short after {count} entries: {e}")
            }
        })?;
        let Ok(path) = entry.path() else { continue };
        let inner = clean_inner(&path.to_string_lossy());
        if inner.is_empty() {
            continue;
        }
        let header = entry.header();
        let is_dir = header.entry_type().is_dir();
        let regular = header.entry_type().is_file();
        if !is_dir && !regular {
            continue;
        }
        let size = entry.size();
        let modified = header
            .mtime()
            .ok()
            .and_then(|s| UNIX_EPOCH.checked_add(Duration::from_secs(s)));
        let contents = if is_dir || !(ctl.need)(&inner) {
            Contents::none(None)
        } else if size > opts.max_entry_bytes {
            Contents::none(Some(TOO_LARGE))
        } else {
            // The guard above limits the total.
            read_limited(&mut entry, opts.max_entry_bytes, &mut u64::MAX.clone(), ctl)
        };
        let cut_short = contents.complete && (contents.data.len() as u64) < size;
        let item = Item {
            name: last_part(&inner),
            inner,
            size,
            modified,
            is_dir,
            complete: contents.complete,
            problem: contents.problem.or_else(|| {
                cut_short.then(|| {
                    format!(
                        "the archive ends inside this entry; only its first {} bytes could be read",
                        contents.data.len()
                    )
                })
            }),
            data: contents.data,
            message: false,
        };
        if !visit(item) {
            return Ok(());
        }
    }
    Ok(())
}

pub fn seven_zip(
    bytes: &[u8],
    opts: &Options,
    ctl: Control<'_>,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    use sevenz_rust2::EntryDecision;
    let mut reader =
        sevenz_rust2::ArchiveReader::new(Cursor::new(bytes), sevenz_rust2::Password::empty())
            .map_err(|e| format!("not a readable 7z archive: {e}"))?;
    let mut budget = opts.max_total_bytes;
    let mut stopped_early = false;
    reader
        .for_each_entries_with_decision(|entry, data| {
            let inner = clean_inner(entry.name());
            let is_dir = entry.is_directory();
            let contents =
                if inner.is_empty() || is_dir || !entry.has_stream() || !(ctl.need)(&inner) {
                    Contents {
                        data: Vec::new(),
                        // A file without a stream is an empty file.
                        complete: !is_dir && !entry.has_stream(),
                        problem: None,
                    }
                } else if entry.size() > opts.max_entry_bytes {
                    Contents::none(Some(TOO_LARGE))
                } else {
                    read_limited(data, opts.max_entry_bytes, &mut budget, ctl)
                };
            if !inner.is_empty() {
                let nt: u64 = entry.last_modified_date().into();
                let modified = nt
                    .checked_sub(116_444_736_000_000_000)
                    .map(|t| UNIX_EPOCH + Duration::from_nanos(t.saturating_mul(100)));
                let item = Item {
                    name: last_part(&inner),
                    inner,
                    size: entry.size(),
                    modified,
                    is_dir,
                    data: contents.data,
                    complete: contents.complete,
                    problem: contents.problem,
                    message: false,
                };
                if !visit(item) {
                    return Ok(EntryDecision::Stop);
                }
            }
            // Skip what was not read, so the next entry of a solid block starts at its place.
            if skip_rest(data, &mut budget, ctl) {
                Ok(EntryDecision::Continue)
            } else if (ctl.stop)() {
                Ok(EntryDecision::Stop)
            } else {
                stopped_early = true;
                Ok(EntryDecision::Stop)
            }
        })
        .map_err(|e| {
            let e = e.to_string();
            if e.to_ascii_lowercase().contains("password") {
                "the archive is encrypted".to_string()
            } else {
                format!("cannot read 7z archive: {e}")
            }
        })?;
    if stopped_early {
        return Err(format!("not read completely: {TOO_MUCH}"));
    }
    Ok(())
}

/// Memory the XZ decoder may use for its dictionary, in KiB.
const XZ_MEMORY_KIB: u32 = 512 * 1024;

/// A reader that unpacks a `.gz`, `.bz2` or `.xz` stream as it is read.
pub fn unpacker(kind: Kind, bytes: &[u8]) -> Result<Box<dyn Read + '_>, String> {
    Ok(match kind {
        Kind::Gz | Kind::TarGz => Box::new(flate2::read::MultiGzDecoder::new(bytes)),
        Kind::Bz2 | Kind::TarBz2 => Box::new(bzip2::read::MultiBzDecoder::new(bytes)),
        Kind::Xz | Kind::TarXz => Box::new(lzma_rust2::XzReader::new_mem_limit(
            bytes,
            true,
            XZ_MEMORY_KIB,
        )),
        _ => return Err("not a compressed stream".into()),
    })
}

/// A single compressed file: one item named after the file without its compression suffix.
pub fn single(
    kind: Kind,
    bytes: &[u8],
    path: Option<&Path>,
    opts: &Options,
    ctl: Control<'_>,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let mut source = unpacker(kind, bytes)?;
    let mut budget = opts.max_total_bytes;
    let contents = read_limited(&mut *source, opts.max_entry_bytes, &mut budget, ctl);
    if (ctl.stop)() {
        return Ok(());
    }
    if contents.data.is_empty()
        && !contents.complete
        && let Some(p) = &contents.problem
        && p != TOO_LARGE
        && p != TOO_MUCH
    {
        return Err("cannot decompress this file".into());
    }
    let name = path
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "contents".into());
    let item = Item {
        inner: name.clone(),
        name,
        size: contents.data.len() as u64,
        modified: None::<SystemTime>,
        is_dir: false,
        complete: contents.complete,
        problem: contents.problem,
        message: false,
        data: contents.data,
    };
    visit(item);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn collect(kind: Kind, bytes: &[u8]) -> Vec<Item> {
        let mut items = Vec::new();
        crate::for_each(
            kind,
            bytes,
            Some(Path::new("/x/notes.txt.gz")),
            &Options::default(),
            Control::default(),
            &mut |i| {
                items.push(i);
                true
            },
        )
        .unwrap();
        items
    }

    #[test]
    fn zip_entries() {
        let mut out = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut out);
            let o = zip::write::SimpleFileOptions::default();
            w.add_directory("docs/", o).unwrap();
            w.start_file("docs/a.txt", o).unwrap();
            w.write_all(b"alpha").unwrap();
            w.finish().unwrap();
        }
        let items = collect(Kind::Zip, out.get_ref());
        assert_eq!(items.len(), 2);
        assert!(items[0].is_dir && items[0].inner == "docs");
        assert_eq!(items[1].inner, "docs/a.txt");
        assert_eq!(items[1].name, "a.txt");
        assert_eq!(items[1].data, b"alpha");
    }

    #[test]
    fn limits_and_damage() {
        let opts = Options {
            max_entry_bytes: 1000,
            ..Options::default()
        };
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&vec![b'a'; 1000]).unwrap();
        let exact = gz.finish().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&vec![b'a'; 1001]).unwrap();
        let over = gz.finish().unwrap();
        let one = |bytes: &[u8]| {
            let mut out = None;
            single(Kind::Gz, bytes, None, &opts, Control::default(), &mut |i| {
                out = Some(i);
                true
            })
            .unwrap();
            out.unwrap()
        };
        assert!(one(&exact).complete);
        assert!(!one(&over).complete);
        assert_eq!(one(&over).problem.as_deref(), Some(TOO_LARGE));
    }

    #[test]
    fn tar_gz_and_single_gz() {
        let mut tar_bytes = Vec::new();
        {
            let mut b = tar::Builder::new(&mut tar_bytes);
            let mut h = tar::Header::new_gnu();
            h.set_size(5);
            h.set_mode(0o644);
            h.set_mtime(1_700_000_000);
            h.set_cksum();
            b.append_data(&mut h, "dir/b.txt", &b"bravo"[..]).unwrap();
            b.finish().unwrap();
        }
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar_bytes).unwrap();
        let tgz = gz.finish().unwrap();
        let items = collect(Kind::TarGz, &tgz);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].inner, "dir/b.txt");
        assert_eq!(items[0].data, b"bravo");
        assert_eq!(
            items[0].modified,
            Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        );

        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(b"plain text").unwrap();
        let single = collect(Kind::Gz, &gz.finish().unwrap());
        assert_eq!(single[0].name, "notes.txt");
        assert_eq!(single[0].data, b"plain text");
    }
}
