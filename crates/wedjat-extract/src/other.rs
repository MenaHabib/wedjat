// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! PDF, MOBI, OneNote and image metadata readers, built on dedicated parsing libraries.

use crate::html;
use std::path::Path;

pub fn pdf(bytes: &[u8]) -> Result<String, String> {
    Ok(wedjat_pdf::Document::open(bytes.to_vec())?.text())
}

pub fn mobi(bytes: &[u8]) -> Result<String, String> {
    let book = mobi::Mobi::new(bytes.to_vec()).map_err(|e| format!("cannot read MOBI: {e}"))?;
    Ok(html::to_text(&book.content_as_string_lossy()))
}

pub fn onenote(bytes: &[u8], path: &Path) -> Result<String, String> {
    use onenote_parser::contents::{Content, OutlineElement, OutlineItem};
    use onenote_parser::page::PageContent;

    fn element(el: &OutlineElement, out: &mut String) {
        for c in el.contents() {
            match c {
                Content::RichText(rt) => {
                    out.push_str(rt.text());
                    out.push('\n');
                }
                Content::Table(t) => {
                    for row in t.contents() {
                        for cell in row.contents() {
                            for e in cell.contents() {
                                element(e, out);
                            }
                            out.push('\t');
                        }
                        out.push('\n');
                    }
                }
                _ => {}
            }
        }
        items(el.children(), out);
    }

    fn items(list: &[OutlineItem], out: &mut String) {
        for item in list {
            match item {
                OutlineItem::Element(e) => element(e, out),
                OutlineItem::Group(g) => items(g.outlines(), out),
            }
        }
    }

    let name = path.to_string_lossy().into_owned();
    let section = onenote_parser::Parser::new()
        .parse_section_buffer(bytes, typed_path::TypedPath::derive(&name))
        .map_err(|e| format!("cannot read OneNote section: {e}"))?;
    let mut out = String::new();
    for series in section.page_series() {
        for page in series.pages() {
            if let Some(title) = page.title_text() {
                out.push_str(title);
                out.push('\n');
            }
            for content in page.contents() {
                if let PageContent::Outline(outline) = content {
                    items(outline.items(), &mut out);
                }
            }
            out.push('\n');
        }
    }
    Ok(out)
}

pub fn exif(bytes: &[u8]) -> Result<String, String> {
    let data = match exif::Reader::new().read_from_container(&mut std::io::Cursor::new(bytes)) {
        Ok(data) => data,
        // Most pictures have none.
        Err(exif::Error::NotFound(_)) => return Ok(String::new()),
        Err(e) => return Err(format!("cannot read image metadata: {e}")),
    };
    let mut out = String::new();
    for field in data.fields() {
        out.push_str(&format!(
            "{}: {}\n",
            field.tag,
            field.display_value().with_unit(&data)
        ));
    }
    Ok(out)
}
