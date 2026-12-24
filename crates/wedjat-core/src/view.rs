// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! What a file viewer shows of a found file, with the search's matches marked.

use crate::{
    ContainerOptions, DocumentOptions, DocumentReader, Highlighter, VirtualSource, read_document,
    read_virtual, read_virtual_document,
};
use std::collections::BTreeSet;
use std::path::Path;
use wedjat_match::encoding::is_binary;
use wedjat_match::{HexMatcher, LineHit, binary};

/// A file as text for display.
pub struct View {
    pub text: String,
    /// How the file was read (encoding, or document format).
    pub how: String,
    /// The lines with matches; their numbers count the lines of `text` from 1.
    pub marks: Vec<LineHit>,
}

/// Files up to this size are listed whole in a search for bytes; of larger ones, only the rows
/// around the matches are shown.
const WHOLE_LISTING: usize = 4 * 1024 * 1024;

/// Reads a file, or the entry `source` of a container, for display. Documents and text files
/// are shown as they are searched. Of binary files, the readable text is shown with its places,
/// and in a search for bytes, all kinds of files are shown as a listing of their bytes.
pub fn view(
    path: &Path,
    source: Option<&VirtualSource>,
    documents: &DocumentOptions,
    containers: &ContainerOptions,
    highlighter: Option<&Highlighter>,
) -> Result<View, String> {
    let bytes = || match source {
        Some(s) => read_virtual(s, containers).map(|i| i.data),
        None => {
            crate::policy::check(path)?;
            if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
                return Err(format!("{}: not a readable file", path.display()));
            }
            std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
        }
    };
    if let Some(hex) = highlighter.and_then(Highlighter::hex) {
        return Ok(listing(&bytes()?, hex));
    }
    let name = source
        .and_then(|s| s.chain.last())
        .map_or(path, |n| Path::new(n.as_str()));
    let converted = DocumentReader::new(documents).reads(name);
    if !converted {
        let data = bytes()?;
        if is_binary(&data) {
            return Ok(strings(&data, highlighter));
        }
    }
    let (text, how) = match source {
        Some(s) => read_virtual_document(s, documents, containers)?,
        None => read_document(path, documents)?,
    };
    let marks = highlighter.map(|h| h.lines(&text)).unwrap_or_default();
    Ok(View { text, how, marks })
}

/// A place in a file, in front of what is there.
fn place(at: u64) -> String {
    format!("{at:010X}  ")
}

fn listing(bytes: &[u8], hex: &HexMatcher) -> View {
    /// Rows shown before and after each match.
    const AROUND: u64 = 8;
    let row = binary::ROW as u64;
    let mut marks = hex
        .find(bytes, usize::MAX)
        .map(|m| m.lines)
        .unwrap_or_default();
    let last = (bytes.len() as u64).div_ceil(row);
    let whole = bytes.len() <= WHOLE_LISTING;
    let wanted: BTreeSet<u64> = if whole {
        (0..last).collect()
    } else {
        marks
            .iter()
            .map(|m| m.number / row)
            .flat_map(|n| n.saturating_sub(AROUND)..=n + AROUND)
            .filter(|n| *n < last)
            .collect()
    };
    let mut text = String::new();
    let mut lines = 0;
    let mut expected = 0;
    let mut waiting = marks.iter_mut().peekable();
    for n in wanted {
        if n != expected {
            text.push_str("…\n");
            lines += 1;
        }
        expected = n + 1;
        let start = n as usize * binary::ROW;
        let prefix = place(n * row);
        text.push_str(&prefix);
        text.push_str(&binary::row_text(
            &bytes[start..bytes.len().min(start + binary::ROW)],
        ));
        text.push('\n');
        lines += 1;
        if let Some(m) = waiting.next_if(|m| m.number == n * row) {
            m.number = lines;
            shift(m, &prefix);
        }
    }
    View {
        text,
        how: if whole {
            "bytes".into()
        } else {
            "bytes around the matches".into()
        },
        marks,
    }
}

/// Puts `prefix` in front of a line.
fn shift(line: &mut LineHit, prefix: &str) {
    for (start, end) in &mut line.spans {
        *start += prefix.len();
        *end += prefix.len();
    }
    line.text.insert_str(0, prefix);
}

/// The readable text of a binary file, each piece with its place in front.
fn strings(bytes: &[u8], highlighter: Option<&Highlighter>) -> View {
    /// Shorter pieces are mostly no text; they are shown when a match is only in one of them.
    const SHORTEST: usize = 4;
    let matcher = highlighter.and_then(Highlighter::text);
    let none = binary::RareLetters::default();
    let rare = matcher.map_or(&none, |m| m.rare_letters());
    let mut pieces = Vec::new();
    let mut marks = Vec::new();
    for shortest in [SHORTEST, 1] {
        pieces = binary::strings(bytes, shortest, rare);
        let joined: Vec<&str> = pieces.iter().map(|(_, t)| t.as_str()).collect();
        marks = matcher
            .map(|m| m.marks(&joined.join("\n")))
            .unwrap_or_default();
        if matcher.is_none() || !marks.is_empty() {
            break;
        }
    }
    if matcher.is_some() && marks.is_empty() {
        pieces.retain(|(_, t)| t.chars().count() >= SHORTEST);
    }
    for m in &mut marks {
        if let Some((at, _)) = pieces.get((m.number - 1) as usize) {
            shift(m, &place(*at as u64));
        }
    }
    let mut text = String::new();
    for (at, piece) in &pieces {
        text.push_str(&place(*at as u64));
        text.push_str(piece);
        text.push('\n');
    }
    View {
        text,
        how: "text in a binary file".into(),
        marks,
    }
}
