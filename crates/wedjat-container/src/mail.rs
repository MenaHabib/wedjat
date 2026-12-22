// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Mail: single messages (EML, MSG), mailboxes (MBOX) and mail stores (PST).
//!
//! Every message becomes an item named after its subject; its contents are the main headers
//! followed by the body. Attachments become child items of the message.

use crate::{Item, Options};
use encoding_rs::{UTF_16LE, WINDOWS_1252};
use std::collections::HashSet;
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The parts of a message that become items.
struct Mail {
    subject: String,
    from: String,
    to: String,
    cc: String,
    date: Option<SystemTime>,
    body: String,
    attachments: Vec<(String, Vec<u8>)>,
}

impl Mail {
    /// The main headers followed by the body.
    fn text(&self) -> String {
        let mut text = format!("Subject: {}\n", self.subject);
        for (label, value) in [("From", &self.from), ("To", &self.to), ("Cc", &self.cc)] {
            if !value.is_empty() {
                text.push_str(&format!("{label}: {value}\n"));
            }
        }
        text.push('\n');
        text.push_str(&self.body);
        text
    }
}

fn clean_name(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    let mut out: String = trimmed.chars().take(120).collect();
    if out.is_empty() {
        out = "(no subject)".into();
    }
    out
}

fn filetime_to_system(ft: i64) -> Option<SystemTime> {
    let unix_100ns = ft.checked_sub(116_444_736_000_000_000)?;
    let nanos = u64::try_from(unix_100ns).ok()?.checked_mul(100)?;
    Some(UNIX_EPOCH + Duration::from_nanos(nanos))
}

/// Adds a number to a name that another attachment of the message has already: entries are found
/// again by their names.
fn distinct(name: String, used: &mut HashSet<String>) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name.as_str(), ""),
    };
    let mut free = name.clone();
    let mut n = 2;
    while !used.insert(free.to_lowercase()) {
        free = format!("{stem} ({n}){ext}");
        n += 1;
    }
    free
}

/// Emits the message item and its children. Returns false when the visitor asked to stop.
fn emit(mail: Mail, inner: String, opts: &Options, visit: &mut dyn FnMut(Item) -> bool) -> bool {
    let subject = clean_name(&mail.subject);
    let text = mail.text();
    let message = Item {
        inner: inner.clone(),
        name: subject.clone(),
        size: text.len() as u64,
        modified: mail.date,
        is_dir: false,
        data: text.into_bytes(),
        complete: true,
        problem: None,
        message: true,
    };
    if !visit(message) {
        return false;
    }
    if opts.body_items {
        let item = Item {
            inner: format!("{inner}/{subject}.txt"),
            name: format!("{subject}.txt"),
            size: mail.body.len() as u64,
            modified: mail.date,
            is_dir: false,
            data: mail.body.clone().into_bytes(),
            complete: true,
            problem: None,
            message: false,
        };
        if !visit(item) {
            return false;
        }
    }
    if opts.attachments {
        let mut used = HashSet::new();
        for (i, (name, data)) in mail.attachments.into_iter().enumerate() {
            let file = if name.trim().is_empty() {
                format!("attachment-{}", i + 1)
            } else {
                clean_name(&name)
            };
            let file = distinct(file, &mut used);
            let shown = if opts.prefix_attachment_names {
                format!("{subject} - {file}")
            } else {
                file.clone()
            };
            let complete = (data.len() as u64) <= opts.max_entry_bytes;
            let item = Item {
                inner: format!("{inner}/{file}"),
                name: shown,
                size: data.len() as u64,
                modified: mail.date,
                is_dir: false,
                data: if complete { data } else { Vec::new() },
                complete,
                problem: (!complete)
                    .then(|| "larger than the size limit for container entries".to_string()),
                message: false,
            };
            if !visit(item) {
                return false;
            }
        }
    }
    true
}

fn addresses(list: Option<mail_parser::AddressList<'_>>) -> String {
    let Some(list) = list else {
        return String::new();
    };
    let mailbox = |m: &mail_parser::Mailbox<'_>| match (m.name(), m.address()) {
        (Some(n), Some(e)) => format!("{n} <{e}>"),
        (None, Some(e)) => e.to_string(),
        (Some(n), None) => n.to_string(),
        (None, None) => String::new(),
    };
    list.iter()
        .map(|a| match a {
            mail_parser::Address::Mailbox(m) => mailbox(&m),
            mail_parser::Address::Group(g) => g.name().unwrap_or_default().to_string(),
        })
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn parse_rfc822(raw: &[u8], strip_html: bool) -> Option<Mail> {
    let msg = mail_parser::MessageParser::default().parse(raw)?;
    let body = if strip_html {
        msg.body_text(0)
            .map(|b| b.into_owned())
            .or_else(|| msg.body_html(0).map(|h| wedjat_extract::html_to_text(&h)))
    } else {
        msg.body_html(0)
            .map(|b| b.into_owned())
            .or_else(|| msg.body_text(0).map(|b| b.into_owned()))
    }
    .unwrap_or_default();
    let attachments = msg
        .attachments()
        .map(|part| {
            let mut name = part.attachment_name().unwrap_or_default().to_string();
            if part.is_message() && !name.to_ascii_lowercase().ends_with(".eml") {
                name = format!("{}.eml", if name.is_empty() { "message" } else { &name });
            }
            (name, part.decoded().into_owned())
        })
        .collect();
    Some(Mail {
        subject: msg.subject().unwrap_or_default().to_string(),
        from: addresses(msg.from()),
        to: addresses(msg.to()),
        cc: addresses(msg.cc()),
        date: msg
            .date()
            .and_then(|d| u64::try_from(d.to_timestamp()).ok())
            .map(|s| UNIX_EPOCH + Duration::from_secs(s)),
        body,
        attachments,
    })
}

pub fn eml(
    bytes: &[u8],
    opts: &Options,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let mail = parse_rfc822(bytes, opts.strip_html).ok_or("not a readable email message")?;
    let inner = clean_name(&mail.subject);
    emit(mail, inner, opts, visit);
    Ok(())
}

pub fn mbox(
    bytes: &[u8],
    opts: &Options,
    stop: &dyn Fn() -> bool,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let messages = mail_parser::mailbox::mbox::MessageIterator::new(Cursor::new(bytes));
    let mut unreadable = 0;
    for (i, message) in messages.enumerate() {
        if stop() {
            return Ok(());
        }
        let message =
            message.map_err(|e| format!("the mailbox cannot be read after {i} messages: {e:?}"))?;
        let Some(mail) = parse_rfc822(message.contents(), opts.strip_html) else {
            unreadable += 1;
            continue;
        };
        let inner = format!("{:05} {}", i + 1, clean_name(&mail.subject));
        if !emit(mail, inner, opts, visit) {
            return Ok(());
        }
    }
    unread(unreadable)
}

fn unread(count: usize) -> Result<(), String> {
    if count > 0 {
        return Err(format!("{count} messages or folders could not be read"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// MSG: a compound file whose properties are streams named `__substg1.0_IIIITTTT`.

type Compound<'a> = cfb::CompoundFile<Cursor<&'a [u8]>>;

fn stream(cf: &mut Compound<'_>, path: &str) -> Option<Vec<u8>> {
    let mut s = cf.open_stream(path).ok()?;
    let mut out = Vec::new();
    s.read_to_end(&mut out).ok()?;
    Some(out)
}

/// A string property under `storage` (`""` for the message itself).
fn msg_string(cf: &mut Compound<'_>, storage: &str, id: &str) -> Option<String> {
    if let Some(b) = stream(cf, &format!("{storage}/__substg1.0_{id}001F")) {
        return Some(
            UTF_16LE
                .decode_without_bom_handling(&b)
                .0
                .trim_end_matches('\0')
                .to_string(),
        );
    }
    stream(cf, &format!("{storage}/__substg1.0_{id}001E")).map(|b| {
        WINDOWS_1252
            .decode_without_bom_handling(&b)
            .0
            .trim_end_matches('\0')
            .to_string()
    })
}

/// The delivery (or submit) time from the fixed-size property stream.
fn msg_time(cf: &mut Compound<'_>) -> Option<SystemTime> {
    let props = stream(cf, "/__properties_version1.0")?;
    let entries = props.get(32..)?;
    let mut submit = None;
    for e in entries.as_chunks::<16>().0 {
        let tag = u32::from_le_bytes(e[0..4].try_into().ok()?);
        let (id, ty) = (tag >> 16, tag & 0xFFFF);
        if ty == 0x0040 {
            let ft = i64::from_le_bytes(e[8..16].try_into().ok()?);
            match id {
                0x0E06 => return filetime_to_system(ft),
                0x0039 => submit = filetime_to_system(ft),
                _ => {}
            }
        }
    }
    submit
}

pub fn msg(
    bytes: &[u8],
    opts: &Options,
    visit: &mut dyn FnMut(Item) -> bool,
) -> Result<(), String> {
    let mut cf = cfb::CompoundFile::open(Cursor::new(bytes))
        .map_err(|e| format!("not a readable MSG file: {e}"))?;
    let subject = msg_string(&mut cf, "", "0037").unwrap_or_default();
    let mut body = msg_string(&mut cf, "", "1000").unwrap_or_default();
    if body.trim().is_empty()
        && let Some(html) = stream(&mut cf, "/__substg1.0_10130102")
    {
        let html = String::from_utf8_lossy(&html);
        body = if opts.strip_html {
            wedjat_extract::html_to_text(&html)
        } else {
            html.into_owned()
        };
    }
    let storages: Vec<String> = cf
        .read_root_storage()
        .filter(|e| e.is_storage() && e.name().starts_with("__attach_version1.0_"))
        .map(|e| e.path().to_string_lossy().into_owned())
        .collect();
    let mut attachments = Vec::new();
    for s in storages {
        let name = msg_string(&mut cf, &s, "3707")
            .or_else(|| msg_string(&mut cf, &s, "3704"))
            .unwrap_or_default();
        if let Some(data) = stream(&mut cf, &format!("{s}/__substg1.0_37010102")) {
            attachments.push((name, data));
        }
    }
    let mail = Mail {
        from: msg_string(&mut cf, "", "0C1A").unwrap_or_default(),
        to: msg_string(&mut cf, "", "0E04").unwrap_or_default(),
        cc: msg_string(&mut cf, "", "0E03").unwrap_or_default(),
        date: msg_time(&mut cf),
        subject,
        body,
        attachments,
    };
    let inner = clean_name(&mail.subject);
    emit(mail, inner, opts, visit);
    Ok(())
}

// ---------------------------------------------------------------------------------------
// PST: mail stores. Messages, contacts and appointments are read with their text and
// attachments; an attached message becomes an attachment holding its text.

pub fn pst(path: &Path, opts: &Options, visit: &mut dyn FnMut(Item) -> bool) -> Result<(), String> {
    use outlook_pst::ltp::prop_context::PropertyValue;
    use outlook_pst::messaging::attachment::AttachmentData;
    use outlook_pst::messaging::folder::Folder;
    use outlook_pst::messaging::message::Message;
    use outlook_pst::messaging::store::Store;
    use outlook_pst::ndb::node_id::{NID_ROOT_FOLDER, NodeId};
    use std::rc::Rc;

    /// How deep messages attached to messages are followed.
    const MAX_DEPTH: usize = 5;

    fn text(v: Option<&PropertyValue>) -> String {
        let s = match v {
            Some(PropertyValue::String8(s)) => s.to_string(),
            Some(PropertyValue::Unicode(s)) => s.to_string(),
            _ => String::new(),
        };
        // Subjects may start with a "prefix length" marker: U+0001 followed by one character.
        match s.strip_prefix('\u{1}') {
            Some(rest) => rest.chars().skip(1).collect(),
            None => s,
        }
    }

    /// The headers and text of a message, without its attachments.
    fn mail(message: &dyn Message, opts: &Options) -> Mail {
        let p = message.properties();
        let mut body = text(p.get(0x1000));
        if body.trim().is_empty()
            && let Some(PropertyValue::Binary(b)) = p.get(0x1013)
        {
            let encoding = match p.get(0x3FDE) {
                Some(PropertyValue::Integer32(n)) => wedjat_extract::code_page(i64::from(*n)),
                _ => None,
            };
            let html = encoding.unwrap_or(encoding_rs::UTF_8).decode(b.buffer()).0;
            body = if opts.strip_html {
                wedjat_extract::html_to_text(&html)
            } else {
                html.into_owned()
            };
        }
        let mut subject = text(p.get(0x0037));
        if subject.is_empty() {
            subject = text(p.get(0x3001));
        }
        let date = match p.get(0x0E06).or_else(|| p.get(0x0039)) {
            Some(PropertyValue::Time(t)) => filetime_to_system(*t),
            _ => None,
        };
        Mail {
            from: text(p.get(0x0C1A)),
            to: text(p.get(0x0E04)),
            cc: text(p.get(0x0E03)),
            date,
            body,
            attachments: Vec::new(),
            subject,
        }
    }

    /// Collects the names and contents of a message's attachments. Those of attached messages
    /// get the message's name in front. Returns how many could not be read.
    fn attachments(
        message: &Rc<dyn Message>,
        prefix: &str,
        depth: usize,
        opts: &Options,
        out: &mut Vec<(String, Vec<u8>)>,
    ) -> usize {
        let Some(table) = message.attachment_table() else {
            return 0;
        };
        let mut unreadable = 0;
        for id in table.rows_matrix().map(|r| u32::from(r.id())) {
            let Ok(a) = message.clone().open_attachment(NodeId::from(id)) else {
                unreadable += 1;
                continue;
            };
            let p = a.properties();
            // The long file name, the short one, or the display name.
            let name = [0x3707, 0x3704, 0x3001]
                .iter()
                .map(|&id| text(p.get(id)))
                .find(|s| !s.is_empty())
                .unwrap_or_default();
            match a.data() {
                Some(AttachmentData::Binary(b)) => {
                    out.push((format!("{prefix}{name}"), b.buffer().to_vec()));
                }
                Some(AttachmentData::Message(m)) => {
                    let attached = mail(&**m, opts);
                    let name = match (name.is_empty(), attached.subject.is_empty()) {
                        (false, _) => name,
                        (true, false) => attached.subject.clone(),
                        (true, true) => format!("message-{}", out.len() + 1),
                    };
                    out.push((format!("{prefix}{name}.txt"), attached.text().into_bytes()));
                    if depth < MAX_DEPTH {
                        let inner = format!("{prefix}{name} - ");
                        unreadable += attachments(m, &inner, depth + 1, opts, out);
                    }
                }
                // Links to files elsewhere have no contents.
                None => {}
            }
        }
        unreadable
    }

    struct Walk<'a> {
        store: Rc<dyn Store>,
        opts: &'a Options,
        count: usize,
        unreadable: usize,
    }

    impl Walk<'_> {
        fn folder(
            &mut self,
            folder: &Rc<dyn Folder>,
            prefix: &str,
            visit: &mut dyn FnMut(Item) -> bool,
        ) -> bool {
            if let Some(contents) = folder.contents_table() {
                let rows: Vec<u32> = contents.rows_matrix().map(|r| u32::from(r.id())).collect();
                for id in rows {
                    let Ok(entry) = self.store.properties().make_entry_id(NodeId::from(id)) else {
                        continue;
                    };
                    let Ok(message) = self.store.open_message(&entry, None) else {
                        self.unreadable += 1;
                        continue;
                    };
                    let mut mail = mail(&*message, self.opts);
                    if self.opts.attachments {
                        self.unreadable +=
                            attachments(&message, "", 0, self.opts, &mut mail.attachments);
                    }
                    self.count += 1;
                    let inner = format!("{prefix}{:05} {}", self.count, clean_name(&mail.subject));
                    if !emit(mail, inner, self.opts, visit) {
                        return false;
                    }
                }
            }
            if let Some(hierarchy) = folder.hierarchy_table() {
                let rows: Vec<u32> = hierarchy.rows_matrix().map(|r| u32::from(r.id())).collect();
                for id in rows {
                    let Ok(entry) = self.store.properties().make_entry_id(NodeId::from(id)) else {
                        continue;
                    };
                    let Ok(sub) = self.store.open_folder(&entry) else {
                        self.unreadable += 1;
                        continue;
                    };
                    let name = clean_name(&text(sub.properties().get(0x3001)));
                    let sub_prefix = format!("{prefix}{name}/");
                    let item = Item {
                        inner: sub_prefix.trim_end_matches('/').to_string(),
                        name,
                        size: 0,
                        modified: None,
                        is_dir: true,
                        data: Vec::new(),
                        complete: false,
                        problem: None,
                        message: false,
                    };
                    if !visit(item) || !self.folder(&sub, &sub_prefix, visit) {
                        return false;
                    }
                }
            }
            true
        }
    }

    /// The folders that hold the user's folders. Offline copies don't name them; there they are
    /// all folders with a fixed name, at most two levels below the root folder of the file. (One
    /// is the mailbox, another the public folders, which may be empty.)
    fn tops(store: &Rc<dyn Store>) -> std::io::Result<Vec<Rc<dyn Folder>>> {
        fn below(
            store: &Rc<dyn Store>,
            folder: &Rc<dyn Folder>,
            depth: usize,
            found: &mut Vec<Rc<dyn Folder>>,
        ) {
            let Some(table) = folder.hierarchy_table() else {
                return;
            };
            for row in table.rows_matrix() {
                let id = NodeId::from(u32::from(row.id()));
                let Ok(sub) = store
                    .properties()
                    .make_entry_id(id)
                    .and_then(|id| store.open_folder(&id))
                else {
                    continue;
                };
                if text(sub.properties().get(0x3001)) == "IPM_SUBTREE" {
                    found.push(sub);
                } else if depth > 0 {
                    below(store, &sub, depth - 1, found);
                }
            }
        }

        let properties = store.properties();
        if let Ok(id) = properties.ipm_sub_tree_entry_id() {
            return Ok(vec![store.open_folder(&id)?]);
        }
        let root = store.open_folder(&properties.make_entry_id(NID_ROOT_FOLDER)?)?;
        let mut found = Vec::new();
        below(store, &root, 1, &mut found);
        if found.is_empty() {
            found.push(root);
        }
        Ok(found)
    }

    let store = outlook_pst::open_store(path).map_err(|e| format!("cannot open PST store: {e}"))?;
    let tops = tops(&store).map_err(|e| format!("cannot open PST folders: {e}"))?;
    let mut walk = Walk {
        store: store.clone(),
        opts,
        count: 0,
        unreadable: 0,
    };
    for top in &tops {
        if !walk.folder(top, "", visit) {
            return Ok(());
        }
    }
    unread(walk.unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_with_the_same_name() {
        let mut used = HashSet::new();
        let names =
            ["a.txt", "A.txt", "b", "a.txt", "b"].map(|n| distinct(n.to_string(), &mut used));
        assert_eq!(names, ["a.txt", "A (2).txt", "b", "a (3).txt", "b (2)"]);
    }

    const EML: &str = "From: Ana <ana@example.com>\r\nTo: Bo <bo@example.com>\r\nSubject: Quarterly figures\r\n\
Date: Tue, 1 Oct 2024 10:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n\
--b\r\nContent-Type: text/plain\r\n\r\nPlease find the numbers attached.\r\n\
--b\r\nContent-Type: text/csv\r\nContent-Disposition: attachment; filename=\"numbers.csv\"\r\n\r\nq1,42\r\n--b--\r\n";

    fn collect(f: impl FnOnce(&mut dyn FnMut(Item) -> bool)) -> Vec<Item> {
        let mut items = Vec::new();
        f(&mut |i| {
            items.push(i);
            true
        });
        items
    }

    #[test]
    fn eml_message_and_attachment() {
        let opts = Options {
            prefix_attachment_names: true,
            body_items: true,
            ..Options::default()
        };
        let items = collect(|v| eml(EML.as_bytes(), &opts, v).unwrap());
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].name, "Quarterly figures");
        let text = String::from_utf8_lossy(&items[0].data);
        assert!(
            text.contains("From: Ana <ana@example.com>") && text.contains("numbers attached"),
            "{text}"
        );
        assert!(items[0].modified.is_some());
        assert_eq!(items[1].name, "Quarterly figures.txt");
        assert_eq!(items[2].inner, "Quarterly figures/numbers.csv");
        assert_eq!(items[2].name, "Quarterly figures - numbers.csv");
        assert!(String::from_utf8_lossy(&items[2].data).contains("q1,42"));
    }

    #[test]
    fn mbox_messages() {
        let data = format!(
            "From ana@example.com Tue Oct  1 10:00:00 2024\n{}\nFrom bo@example.com Tue Oct  1 11:00:00 2024\nSubject: Second\n\nbody two\n",
            EML.replace("\r\n", "\n")
        );
        let items = collect(|v| mbox(data.as_bytes(), &Options::default(), &|| false, v).unwrap());
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Quarterly figures", "numbers.csv", "Second"]);
        assert!(items[2].inner.starts_with("00002 "));
    }

    #[test]
    fn msg_properties() {
        use std::io::Write;
        let mut cf = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        let utf16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        for (name, data) in [
            ("/__substg1.0_0037001F", utf16("Site visit")),
            ("/__substg1.0_1000001F", utf16("Meet at the gate.")),
            ("/__substg1.0_0C1A001F", utf16("Ana")),
        ] {
            cf.create_stream(name).unwrap().write_all(&data).unwrap();
        }
        cf.create_storage("/__attach_version1.0_#00000000").unwrap();
        cf.create_stream("/__attach_version1.0_#00000000/__substg1.0_3707001F")
            .unwrap()
            .write_all(&utf16("map.txt"))
            .unwrap();
        cf.create_stream("/__attach_version1.0_#00000000/__substg1.0_37010102")
            .unwrap()
            .write_all(b"north gate")
            .unwrap();
        cf.flush().unwrap();
        let bytes = cf.into_inner().into_inner();
        let items = collect(|v| msg(&bytes, &Options::default(), v).unwrap());
        assert_eq!(items[0].name, "Site visit");
        assert!(String::from_utf8_lossy(&items[0].data).contains("From: Ana"));
        assert_eq!(items[1].inner, "Site visit/map.txt");
        assert_eq!(items[1].data, b"north gate");
    }
}
