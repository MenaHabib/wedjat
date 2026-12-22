// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! ZIP-based formats: Word and PowerPoint (Office Open XML), OpenDocument and EPUB.

use crate::html;
use crate::xml::{self, Rules};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::io::{Cursor, Read};

/// Upper bound for a single decompressed part, to stay safe with hostile files.
const MAX_PART: u64 = 512 * 1024 * 1024;

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

fn open(bytes: &[u8]) -> Result<Archive<'_>, String> {
    zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("not a valid ZIP container: {e}"))
}

fn names(archive: &Archive<'_>) -> Vec<String> {
    archive
        .file_names()
        .filter_map(Result::ok)
        .map(|n| n.into_owned())
        .collect()
}

fn read_part(archive: &mut Archive<'_>, name: &str) -> Option<Vec<u8>> {
    let file = archive.by_name(name).ok()?;
    let mut out = Vec::new();
    file.take(MAX_PART).read_to_end(&mut out).ok()?;
    Some(out)
}

/// Sorts names like `slide10.xml` after `slide2.xml`.
fn natural_key(name: &str) -> (String, u64) {
    let stem: String = name.chars().filter(|c| !c.is_ascii_digit()).collect();
    let digits: String = name.chars().filter(char::is_ascii_digit).collect();
    (stem, digits.parse().unwrap_or(0))
}

const WORD_RULES: Rules<'static> = Rules {
    text_in: &["t"],
    line_after: &["p"],
    line_at: &["br", "cr"],
    tab_at: &["tab"],
    space_at: &[],
    skip: &["delText", "instrText"],
};

pub fn docx(bytes: &[u8]) -> Result<String, String> {
    let mut archive = open(bytes)?;
    let all = names(&archive);
    let mut parts: Vec<&String> = all
        .iter()
        .filter(|n| {
            n.starts_with("word/")
                && n.ends_with(".xml")
                && [
                    "document",
                    "header",
                    "footer",
                    "footnotes",
                    "endnotes",
                    "comments",
                ]
                .iter()
                .any(|p| n["word/".len()..].starts_with(p))
        })
        .collect();
    // Body first, then headers, footers, notes and comments.
    parts.sort_by_key(|n| (!n.ends_with("document.xml"), natural_key(n)));
    if parts.is_empty() {
        return Err("no document body found".into());
    }
    parts_text(&mut archive, parts, &WORD_RULES)
}

/// The text of several parts. A damaged part keeps the text before the damage and doesn't stop
/// the others from being read; it is an error only when no part gave any text.
fn parts_text<'n>(
    archive: &mut Archive<'_>,
    parts: impl IntoIterator<Item = &'n String>,
    rules: &Rules<'_>,
) -> Result<String, String> {
    let mut out = String::new();
    let mut first_error = None;
    for name in parts {
        match read_part(archive, name) {
            Some(data) => {
                if let Err(e) = xml::text(&data, rules, &mut out) {
                    first_error.get_or_insert(e);
                }
                out.push('\n');
            }
            None => {
                first_error.get_or_insert_with(|| format!("the part {name} cannot be read"));
            }
        }
    }
    match first_error {
        Some(e) if out.trim().is_empty() => Err(e),
        _ => Ok(out),
    }
}

const SLIDE_RULES: Rules<'static> = Rules {
    text_in: &["t"],
    line_after: &["p"],
    line_at: &["br"],
    tab_at: &[],
    space_at: &[],
    skip: &[],
};

pub fn pptx(bytes: &[u8]) -> Result<String, String> {
    let mut archive = open(bytes)?;
    let all = names(&archive);
    let pick = |prefix: &str| {
        let mut v: Vec<String> = all
            .iter()
            .filter(|n| n.starts_with(prefix) && n.ends_with(".xml") && !n.contains("/_rels/"))
            .cloned()
            .collect();
        v.sort_by_key(|n| natural_key(n));
        v
    };
    let slides = pick("ppt/slides/slide");
    if slides.is_empty() {
        return Err("no slides found".into());
    }
    let notes = pick("ppt/notesSlides/notesSlide");
    parts_text(&mut archive, slides.iter().chain(&notes), &SLIDE_RULES)
}

const ODF_RULES: Rules<'static> = Rules {
    text_in: &[],
    line_after: &["p", "h", "list-item", "table-row"],
    line_at: &["line-break"],
    tab_at: &["tab", "table-cell"],
    space_at: &["s"],
    skip: &[
        "automatic-styles",
        "font-face-decls",
        "scripts",
        "annotation-end",
    ],
};

pub fn odf(bytes: &[u8]) -> Result<String, String> {
    let mut archive = open(bytes)?;
    let content = read_part(&mut archive, "content.xml").ok_or("content.xml is missing")?;
    let mut out = String::new();
    xml::text(&content, &ODF_RULES, &mut out)?;
    Ok(out)
}

/// EPUB: the chapters in reading order (from the package's spine), as text.
pub fn epub(bytes: &[u8]) -> Result<String, String> {
    let mut archive = open(bytes)?;
    let all = names(&archive);
    let mut chapters: Vec<String> = Vec::new();
    if let Some(container) = read_part(&mut archive, "META-INF/container.xml")
        && let Some(opf_path) = xml::attributes(&container, "rootfile", "full-path")
            .into_iter()
            .next()
        && let Some(opf) = read_part(&mut archive, &opf_path)
    {
        let base = opf_path
            .rsplit_once('/')
            .map(|(b, _)| format!("{b}/"))
            .unwrap_or_default();
        chapters = spine(&opf)
            .into_iter()
            .map(|href| part_path(&base, &href))
            // Fall back to all chapters when the package lists files that aren't there.
            .filter(|n| all.contains(n))
            .collect();
    }
    if chapters.is_empty() {
        let mut v: Vec<String> = all
            .iter()
            .filter(|n| n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm"))
            .cloned()
            .collect();
        v.sort_by_key(|n| natural_key(n));
        chapters = v;
    }
    if chapters.is_empty() {
        return Err("no chapters found".into());
    }
    let mut out = String::new();
    for name in chapters {
        if let Some(data) = read_part(&mut archive, &name) {
            out.push_str(&html::to_text(&String::from_utf8_lossy(&data)));
            out.push('\n');
        }
    }
    Ok(out)
}

/// The path of a part from a link in the package: percent-decoded, with `.` and `..` resolved.
fn part_path(base: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or(href);
    let bytes = href.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
        if bytes[i] == b'%'
            && let (Some(a), Some(b)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
        {
            decoded.push((a * 16 + b) as u8);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    let full = format!("{base}{}", String::from_utf8_lossy(&decoded));
    let mut parts: Vec<&str> = Vec::new();
    for p in full.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// The chapter hrefs of an OPF package, in spine order.
fn spine(opf: &[u8]) -> Vec<String> {
    let mut reader = Reader::from_reader(opf);
    let mut buf = Vec::new();
    let mut manifest: Vec<(String, String)> = Vec::new();
    let mut order: Vec<String> = Vec::new();
    let attr = |e: &quick_xml::events::BytesStart<'_>, key: &str| {
        e.attributes()
            .flatten()
            .find(|a| a.key.as_ref() == key)
            .map(|a| a.value.into_owned())
    };
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let name = e.name();
                let local = name.as_ref().rsplit(':').next().unwrap_or_default();
                if local == "item" {
                    if let (Some(id), Some(href)) = (attr(&e, "id"), attr(&e, "href")) {
                        manifest.push((id, href));
                    }
                } else if local == "itemref"
                    && let Some(id) = attr(&e, "idref")
                {
                    order.push(id);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    order
        .iter()
        .filter_map(|id| {
            manifest
                .iter()
                .find(|(i, _)| i == id)
                .map(|(_, h)| h.clone())
        })
        .collect()
}

/// All XML/text parts of a ZIP container, joined (for raw searching of markup and metadata).
pub fn raw_parts(bytes: &[u8]) -> Option<String> {
    let mut archive = open(bytes).ok()?;
    let mut out = String::new();
    for name in names(&archive) {
        let textual = [
            ".xml", ".rels", ".xhtml", ".html", ".htm", ".opf", ".ncx", ".txt",
        ]
        .iter()
        .any(|e| name.ends_with(e));
        if textual && let Some(data) = read_part(&mut archive, &name) {
            out.push_str(&String::from_utf8_lossy(&data));
            out.push('\n');
        }
    }
    Some(out)
}
