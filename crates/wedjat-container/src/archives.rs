// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Archive readers.

use crate::{Item, Kind, Options, civil_to_system};
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Reads at most `limit` bytes; `complete` is false when the source was longer.
fn read_limited(r: &mut dyn Read, limit: u64) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let _ = r.take(limit.saturating_add(1)).read_to_end(&mut out);
    if out.len() as u64 > limit {
        out.truncate(limit as usize);
        (out, false)
    } else {
        (out, true)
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

pub fn zip(
    bytes: &[u8],
    opts: &Options,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("not a valid ZIP archive: {e}"))?;
    for i in 0..archive.len() {
        let Ok(mut file) = archive.by_index(i) else {
            continue;
        };
        let Ok(raw_name) = file.name() else { continue };
        let inner = clean_inner(&raw_name);
        if inner.is_empty() {
            continue;
        }
        let modified = file.last_modified().and_then(|d| {
            civil_to_system(
                i64::from(d.year()),
                u32::from(d.month()),
                u32::from(d.day()),
                u32::from(d.hour()),
                u32::from(d.minute()),
                u32::from(d.second()),
            )
        });
        let is_dir = file.is_dir();
        let size = file.size();
        let (data, complete) = if is_dir || file.encrypted() {
            (Vec::new(), false)
        } else {
            read_limited(&mut file, opts.max_entry_bytes)
        };
        let item = Item {
            name: last_part(&inner),
            inner,
            size,
            modified,
            is_dir,
            data,
            complete: complete && !is_dir,
            message: false,
        };
        if !visit(item) {
            break;
        }
    }
    Ok(())
}

pub fn tar(
    bytes: &[u8],
    opts: &Options,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let mut archive = tar::Archive::new(Cursor::new(bytes));
    let entries = archive
        .entries()
        .map_err(|e| format!("not a valid TAR archive: {e}"))?;
    for entry in entries {
        let Ok(mut entry) = entry else { break };
        let Ok(path) = entry.path() else { continue };
        let inner = clean_inner(&path.to_string_lossy());
        if inner.is_empty() {
            continue;
        }
        let header = entry.header();
        let is_dir = header.entry_type().is_dir();
        let regular = header.entry_type().is_file();
        let size = header.size().unwrap_or(0);
        let modified = header
            .mtime()
            .ok()
            .map(|s| UNIX_EPOCH + Duration::from_secs(s));
        let (data, complete) = if regular {
            read_limited(&mut entry, opts.max_entry_bytes)
        } else {
            (Vec::new(), false)
        };
        if !is_dir && !regular {
            continue;
        }
        let item = Item {
            name: last_part(&inner),
            inner,
            size,
            modified,
            is_dir,
            data,
            complete,
            message: false,
        };
        if !visit(item) {
            break;
        }
    }
    Ok(())
}

pub fn seven_zip(
    bytes: &[u8],
    opts: &Options,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let mut reader =
        sevenz_rust2::ArchiveReader::new(Cursor::new(bytes), sevenz_rust2::Password::empty())
            .map_err(|e| format!("not a readable 7z archive: {e}"))?;
    let max = opts.max_entry_bytes;
    reader
        .for_each_entries(|entry, data| {
            let inner = clean_inner(entry.name());
            if inner.is_empty() {
                return Ok(true);
            }
            let is_dir = entry.is_directory();
            let (bytes, complete) = if is_dir || !entry.has_stream() {
                (Vec::new(), false)
            } else {
                read_limited(data, max)
            };
            // Drain what was not read, so the next entry starts at the right place.
            let _ = std::io::copy(data, &mut std::io::sink());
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
                data: bytes,
                complete: complete && !is_dir,
                message: false,
            };
            Ok(visit(item))
        })
        .map_err(|e| format!("cannot read 7z archive: {e}"))
}

/// Decompresses a single-stream `.gz`, `.bz2` or `.xz` file (also used for compressed TARs).
pub fn decompress(kind: Kind, bytes: &[u8], limit: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    match kind {
        Kind::Gz | Kind::TarGz => {
            let mut d = flate2::read::MultiGzDecoder::new(bytes);
            let (v, _) = read_limited(&mut d, limit);
            out = v;
        }
        Kind::Bz2 | Kind::TarBz2 => {
            let mut d = bzip2::read::MultiBzDecoder::new(bytes);
            let (v, _) = read_limited(&mut d, limit);
            out = v;
        }
        Kind::Xz | Kind::TarXz => {
            lzma_rs::xz_decompress(&mut std::io::BufReader::new(bytes), &mut out)
                .map_err(|e| format!("cannot decompress XZ data: {e}"))?;
            out.truncate(limit as usize);
        }
        _ => return Err("not a compressed stream".into()),
    }
    if out.is_empty() && !bytes.is_empty() {
        return Err("cannot decompress this file".into());
    }
    Ok(out)
}

/// A single compressed file: one item named after the file without its compression suffix.
pub fn single(
    kind: Kind,
    bytes: &[u8],
    path: Option<&Path>,
    opts: &Options,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let data = decompress(kind, bytes, opts.max_entry_bytes)?;
    let name = path
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "contents".into());
    let item = Item {
        inner: name.clone(),
        name,
        size: data.len() as u64,
        modified: None::<SystemTime>,
        is_dir: false,
        complete: (data.len() as u64) < opts.max_entry_bytes,
        message: false,
        data,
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
