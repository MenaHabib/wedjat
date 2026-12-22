// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Containers that Wedjat browses like folders: archives (ZIP/JAR, 7z, TAR, GZ, BZ2, XZ and
//! the compressed TAR variants) and mailboxes (EML, MBOX, MSG, PST).
//!
//! Each container yields [`Item`]s with a path inside the container (`/`-separated). Email
//! messages become items named after their subject whose content is the headers and body;
//! attachments become child items of their message.

mod archives;
mod mail;

use std::path::Path;
use std::time::SystemTime;

/// A container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Zip,
    SevenZip,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    Gz,
    Bz2,
    Xz,
    Eml,
    Mbox,
    Msg,
    Pst,
}

impl Kind {
    pub const ALL: [Kind; 13] = [
        Kind::Zip,
        Kind::SevenZip,
        Kind::Tar,
        Kind::TarGz,
        Kind::TarBz2,
        Kind::TarXz,
        Kind::Gz,
        Kind::Bz2,
        Kind::Xz,
        Kind::Eml,
        Kind::Mbox,
        Kind::Msg,
        Kind::Pst,
    ];

    /// Setting identifier. The TAR variants share the identifier of their compression.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Zip => "zip",
            Kind::SevenZip => "7z",
            Kind::Tar => "tar",
            Kind::TarGz | Kind::Gz => "gz",
            Kind::TarBz2 | Kind::Bz2 => "bz2",
            Kind::TarXz | Kind::Xz => "xz",
            Kind::Eml => "eml",
            Kind::Mbox => "mbox",
            Kind::Msg => "msg",
            Kind::Pst => "pst",
        }
    }

    pub fn is_mail(self) -> bool {
        matches!(self, Kind::Eml | Kind::Mbox | Kind::Msg | Kind::Pst)
    }

    /// Identifiers of all archive kinds and all mail kinds, for settings screens.
    pub const ARCHIVE_IDS: [&'static str; 6] = ["zip", "7z", "tar", "gz", "bz2", "xz"];
    pub const MAIL_IDS: [&'static str; 4] = ["eml", "mbox", "msg", "pst"];

    /// The container kind of a file name, if any.
    pub fn for_name(name: &str) -> Option<Kind> {
        let lower = name.to_ascii_lowercase();
        let ends = |s: &str| lower.ends_with(s);
        Some(if ends(".tar.gz") || ends(".tgz") {
            Kind::TarGz
        } else if ends(".tar.bz2") || ends(".tbz2") || ends(".tbz") {
            Kind::TarBz2
        } else if ends(".tar.xz") || ends(".txz") {
            Kind::TarXz
        } else {
            match Path::new(&lower).extension()?.to_str()? {
                "zip" | "jar" | "war" | "ear" | "apk" | "xpi" | "nupkg" | "vsix" => Kind::Zip,
                "7z" => Kind::SevenZip,
                "tar" => Kind::Tar,
                "gz" => Kind::Gz,
                "bz2" => Kind::Bz2,
                "xz" => Kind::Xz,
                "eml" => Kind::Eml,
                "mbox" | "mbx" => Kind::Mbox,
                "msg" => Kind::Msg,
                "pst" | "ost" => Kind::Pst,
                _ => return None,
            }
        })
    }

    /// The container kind of a file on disk. Besides extensions, a file without extension next
    /// to a `NAME.msf` summary file (as mail clients keep for their mailboxes) is an MBOX.
    pub fn for_path(path: &Path) -> Option<Kind> {
        let name = path.file_name()?.to_string_lossy();
        if let Some(k) = Kind::for_name(&name) {
            return Some(k);
        }
        if path.extension().is_none() {
            let mut summary = path.as_os_str().to_owned();
            summary.push(".msf");
            if Path::new(&summary).is_file() {
                return Some(Kind::Mbox);
            }
        }
        None
    }
}

/// How mail is turned into items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Report attachments as child items of their message.
    pub attachments: bool,
    /// Prefix attachment names with the message subject, so both can be matched at once.
    pub prefix_attachment_names: bool,
    /// Add a separate `.txt` child item holding each message's body text.
    pub body_items: bool,
    /// Turn HTML message bodies into plain text.
    pub strip_html: bool,
    /// Entries larger than this are listed but their contents are not read.
    pub max_entry_bytes: u64,
    /// Most bytes unpacked from one container altogether; entries after that are listed but not
    /// read. Stops small files that unpack to enormous ones.
    pub max_total_bytes: u64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            attachments: true,
            prefix_attachment_names: false,
            body_items: false,
            strip_html: true,
            max_entry_bytes: 256 * 1024 * 1024,
            max_total_bytes: 16 * 1024 * 1024 * 1024,
        }
    }
}

/// How the caller steers reading a container.
#[derive(Clone, Copy)]
pub struct Control<'a> {
    /// Whether an entry's contents are wanted, from its path inside the container. Entries that
    /// are not wanted are listed without being unpacked.
    pub need: &'a dyn Fn(&str) -> bool,
    /// Whether to stop as soon as possible.
    pub stop: &'a dyn Fn() -> bool,
}

impl Default for Control<'_> {
    fn default() -> Self {
        Control {
            need: &|_| true,
            stop: &|| false,
        }
    }
}

/// One entry of a container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Path inside the container, `/`-separated.
    pub inner: String,
    /// Display name (the last part of `inner`, or a message subject).
    pub name: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub is_dir: bool,
    /// Contents (empty for folders and for entries over the size limit).
    pub data: Vec<u8>,
    /// Whether `data` can be searched: the full contents, or (with `problem` set) as much of a
    /// damaged entry as could be read.
    pub complete: bool,
    /// Why the contents are missing or cut short, when something was wrong.
    pub problem: Option<String>,
    /// Whether this is a mail message (headers and body as plain text) rather than a file.
    pub message: bool,
}

/// Calls `visit` for every item of a container. `path` is the container file on disk (needed
/// for PST stores, which are read from disk; `None` for containers nested in other containers).
/// `visit` returns `false` to stop early.
pub fn for_each(
    kind: Kind,
    bytes: &[u8],
    path: Option<&Path>,
    opts: &Options,
    ctl: Control<'_>,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let run = || match kind {
        Kind::Zip => archives::zip(bytes, opts, ctl, visit),
        Kind::SevenZip => archives::seven_zip(bytes, opts, ctl, visit),
        Kind::Tar => archives::tar(&mut { bytes }, opts, ctl, visit),
        Kind::TarGz | Kind::TarBz2 | Kind::TarXz => {
            archives::tar(&mut *archives::unpacker(kind, bytes)?, opts, ctl, visit)
        }
        Kind::Gz | Kind::Bz2 | Kind::Xz => archives::single(kind, bytes, path, opts, ctl, visit),
        Kind::Eml => mail::eml(bytes, opts, visit),
        Kind::Mbox => mail::mbox(bytes, opts, ctl.stop, visit),
        Kind::Msg => mail::msg(bytes, opts, visit),
        Kind::Pst => match path {
            Some(p) => mail::pst(p, opts, visit),
            None => Err("PST stores inside other containers are not read".into()),
        },
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(r) => r,
        Err(_) => Err(format!("the {} reader failed on this file", kind.id())),
    }
}

/// Finds one item by following `chain`: the item path inside the outer container, then inside
/// each nested container. Used to open or view an item found by a search.
pub fn find(path: &Path, chain: &[String], opts: &Options) -> Result<Item, String> {
    let mut found = Err("empty item path".to_string());
    find_many(path, &[chain], opts, &|| false, &mut |_, r| found = r)?;
    found
}

/// Finds several items of one container file, reading the file only once. `visit` receives each
/// chain's position in `chains` with its item (or why it was not found), in the order they are
/// met in the container.
pub fn find_many(
    path: &Path,
    chains: &[&[String]],
    opts: &Options,
    stop: &dyn Fn() -> bool,
    visit: &mut dyn FnMut(usize, Result<Item, String>),
) -> Result<(), String> {
    let kind = Kind::for_path(path).ok_or("not a container")?;
    let bytes = if kind == Kind::Pst {
        Vec::new()
    } else {
        std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?
    };
    let mut wanted: Vec<usize> = Vec::new();
    for (i, c) in chains.iter().enumerate() {
        if c.is_empty() {
            visit(i, Err("empty item path".into()));
        } else {
            wanted.push(i);
        }
    }
    let mut left: std::collections::HashSet<usize> = wanted.iter().copied().collect();
    let r = find_level(
        kind,
        &bytes,
        Some(path),
        chains,
        &wanted,
        0,
        opts,
        stop,
        &mut left,
        visit,
    );
    let mut missing: Vec<usize> = left.into_iter().collect();
    missing.sort_unstable();
    for i in missing {
        let name = chains[i].last().map_or("", String::as_str);
        visit(
            i,
            Err(match &r {
                Err(e) => e.clone(),
                Ok(()) => format!("'{name}' was not found in the container"),
            }),
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn find_level(
    kind: Kind,
    bytes: &[u8],
    disk: Option<&Path>,
    chains: &[&[String]],
    wanted: &[usize],
    level: usize,
    opts: &Options,
    stop: &dyn Fn() -> bool,
    left: &mut std::collections::HashSet<usize>,
    visit: &mut dyn FnMut(usize, Result<Item, String>),
) -> Result<(), String> {
    let mut by_name: std::collections::HashMap<&str, Vec<usize>> = std::collections::HashMap::new();
    for &i in wanted {
        by_name
            .entry(chains[i][level].as_str())
            .or_default()
            .push(i);
    }
    let names: std::collections::HashSet<&str> = by_name.keys().copied().collect();
    let ctl = Control {
        need: &|inner| names.contains(inner),
        stop,
    };
    let mut inner_error = None;
    for_each(kind, bytes, disk, opts, ctl, &mut |item| {
        // The first item of a name is the one a search reports first; later ones are skipped.
        let Some(ids) = by_name.remove(item.inner.as_str()) else {
            return !by_name.is_empty() && !stop();
        };
        let (here, deeper): (Vec<usize>, Vec<usize>) =
            ids.into_iter().partition(|&i| chains[i].len() == level + 1);
        if !deeper.is_empty() {
            let r = match Kind::for_name(&item.name) {
                Some(k) if k != Kind::Pst => find_level(
                    k,
                    &item.data,
                    None,
                    chains,
                    &deeper,
                    level + 1,
                    opts,
                    stop,
                    left,
                    visit,
                ),
                _ => Err("the nested item is not a container".into()),
            };
            if let Err(e) = r {
                inner_error.get_or_insert(e);
            }
        }
        for i in here {
            left.remove(&i);
            visit(i, Ok(item.clone()));
        }
        !by_name.is_empty() && !stop()
    })?;
    inner_error.map_or(Ok(()), Err)
}

/// Converts a DOS/ZIP date-time, which is local time without a zone, to a `SystemTime`.
pub(crate) fn civil_to_system(y: i16, mo: i8, d: i8, h: i8, mi: i8, s: i8) -> Option<SystemTime> {
    let dt = jiff::civil::DateTime::new(y, mo, d, h, mi, s.min(59), 0).ok()?;
    let zoned = dt.to_zoned_datetime(jiff::tz::TimeZone::system()).ok()?;
    SystemTime::try_from(zoned.timestamp()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(Kind::for_name("a.tar.gz"), Some(Kind::TarGz));
        assert_eq!(Kind::for_name("A.TGZ"), Some(Kind::TarGz));
        assert_eq!(Kind::for_name("lib.jar"), Some(Kind::Zip));
        assert_eq!(Kind::for_name("log.gz"), Some(Kind::Gz));
        assert_eq!(Kind::for_name("x.txt"), None);
        assert_eq!(Kind::TarXz.id(), "xz");
        assert!(Kind::Pst.is_mail());
    }

    #[test]
    fn mailbox_next_to_summary_file() {
        let dir = std::env::temp_dir().join(format!("wedjat-msf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("Inbox"),
            "From a@b Mon Jan 1 00:00:00 2024\n\nhi\n",
        )
        .unwrap();
        std::fs::write(dir.join("Inbox.msf"), "").unwrap();
        assert_eq!(Kind::for_path(&dir.join("Inbox")), Some(Kind::Mbox));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn civil_dates() {
        let t = civil_to_system(2024, 2, 29, 12, 0, 0).unwrap();
        let back = jiff::Timestamp::try_from(t)
            .unwrap()
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .datetime();
        assert_eq!(back, jiff::civil::date(2024, 2, 29).at(12, 0, 0, 0));
        assert!(civil_to_system(2024, 2, 30, 0, 0, 0).is_none());
    }
}
