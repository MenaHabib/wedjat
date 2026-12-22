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

pub(crate) fn container_options(opts: &ContainerOptions) -> wedjat_container::Options {
    wedjat_container::Options {
        attachments: opts.attachments,
        prefix_attachment_names: opts.prefix_attachment_names,
        body_items: opts.body_items,
        strip_html: opts.strip_html,
        max_entry_bytes: opts.max_entry_bytes,
        ..wedjat_container::Options::default()
    }
}

/// Whether containers of this kind are opened with these settings.
pub fn opens(opts: &ContainerOptions, kind: wedjat_container::Kind) -> bool {
    opts.max_depth > 0
        && (if kind.is_mail() {
            opts.mail
        } else {
            opts.archives
        })
        && !opts
            .disabled
            .iter()
            .any(|d| d.eq_ignore_ascii_case(kind.id()))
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
    let mut result = Err("the entry was not read".to_string());
    read_virtual_many(&[source], opts, &|| false, &mut |_, r| result = r);
    result
}

/// Reads several entries of containers. Each container file is read only once, however many
/// of its entries are wanted. `visit` receives each entry's position in `sources`; the order
/// is that of the containers, not of `sources`. Stops early when `stop` returns true.
pub fn read_virtual_many(
    sources: &[&VirtualSource],
    opts: &ContainerOptions,
    stop: &dyn Fn() -> bool,
    visit: &mut dyn FnMut(usize, Result<VirtualItem, String>),
) {
    let mut groups: Vec<(&Path, Vec<usize>)> = Vec::new();
    let mut group_of = std::collections::HashMap::new();
    for (i, s) in sources.iter().enumerate() {
        let g = *group_of.entry(s.container.as_path()).or_insert_with(|| {
            groups.push((s.container.as_path(), Vec::new()));
            groups.len() - 1
        });
        groups[g].1.push(i);
    }
    let options = container_options(opts);
    for (container, ids) in groups {
        if stop() {
            return;
        }
        if let Some(device) = container.to_string_lossy().strip_prefix("mtp:") {
            for i in ids {
                if stop() {
                    return;
                }
                visit(i, read_device_item(device, &sources[i].chain, opts));
            }
            continue;
        }
        if let Err(e) = crate::policy::check(container) {
            ids.iter().for_each(|&i| visit(i, Err(e.clone())));
            continue;
        }
        let chains: Vec<&[String]> = ids.iter().map(|&i| sources[i].chain.as_slice()).collect();
        let r = wedjat_container::find_many(container, &chains, &options, stop, &mut |n, item| {
            visit(ids[n], item.and_then(virtual_item));
        });
        if let Err(e) = r {
            ids.iter().for_each(|&i| visit(i, Err(e.clone())));
        }
    }
}

/// A file on a portable device: the chain is [object id, file name].
fn read_device_item(
    device: &str,
    chain: &[String],
    opts: &ContainerOptions,
) -> Result<VirtualItem, String> {
    let id = chain.first().ok_or("missing device item")?;
    let name = chain.get(1).map_or("item", String::as_str);
    let data = wedjat_mtp::read(device, id, opts.max_entry_bytes)?;
    Ok(VirtualItem {
        file_name: safe_file_name(name),
        data,
        message: false,
    })
}

fn virtual_item(item: wedjat_container::Item) -> Result<VirtualItem, String> {
    if item.is_dir {
        return Err("this entry is a folder".into());
    }
    // A copy must be the whole entry; the readable part of a damaged one isn't.
    if let Some(p) = item.problem {
        return Err(p);
    }
    if !item.complete {
        return Err("the entry could not be read".into());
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
        if let Some(reader) = docs.reader_for(Path::new(&item.file_name)) {
            return docs
                .read_bytes(reader, &item.data, Path::new(&item.file_name))
                .map(|t| (t, reader.label()));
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
    write_new(folder, &item.file_name, &item.data)
}

/// Writes a new file, never replacing one: a number is added while the name is taken.
fn write_new(folder: &Path, name: &str, data: &[u8]) -> Result<PathBuf, String> {
    loop {
        let target = unique_path(folder, name);
        match std::fs::File::create_new(&target) {
            Ok(mut f) => {
                return std::io::Write::write_all(&mut f, data)
                    .map(|()| target.clone())
                    .map_err(|e| {
                        let _ = std::fs::remove_file(&target);
                        format!("{}: {e}", target.display())
                    });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", target.display())),
        }
    }
}

/// Writes an entry of a container to a private temporary folder, for opening it with another
/// program. The copy is read-only, so that changes are not lost by saving them to it.
pub fn extract_virtual_temp(
    source: &VirtualSource,
    containers: &ContainerOptions,
) -> Result<PathBuf, String> {
    let item = read_virtual(source, containers)?;
    let folder = tempfile::Builder::new()
        .prefix("item-")
        .tempdir_in(crate::paths::private_temp_dir()?)
        .map_err(|e| format!("cannot create a temporary folder: {e}"))?
        .keep();
    let target = write_new(&folder, &item.file_name, &item.data)?;
    if let Ok(m) = std::fs::metadata(&target) {
        let mut p = m.permissions();
        p.set_readonly(true);
        let _ = std::fs::set_permissions(&target, p);
    }
    Ok(target)
}

/// An entry of a container with its text, for indexing.
#[derive(Debug, Clone)]
pub struct EntryText {
    pub source: VirtualSource,
    /// Display path: the container path followed by the entry's path inside it.
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
    pub is_dir: bool,
    /// The entry's text (`None` for folders, binary data and entries that could not be read).
    pub text: Option<String>,
    /// Whether the entry holds binary data (no text by nature, not by failure).
    pub binary: bool,
    /// Why the text is missing or incomplete, when something was wrong.
    pub problem: Option<String>,
}

/// Visits every entry of a container file (and of containers nested in it, up to the
/// configured depth) with its text. Each container is read once.
pub fn for_each_entry(
    container: &Path,
    containers: &ContainerOptions,
    documents: &DocumentOptions,
    stop: &dyn Fn() -> bool,
    visit: &mut dyn FnMut(EntryText),
) -> Result<(), String> {
    use wedjat_container::Kind;
    let kind = Kind::for_path(container).ok_or("not a container")?;
    let bytes = if kind == Kind::Pst {
        Vec::new()
    } else {
        let len = std::fs::metadata(container).map_or(0, |m| m.len());
        if len > containers.max_container_bytes {
            return Err(format!(
                "larger than the limit of {} MB, so its contents were not read",
                containers.max_container_bytes / (1024 * 1024)
            ));
        }
        std::fs::read(container).map_err(|e| format!("{}: {e}", container.display()))?
    };
    let docs = Documents::new_for_display(documents);
    let opts = container_options(containers);
    let mut errors = Vec::new();
    expand_entries(
        kind,
        &bytes,
        Some(container),
        container,
        &[],
        container,
        1,
        containers,
        &opts,
        &docs,
        stop,
        visit,
        &mut errors,
    );
    match errors.into_iter().next() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_entries(
    kind: wedjat_container::Kind,
    bytes: &[u8],
    disk: Option<&Path>,
    outer: &Path,
    chain: &[String],
    base: &Path,
    level: usize,
    settings: &ContainerOptions,
    opts: &wedjat_container::Options,
    docs: &Documents,
    stop: &dyn Fn() -> bool,
    visit: &mut dyn FnMut(EntryText),
    errors: &mut Vec<String>,
) {
    let ctl = wedjat_container::Control {
        stop,
        ..wedjat_container::Control::default()
    };
    let r = wedjat_container::for_each(kind, bytes, disk, opts, ctl, &mut |item| {
        let mut path = base.to_path_buf();
        for seg in item.inner.split('/') {
            if !(seg.is_empty() || seg == "." || seg == "..") {
                path.push(seg);
            }
        }
        let mut item_chain = chain.to_vec();
        item_chain.push(item.inner.clone());
        let file_name = item
            .inner
            .rsplit('/')
            .find(|s| !s.is_empty())
            .unwrap_or(&item.name)
            .to_string();
        if !item.is_dir
            && !item.message
            && item.complete
            && level < settings.max_depth
            && let Some(nested) = wedjat_container::Kind::for_name(&file_name)
                .filter(|k| *k != wedjat_container::Kind::Pst && opens(settings, *k))
        {
            expand_entries(
                nested,
                &item.data,
                None,
                outer,
                &item_chain,
                &path,
                level + 1,
                settings,
                opts,
                docs,
                stop,
                visit,
                errors,
            );
        }
        let mut problem = item.problem;
        let mut binary = false;
        let text = if item.is_dir || !item.complete {
            None
        } else if item.message {
            Some(decode(&item.data, false).text.into_owned())
        } else if let Some(reader) = docs.reader_for(Path::new(&file_name)) {
            match docs.read_bytes(reader, &item.data, Path::new(&file_name)) {
                Ok(t) => Some(t),
                Err(e) => {
                    problem.get_or_insert(e);
                    None
                }
            }
        } else if wedjat_match::encoding::is_binary(&item.data) {
            binary = true;
            None
        } else {
            Some(decode(&item.data, false).text.into_owned())
        };
        visit(EntryText {
            source: VirtualSource {
                container: outer.to_path_buf(),
                chain: item_chain,
            },
            path,
            name: item.name,
            size: item.size,
            modified: item.modified,
            is_dir: item.is_dir,
            text,
            binary,
            problem,
        });
        true
    });
    if let Err(e) = r {
        errors.push(format!("{}: {e}", base.display()));
    }
}

fn unique_path(folder: &Path, name: &str) -> PathBuf {
    let taken = |p: &Path| std::fs::symlink_metadata(p).is_ok();
    let first = folder.join(name);
    if !taken(&first) {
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
        .find(|c| !taken(c))
        .unwrap_or(first)
}

/// A name that is safe to create on every supported system.
pub fn safe_file_name(name: &str) -> String {
    const MAX_BYTES: usize = 200;
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let mut out = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if out.len() > MAX_BYTES {
        // Shorten the name, not its extension.
        let ext = Path::new(&out)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .filter(|e| e.len() <= 20)
            .unwrap_or_default();
        let mut end = MAX_BYTES - ext.len();
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out = format!("{}{ext}", out[..end].trim_end());
    }
    if out.is_empty() {
        return "item".into();
    }
    // Windows gives these names a special meaning, whatever their extension.
    let stem = out.split('.').next().unwrap_or("").trim().to_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| {
            n.chars().count() == 1 && n.chars().all(|c| "123456789¹²³".contains(c))
        })
    };
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || numbered("COM")
        || numbered("LPT")
    {
        out.insert(0, '_');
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
        assert_eq!(safe_file_name("con.txt"), "_con.txt");
        assert_eq!(safe_file_name("COM1"), "_COM1");
        assert_eq!(safe_file_name("common.txt"), "common.txt");
        let long = safe_file_name(&format!("{}.pdf", "é".repeat(300)));
        assert!(long.len() <= 200 && long.ends_with(".pdf"));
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
