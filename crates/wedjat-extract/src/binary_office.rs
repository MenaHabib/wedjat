// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Legacy binary Office formats stored in compound files.
//!
//! * Word 97–2003: the document text is found through the piece table (the `Clx` structure
//!   in the table stream), whose pieces are either 8-bit (code page 1252) or UTF-16 runs in
//!   the `WordDocument` stream. Field instructions are dropped and field results kept.
//! * PowerPoint 97–2003: text lives in `TextCharsAtom` (UTF-16) and `TextBytesAtom`
//!   (8-bit) records inside the `PowerPoint Document` stream.

use encoding_rs::{UTF_16LE, WINDOWS_1252};
use std::io::{Cursor, Read};

fn open(bytes: &[u8]) -> Result<cfb::CompoundFile<Cursor<&[u8]>>, String> {
    cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|e| format!("not a compound file: {e}"))
}

fn stream(cf: &mut cfb::CompoundFile<Cursor<&[u8]>>, name: &str) -> Option<Vec<u8>> {
    let mut s = cf.open_stream(name).ok()?;
    let mut out = Vec::new();
    s.read_to_end(&mut out).ok()?;
    Some(out)
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Word 97–2003.
pub fn doc(bytes: &[u8]) -> Result<String, String> {
    let mut cf = open(bytes)?;
    let word = stream(&mut cf, "/WordDocument").ok_or("WordDocument stream is missing")?;
    let flags = u16_at(&word, 0x000A).ok_or("file information block is truncated")?;
    if flags & 0x0100 != 0 {
        return Err("the document is encrypted".into());
    }
    let table_name = if flags & 0x0200 != 0 {
        "/1Table"
    } else {
        "/0Table"
    };
    let table = stream(&mut cf, table_name).ok_or("table stream is missing")?;
    let fc_clx = u32_at(&word, 0x01A2).ok_or("file information block is truncated")? as usize;
    let lcb_clx = u32_at(&word, 0x01A6).ok_or("file information block is truncated")? as usize;
    let clx = table
        .get(fc_clx..fc_clx.saturating_add(lcb_clx))
        .ok_or("piece table is out of range")?;

    // Skip property modifiers (clxt = 1), find the piece descriptors (clxt = 2).
    let mut pos = 0;
    let plc = loop {
        match clx.get(pos) {
            Some(1) => {
                let cb = u16_at(clx, pos + 1).ok_or("bad piece table")? as usize;
                pos += 3 + cb;
            }
            Some(2) => {
                let lcb = u32_at(clx, pos + 1).ok_or("bad piece table")? as usize;
                break clx.get(pos + 5..pos + 5 + lcb).ok_or("bad piece table")?;
            }
            _ => return Err("piece table not found".into()),
        }
    };
    if plc.len() < 4 {
        return Err("empty piece table".into());
    }
    let n = (plc.len() - 4) / 12;
    let mut raw = String::new();
    for i in 0..n {
        let cp_start = u32_at(plc, i * 4).ok_or("bad piece table")? as usize;
        let cp_end = u32_at(plc, (i + 1) * 4).ok_or("bad piece table")? as usize;
        let count = cp_end.saturating_sub(cp_start);
        let pcd = 4 * (n + 1) + i * 8;
        let fc = u32_at(plc, pcd + 2).ok_or("bad piece table")?;
        if fc & 0x4000_0000 != 0 {
            let at = ((fc & !0x4000_0000) / 2) as usize;
            if let Some(run) = word.get(at..at + count) {
                raw.push_str(&WINDOWS_1252.decode_without_bom_handling(run).0);
            }
        } else {
            let at = fc as usize;
            if let Some(run) = word.get(at..at + count * 2) {
                raw.push_str(&UTF_16LE.decode_without_bom_handling(run).0);
            }
        }
    }
    Ok(clean_word_text(&raw))
}

/// Maps Word's special characters to plain text and drops field instructions.
fn clean_word_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    // Stack of fields: true while inside the instruction part (before the separator).
    let mut fields: Vec<bool> = Vec::new();
    for c in raw.chars() {
        match c {
            '\u{13}' => fields.push(true),
            '\u{14}' => {
                if let Some(f) = fields.last_mut() {
                    *f = false;
                }
            }
            '\u{15}' => {
                fields.pop();
            }
            _ if fields.iter().any(|in_instr| *in_instr) => {}
            '\r' | '\u{0B}' | '\u{0C}' | '\u{0E}' => out.push('\n'),
            '\u{07}' => out.push('\t'),
            '\u{1E}' => out.push('-'),
            '\u{1F}' | '\u{01}' | '\u{08}' | '\u{02}' | '\u{05}' => {}
            '\u{A0}' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// PowerPoint 97–2003.
pub fn ppt(bytes: &[u8]) -> Result<String, String> {
    let mut cf = open(bytes)?;
    let data =
        stream(&mut cf, "/PowerPoint Document").ok_or("PowerPoint Document stream is missing")?;
    let mut out = String::new();
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let ver_inst = u16_at(&data, pos).unwrap_or(0);
        let rec_type = u16_at(&data, pos + 2).unwrap_or(0);
        let len = u32_at(&data, pos + 4).unwrap_or(0) as usize;
        if ver_inst & 0x000F == 0x000F {
            // Container: its children follow directly.
            pos += 8;
            continue;
        }
        let body = data
            .get(pos + 8..(pos + 8).saturating_add(len).min(data.len()))
            .unwrap_or(&[]);
        match rec_type {
            0x0FA0 => {
                out.push_str(
                    &UTF_16LE
                        .decode_without_bom_handling(body)
                        .0
                        .replace('\r', "\n"),
                );
                out.push('\n');
            }
            0x0FA8 => {
                out.push_str(
                    &WINDOWS_1252
                        .decode_without_bom_handling(body)
                        .0
                        .replace('\r', "\n"),
                );
                out.push('\n');
            }
            _ => {}
        }
        pos = pos.saturating_add(8 + len);
    }
    if out.is_empty() {
        return Err("no text found".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn compound(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut cf = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        for (name, data) in streams {
            let mut s = cf.create_stream(name).unwrap();
            s.write_all(data).unwrap();
        }
        cf.flush().unwrap();
        cf.into_inner().into_inner()
    }

    #[test]
    fn word_piece_table() {
        // WordDocument: a file information block with the piece table location, then text.
        let text_8bit = b"Hello \x13 HYPERLINK x \x14world\x15\rnext";
        let mut word = vec![0u8; 0x400];
        word[0x000A..0x000C].copy_from_slice(&0x0200u16.to_le_bytes()); // table = 1Table
        let text_at = 0x200usize;
        word[text_at..text_at + text_8bit.len()].copy_from_slice(text_8bit);
        let utf16: Vec<u8> = " café".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let utf16_at = 0x300usize;
        word[utf16_at..utf16_at + utf16.len()].copy_from_slice(&utf16);
        // Table stream: Clx = Pcdt with two pieces.
        let n1 = text_8bit.len() as u32;
        let n2 = 5u32;
        let mut plc = Vec::new();
        for cp in [0, n1, n1 + n2] {
            plc.extend_from_slice(&cp.to_le_bytes());
        }
        let pcd = |fc: u32| {
            let mut p = vec![0u8; 8];
            p[2..6].copy_from_slice(&fc.to_le_bytes());
            p
        };
        plc.extend(pcd(0x4000_0000 | (text_at as u32 * 2)));
        plc.extend(pcd(utf16_at as u32));
        let mut clx = vec![2u8];
        clx.extend_from_slice(&(plc.len() as u32).to_le_bytes());
        clx.extend(plc);
        let fc_clx = 16u32;
        let mut table = vec![0u8; 16];
        table.extend(&clx);
        word[0x01A2..0x01A6].copy_from_slice(&fc_clx.to_le_bytes());
        word[0x01A6..0x01AA].copy_from_slice(&(clx.len() as u32).to_le_bytes());
        let file = compound(&[("/WordDocument", word), ("/1Table", table)]);
        let t = doc(&file).unwrap();
        assert_eq!(t, "Hello world\nnext café");
    }

    #[test]
    fn powerpoint_text_atoms() {
        let mut data = Vec::new();
        // A container holding one UTF-16 atom and one 8-bit atom.
        let chars: Vec<u8> = "Slide title"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let bytes_atom = b"Body text\rsecond".to_vec();
        let child = |t: u16, body: &[u8]| {
            let mut r = Vec::new();
            r.extend_from_slice(&0u16.to_le_bytes());
            r.extend_from_slice(&t.to_le_bytes());
            r.extend_from_slice(&(body.len() as u32).to_le_bytes());
            r.extend_from_slice(body);
            r
        };
        let inner = [child(0x0FA0, &chars), child(0x0FA8, &bytes_atom)].concat();
        data.extend_from_slice(&0x000Fu16.to_le_bytes());
        data.extend_from_slice(&0x03E8u16.to_le_bytes());
        data.extend_from_slice(&(inner.len() as u32).to_le_bytes());
        data.extend(inner);
        let file = compound(&[("/PowerPoint Document", data)]);
        let t = ppt(&file).unwrap();
        assert!(
            t.contains("Slide title\n") && t.contains("Body text\nsecond"),
            "{t:?}"
        );
    }
}
