// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Reading entries of archives and mail files found by a search: for viewing, opening with
//! another program, or saving a copy.

use crate::documents::Documents;
use crate::model::{ContainerOptions, DocumentOptions, VirtualSource};
use std::path::{Path, PathBuf};
use wedjat_match::encoding::decode;

fn container_options(opts: &ContainerOptions) -> wedjat_container::Options {
    wedjat_container::Options {
        attachments: opts.attachments,
        prefix_attachment_names: opts.prefix_attachment_names,
        body_items: opts.body_items,
        strip_html: opts.strip_html,
        max_entry_bytes: opts.max_entry_bytes,
    }
}

/// An entry of a container, read back from disk.
pub struct VirtualItem {
    /// The entry's own file name (for a mail message: its subject plus `.txt`).
    pub file_name: String,
    pub data: Vec<u8>,
    pub message: bool,
}

/// Reads one entry of a container again, following its chain of nested containers.
pub fn read_virtual(
    source: &VirtualSource,
    opts: &ContainerOptions,
) -> Result<VirtualItem, String> {
    let item = wedjat_container::find(&source.container, &source.chain, &container_options(opts))?;
    if item.is_dir {
        return Err("this entry is a folder".into());
    }
    if !item.complete {
        return Err("the entry is larger than the size limit for container entries".into());
    }
    let mut file_name = item
        .inner
        .rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or(&item.name)
        .to_string();
    if item.message {
        file_name.push_str(".txt");
    }
    Ok(VirtualItem {
        file_name: safe_file_name(&file_name),
        data: item.data,
        message: item.message,
    })
}

/// Reads an entry of a container as text for display. Returns the text and a short
/// description of how it was read.
pub fn read_virtual_document(
    source: &VirtualSource,
    documents: &DocumentOptions,
    containers: &ContainerOptions,
) -> Result<(String, String), String> {
    let item = read_virtual(source, containers)?;
    if !item.message {
        let docs = Documents::new_for_display(documents);
        if let Some(format) = docs.format_for(Path::new(&item.file_name)) {
            return docs
                .text_from_bytes(format, &item.data, Path::new(&item.file_name))
                .map(|t| (t, format.label().to_string()));
        }
    }
    let decoded = decode(&item.data, false);
    Ok((decoded.text.into_owned(), decoded.encoding.to_string()))
}

/// Writes an entry of a container into `folder` under its own name (adding a number when a
/// file of that name exists) and returns the new file's path.
pub fn save_virtual(
    source: &VirtualSource,
    containers: &ContainerOptions,
    folder: &Path,
) -> Result<PathBuf, String> {
    let item = read_virtual(source, containers)?;
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let target = unique_path(folder, &item.file_name);
    std::fs::write(&target, &item.data).map_err(|e| format!("{}: {e}", target.display()))?;
    Ok(target)
}

/// Writes an entry of a container to a private temporary folder, for opening it with another
/// program.
pub fn extract_virtual_temp(
    source: &VirtualSource,
    containers: &ContainerOptions,
) -> Result<PathBuf, String> {
    let folder = std::env::temp_dir()
        .join("wedjat-open")
        .join(format!("{:016x}", stable_hash(source)));
    save_virtual(source, containers, &folder)
}

fn stable_hash(source: &VirtualSource) -> u64 {
    // FNV-1a over the container path and chain: the same entry always gets the same folder.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |s: &str| {
        for b in s.bytes().chain(std::iter::once(0)) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(&source.container.to_string_lossy());
    source.chain.iter().for_each(|c| feed(c));
    h
}

fn unique_path(folder: &Path, name: &str) -> PathBuf {
    let first = folder.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p
        .file_stem()
        .map_or_else(|| name.to_string(), |s| s.to_string_lossy().into_owned());
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| folder.join(format!("{stem} ({n}){ext}")))
        .find(|c| !c.exists())
        .unwrap_or(first)
}

/// A name that is safe to create on every supported system.
fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    let mut out: String = trimmed.chars().take(200).collect();
    if out.is_empty() || out == "." || out == ".." {
        out = "item".into();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_names_and_numbering() {
        assert_eq!(safe_file_name("a/b:c?.txt"), "a_b_c_.txt");
        assert_eq!(safe_file_name(".."), "item");
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.txt"), "1").unwrap();
        assert_eq!(
            unique_path(dir.path(), "x.txt"),
            dir.path().join("x (2).txt")
        );
    }

    #[test]
    fn reads_an_entry_of_a_zip() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("pack.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        w.start_file("docs/note.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"hello inside").unwrap();
        w.finish().unwrap();
        let source = VirtualSource {
            container: zip_path,
            chain: vec!["docs/note.txt".into()],
        };
        let opts = ContainerOptions::default();
        let (text, _) = read_virtual_document(&source, &DocumentOptions::default(), &opts).unwrap();
        assert_eq!(text, "hello inside");
        let saved = save_virtual(&source, &opts, &dir.path().join("out")).unwrap();
        assert_eq!(std::fs::read(saved).unwrap(), b"hello inside");
    }
}
