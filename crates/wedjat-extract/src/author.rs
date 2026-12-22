// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Who saved a document last.

use encoding_rs::WINDOWS_1252;
use std::io::{Read, Seek};
use std::path::Path;

/// The user who saved an Office or OpenDocument file last, as the file names them.
pub fn last_author(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let find = || match ext.as_str() {
        "docx" | "docm" | "dotx" | "xlsx" | "xlsm" | "xltx" | "xlsb" | "pptx" | "pptm" | "potx"
        | "ppsx" => zipped(path, "docProps/core.xml", "lastModifiedBy"),
        "odt" | "ods" | "odp" | "ott" | "ots" | "otp" => zipped(path, "meta.xml", "creator"),
        "doc" | "dot" | "xls" | "xlt" | "ppt" | "pps" | "pot" => compound(path),
        _ => None,
    };
    let name = std::panic::catch_unwind(find).ok()??;
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The text of an element of an XML file inside a ZIP file.
fn zipped(path: &Path, part: &str, element: &str) -> Option<String> {
    use quick_xml::events::Event;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut xml = Vec::new();
    let part = zip.by_name(part).ok()?;
    part.take(1024 * 1024).read_to_end(&mut xml).ok()?;
    let mut reader = quick_xml::Reader::from_reader(xml.as_slice());
    let mut inside = false;
    let mut out = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => inside = e.local_name().as_ref() == element,
            Event::Text(t) if inside => out.push_str(&t),
            Event::GeneralRef(r) if inside => out.push(match r.as_ref() {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "apos" => '\'',
                "quot" => '"',
                _ => '?',
            }),
            Event::End(_) if inside => return Some(out),
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// The "last saved by" property of an older Office file.
fn compound(path: &Path) -> Option<String> {
    let mut file = cfb::open(path).ok()?;
    summary(&mut file.open_stream("/\u{5}SummaryInformation").ok()?)
}

fn summary(stream: &mut (impl Read + Seek)) -> Option<String> {
    const CODE_PAGE: u32 = 1;
    const LAST_AUTHOR: u32 = 8;
    let mut data = Vec::new();
    stream.take(1024 * 1024).read_to_end(&mut data).ok()?;
    let number = |at: usize| {
        let bytes = data.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let section = number(44)? as usize;
    let count = number(section.checked_add(4)?)?.min(1000) as usize;
    let place = |wanted: u32| {
        (0..count)
            .map(|i| section + 8 + i * 8)
            .find(|&at| number(at) == Some(wanted))
            .and_then(|at| section.checked_add(number(at + 4)? as usize))
    };
    let encoding = place(CODE_PAGE)
        .and_then(|at| number(at + 4))
        .and_then(|n| crate::code_page(i64::from(n & 0xFFFF)))
        .unwrap_or(WINDOWS_1252);
    let at = place(LAST_AUTHOR)?;
    let len = number(at.checked_add(4)?)? as usize;
    let text = data.get(at + 8..(at + 8).checked_add(len)?)?;
    let text = text.split(|&b| b == 0).next()?;
    Some(encoding.decode_without_bom_handling(text).0.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    #[test]
    fn from_a_zipped_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.docx");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file(
            "docProps/core.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(
            b"<cp:p xmlns:cp='a' xmlns:dc='b'><dc:creator>Ana</dc:creator>\
              <cp:lastModifiedBy>Bo &amp; Co</cp:lastModifiedBy></cp:p>",
        )
        .unwrap();
        zip.finish().unwrap();
        assert_eq!(last_author(&path).as_deref(), Some("Bo & Co"));
        assert_eq!(last_author("missing.docx".as_ref()), None);
    }

    #[test]
    fn from_the_summary_of_older_files() {
        let mut s = vec![0u8; 44];
        s.extend(48u32.to_le_bytes());
        // Size, number of properties, their numbers and places, then their types and values.
        for n in [0u32, 2, 1, 24, 8, 32, 2, 1251, 30, 5] {
            s.extend(n.to_le_bytes());
        }
        s.extend(b"\xc8\xe2\xe0\xed\0");
        assert_eq!(summary(&mut Cursor::new(s)).as_deref(), Some("Иван"));
    }
}
