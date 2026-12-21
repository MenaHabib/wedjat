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
}

impl Default for Options {
    fn default() -> Self {
        Options {
            attachments: true,
            prefix_attachment_names: false,
            body_items: false,
            strip_html: true,
            max_entry_bytes: 256 * 1024 * 1024,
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
    /// Whether `data` holds the full contents.
    pub complete: bool,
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
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let run = || match kind {
        Kind::Zip => archives::zip(bytes, opts, visit),
        Kind::SevenZip => archives::seven_zip(bytes, opts, visit),
        Kind::Tar => archives::tar(bytes, opts, visit),
        Kind::TarGz | Kind::TarBz2 | Kind::TarXz => {
            let data = archives::decompress(kind, bytes, opts.max_entry_bytes.saturating_mul(4))?;
            archives::tar(&data, opts, visit)
        }
        Kind::Gz | Kind::Bz2 | Kind::Xz => archives::single(kind, bytes, path, opts, visit),
        Kind::Eml => mail::eml(bytes, opts, visit),
        Kind::Mbox => mail::mbox(bytes, opts, visit),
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
    let mut bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut kind = Kind::for_path(path).ok_or("not a container")?;
    let mut disk_path = Some(path.to_path_buf());
    let mut found: Option<Item> = None;
    for (level, inner) in chain.iter().enumerate() {
        let mut hit: Option<Item> = None;
        let wanted = inner.clone();
        for_each(kind, &bytes, disk_path.as_deref(), opts, &mut |item| {
            if item.inner == wanted {
                hit = Some(item);
                false
            } else {
                true
            }
        })?;
        let item = hit.ok_or_else(|| format!("'{inner}' was not found in the container"))?;
        if level + 1 < chain.len() {
            kind = Kind::for_name(&item.name).ok_or("nested item is not a container")?;
            bytes = item.data.clone();
            disk_path = None;
        }
        found = Some(item);
    }
    found.ok_or_else(|| "empty item path".into())
}

/// Converts a DOS/ZIP date-time (local time, no zone) to an approximate `SystemTime` (UTC).
pub(crate) fn civil_to_system(
    y: i64,
    mo: u32,
    d: u32,
    h: u32,
    mi: u32,
    s: u32,
) -> Option<SystemTime> {
    // Days from 1970-01-01 (proleptic Gregorian calendar).
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(mo) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + i64::from(h) * 3600 + i64::from(mi) * 60 + i64::from(s);
    u64::try_from(secs)
        .ok()
        .map(|s| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s))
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
        let secs = t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(secs, 1_709_208_000);
    }
}
