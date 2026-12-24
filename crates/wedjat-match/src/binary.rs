// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Searching binary files: UTF-16 text between other data, exact bytes, and readable views.
//!
//! Text in UTF-16, as Windows programs hold it, has zero bytes between the letters. So the text
//! of a binary file ([`BinaryText`]) is its bytes as characters, and such text as lines of its
//! own. Binary files have no lines to count: matches are reported with their place in the file.

use crate::text::{LineHit, TextMatch, floor_boundary};
use std::borrow::Cow;

/// UTF-16 text between other data: where it is (in bytes), and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Letters and signs a piece of UTF-16 text may consist of. Few of them turn up by chance:
/// Latin, Greek, Cyrillic, Armenian, Hebrew and Arabic letters, and common punctuation. With
/// `wide`, also those of all other scripts, such as Chinese; most pairs of bytes are one.
fn in_text(unit: u16, wide: bool) -> bool {
    match unit {
        0x09 | 0x20..=0x7E | 0xA0..=0x05FF | 0x0606..=0x07FF => true,
        0x2013 | 0x2014 | 0x2018 | 0x2019 | 0x201C | 0x201D | 0x20AC => true,
        0x0800..=0x1FFF | 0x2C00..=0xD7FF | 0xF900..=0xFDCF | 0xFDF0..=0xFFEF => wide,
        _ => false,
    }
}

/// For each pair of bytes (the first is the low byte of the index) whether it can be part of a
/// text with the low byte first (bit 0), and with the high byte first (bit 1).
fn pairs(wide: bool) -> &'static [u8] {
    static PAIRS: [std::sync::OnceLock<Vec<u8>>; 2] =
        [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    PAIRS[usize::from(wide)].get_or_init(|| {
        (0..=u16::MAX)
            .map(|u| u8::from(in_text(u, wide)) | u8::from(in_text(u.swap_bytes(), wide)) << 1)
            .collect()
    })
}

type Span = (usize, usize, bool);

/// The characters of a piece, the first byte being the high one if `big`.
fn units(bytes: &[u8], (start, end, big): Span) -> impl Iterator<Item = u16> + '_ {
    bytes[start..end].as_chunks::<2>().0.iter().map(move |c| {
        if big {
            u16::from_be_bytes(*c)
        } else {
            u16::from_le_bytes(*c)
        }
    })
}

/// The number of letters and digits beside others of the same alphabet; 0 when the piece is
/// likely to be other data that looks like text by chance.
fn letters(bytes: &[u8], span: Span, wide: bool) -> usize {
    let (mut size, mut all, mut beside, mut strange) = (0, 0, 0, 0);
    // The block of the character before, and whether it is a letter that waits for company.
    let (mut block, mut waits) = (u16::MAX, false);
    for unit in units(bytes, span) {
        size += 1;
        let letter = match unit {
            0..0x80 => (unit as u8).is_ascii_alphanumeric(),
            _ => char::from_u32(u32::from(unit)).is_some_and(char::is_alphanumeric),
        };
        let same = unit >> 8 == block;
        beside += usize::from(same && waits);
        beside += usize::from(same && letter);
        waits = letter && !same;
        block = unit >> 8;
        all += usize::from(letter);
        strange += usize::from(!letter && unit != 0x20 || (0x80..0x100).contains(&unit));
    }
    match size {
        // Two or three characters have to be letters of one alphabet, without accents.
        0..4 if strange > 0 || all < size || !wide && beside < size => 0,
        _ if all * 3 < size => 0,
        _ => beside.max(usize::from(wide)),
    }
}

/// All pieces that read as text in one of four ways: the low or the high byte first, from even
/// or odd places. `add` gets each longest piece.
fn every_span(bytes: &[u8], wide: bool, add: &mut dyn FnMut(Span)) {
    let mut starts = [[0usize; 2]; 2];
    let mut open = [0u8; 2];
    let pairs = pairs(wide);
    for (i, pair) in bytes.windows(2).enumerate() {
        let now = pairs[usize::from(u16::from_le_bytes([pair[0], pair[1]]))];
        let changed = now ^ open[i & 1];
        if changed == 0 {
            continue;
        }
        open[i & 1] = now;
        for big in [false, true] {
            let bit = 1 << u8::from(big);
            if changed & bit != 0 {
                let start = &mut starts[i & 1][usize::from(big)];
                if now & bit != 0 {
                    *start = i;
                } else {
                    add((*start, i, big));
                }
            }
        }
    }
    for odd in 0..2 {
        // The last whole pair at this kind of place.
        let end = bytes.len() - ((bytes.len() - odd) & 1);
        for big in [false, true] {
            if open[odd] & (1 << u8::from(big)) != 0 {
                add((starts[odd][usize::from(big)], end, big));
            }
        }
    }
}

/// Bit `k` is set when bytes `k` and `k + 2` can be the high bytes of two letters of the same
/// alphabet that follow each other.
fn alike(block: &[u8; 66]) -> u64 {
    let mut flags = [0u8; 64];
    for (k, flag) in flags.iter_mut().enumerate() {
        let (high, between, next) = (block[k], block[k + 1], block[k + 2]);
        let latin = (high == 0) & ((between.wrapping_sub(0x20) < 0x5F) | (between >= 0xA0));
        let other = high.wrapping_sub(3) < 5;
        *flag = u8::from((high == next) & (latin | other));
    }
    let mut bits = 0;
    for (n, eight) in flags.as_chunks::<8>().0.iter().enumerate() {
        let packed = u64::from_le_bytes(*eight).wrapping_mul(0x0102_0408_1020_4080) >> 56;
        bits |= packed << (8 * n);
    }
    bits
}

/// Like [`every_span`], but only for pieces with two letters of the same alphabet beside each
/// other, and not for the scripts of `wide` text. Most data is passed over quickly.
fn likely_spans(bytes: &[u8], add: &mut dyn FnMut(Span)) {
    let pairs = pairs(false);
    // Up to where the bytes were read, for each of the four ways.
    let mut done = [[0usize; 2]; 2];
    let mut look = |high: usize| {
        for big in [false, true] {
            // The first of the two characters.
            let Some(first) = high.checked_sub(usize::from(!big)) else {
                continue;
            };
            let until = &mut done[first & 1][usize::from(big)];
            if first < *until {
                continue;
            }
            let is_text = |at: usize| {
                bytes.get(at..at + 2).is_some_and(|p| {
                    let pair = pairs[usize::from(u16::from_le_bytes([p[0], p[1]]))];
                    pair & (1 << u8::from(big)) != 0
                })
            };
            if !is_text(first) || !is_text(first + 2) {
                continue;
            }
            let (mut start, mut end) = (first, first + 4);
            while start >= 2 && is_text(start - 2) {
                start -= 2;
            }
            while is_text(end) {
                end += 2;
            }
            *until = end;
            add((start, end, big));
        }
    };
    let mut at = 0;
    let mut block = [0u8; 66];
    while at < bytes.len() {
        let rest = &bytes[at..];
        let mut bits = match rest.first_chunk::<66>() {
            Some(b) => alike(b),
            None => {
                // Filled up with bytes that are no text.
                block.fill(0xFF);
                block[..rest.len()].copy_from_slice(rest);
                alike(&block)
            }
        };
        while bits != 0 {
            look(at + bits.trailing_zeros() as usize);
            bits &= bits - 1;
        }
        at += 64;
    }
}

/// Finds UTF-16 text of at least two letters, in either byte order and at any place.
/// `wide` also looks for scripts such as Chinese, Japanese and Korean.
pub fn utf16_runs(bytes: &[u8], wide: bool) -> Vec<Run> {
    if bytes.len() < 4 {
        return Vec::new();
    }
    let mut spans: Vec<(Span, usize)> = Vec::new();
    let mut add = |span: Span| {
        if span.1 - span.0 >= 4 {
            let count = letters(bytes, span, wide);
            if count > 0 {
                spans.push((span, count));
            }
        }
    };
    if wide {
        every_span(bytes, true, &mut add);
    } else {
        likely_spans(bytes, &mut add);
    }
    spans.sort_unstable();

    let read = |span: Span| -> String {
        char::decode_utf16(units(bytes, span))
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    // The same text can be read in both byte orders, one byte apart. The wrong reading lacks a
    // letter at one end, or has a wrong one there: it has fewer letters beside others of the
    // same alphabet. When that doesn't decide, both are kept, so that nothing is missed.
    let mut kept: Vec<(Span, usize)> = Vec::new();
    for (span, count) in spans {
        match kept.last_mut() {
            Some((last, was)) if !wide && span.0 + 2 < last.1 => {
                let (old, new) = (read(*last), read(span));
                if last.2 && !span.2 && old.ends_with(&new) {
                    // The same text to its end, so the usual byte order is right. What is only
                    // in front of the other reading is a piece of its own.
                    let front = (last.0, span.0 - 1, true);
                    let has_front = front.1 >= front.0 + 4;
                    (*last, *was) = (span, count);
                    if has_front {
                        let at = kept.len() - 1;
                        kept.insert(at, (front, 0));
                    }
                } else if count > *was {
                    (*last, *was) = (span, count);
                } else if count == *was {
                    // Of two readings with the same letters, the longer one.
                    if new.contains(&old) {
                        *last = span;
                    } else if !old.contains(&new) {
                        kept.push((span, count));
                    }
                }
            }
            _ => kept.push((span, count)),
        }
    }
    kept.into_iter()
        .map(|(span, _)| Run {
            start: span.0,
            end: span.1,
            text: read(span),
        })
        .collect()
}

/// How the characters of a part of a text stand for bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    /// Each character is one byte.
    One,
    /// UTF-8, where each byte that is none is one replacement character.
    Utf8,
    /// UTF-16.
    Two,
}

/// The text of a binary file: its bytes as characters, with the UTF-16 text in it. Each piece of
/// that is a line of its own, after the line it is in.
pub struct BinaryText<'a> {
    pub text: Cow<'a, str>,
    /// The parts: where each starts in the text and in the bytes.
    parts: Vec<(usize, usize, Unit)>,
}

impl<'a> BinaryText<'a> {
    /// `force_utf8` reads bytes that are neither ASCII nor UTF-8 as damaged UTF-8 instead of
    /// Windows-1252. For `wide`, see [`utf16_runs`].
    pub fn new(bytes: &'a [u8], force_utf8: bool, wide: bool) -> Self {
        let (text, unit): (Cow<str>, Unit) = if let Ok(s) = std::str::from_utf8(bytes) {
            (s.into(), Unit::Utf8)
        } else if force_utf8 {
            let mut s = String::with_capacity(bytes.len());
            for chunk in bytes.utf8_chunks() {
                s.push_str(chunk.valid());
                s.extend(chunk.invalid().iter().map(|_| char::REPLACEMENT_CHARACTER));
            }
            (s.into(), Unit::Utf8)
        } else {
            let (s, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes);
            (s, Unit::One)
        };
        let mut parts = vec![(0, 0, unit)];
        let runs = utf16_runs(bytes, wide);
        if runs.is_empty() {
            return BinaryText { text, parts };
        }
        let extra: usize = runs.iter().map(|r| r.text.len() + 1).sum();
        let mut out = String::with_capacity(text.len() + extra + 1);
        // Line feeds are the same in the bytes and in the text, so both are walked together.
        let mut ends = bytes.iter().enumerate().filter(|(_, b)| **b == b'\n');
        let mut runs = runs.into_iter().peekable();
        let mut broken = false;
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            if broken {
                parts.push((out.len(), at, unit));
                broken = false;
            }
            out.push_str(line);
            let end = ends.next().map_or(bytes.len(), |(i, _)| i);
            while let Some(run) = runs.next_if(|r| r.start <= end) {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                parts.push((out.len(), run.start, Unit::Two));
                out.push_str(&run.text);
                out.push('\n');
                broken = true;
            }
            at = end + 1;
        }
        BinaryText {
            text: Cow::Owned(out),
            parts,
        }
    }

    /// Replaces the numbers of `lines`, which are places in the text in rising order, by the
    /// places in the bytes, counted from `base`.
    pub fn locate(&self, lines: &mut [LineHit], base: u64) {
        let mut part = 0;
        let (mut from, mut at, mut unit) = self.parts[0];
        for line in lines {
            let place = usize::try_from(line.number).unwrap_or(usize::MAX);
            while let Some(next) = self.parts.get(part + 1).filter(|p| p.0 <= place) {
                (from, at, unit) = *next;
                part += 1;
            }
            // Counted on from the line before, so that each character is counted only once.
            let between = self.text.get(from..place).unwrap_or("");
            at += match unit {
                Unit::One => between.chars().count(),
                Unit::Utf8 => between.len() - 2 * between.matches('\u{FFFD}').count(),
                Unit::Two => between.encode_utf16().count() * 2,
            };
            from = place;
            line.number = base + at as u64;
        }
    }
}

/// Whether a search for `expression` has to look for the scripts of `wide` text.
pub fn needs_wide(expression: &str) -> bool {
    expression
        .encode_utf16()
        .any(|u| !in_text(u, false) && in_text(u, true))
}

fn is_data(c: char) -> bool {
    c.is_control() && c != '\t' || c == '\u{FFFD}'
}

/// Characters that end the readable text around a match in binary data.
fn ends_text(c: char) -> bool {
    is_data(c) || (c as u32 >= 0x80 && !c.is_alphabetic() && !in_text_sign(c))
}

fn in_text_sign(c: char) -> bool {
    matches!(c, '\u{2013}'..='\u{201D}')
}

/// The readable passages around the matches `spans` in a line of a binary file: where each is,
/// and the matches in it.
pub(crate) fn passages(body: &str, spans: &[(usize, usize)], max: Option<usize>) -> Vec<Passage> {
    /// Characters shown on each side of a match.
    const AROUND: usize = 160;
    let max = max.filter(|m| *m > 0).unwrap_or(usize::MAX).max(8);
    if spans.is_empty() {
        // Found for what it does not hold.
        let end = floor_boundary(body, max.min(AROUND));
        return vec![((0, end), Vec::new())];
    }
    let mut out: Vec<Passage> = Vec::new();
    for &(s, e) in spans {
        let e = floor_boundary(body, e.min(s.saturating_add(max))).max(s);
        let to = body[e..]
            .char_indices()
            .take(AROUND)
            .take_while(|(_, c)| !ends_text(*c))
            .last()
            .map_or(e, |(i, c)| e + i + c.len_utf8());
        if let Some(((from, end), places)) = out.last_mut()
            && s < *end
            && to - *from <= max
        {
            *end = to.max(*end);
            places.push((s, e));
            continue;
        }
        let from = body[..s]
            .char_indices()
            .rev()
            .take(AROUND)
            .take_while(|(_, c)| !ends_text(*c))
            .last()
            .map_or(s, |(i, _)| i);
        let from = out
            .last()
            .map_or(from, |((_, end), _)| from.max(*end).min(s));
        out.push(((from, to), vec![(s, e)]));
    }
    out
}

/// The place of a passage, and the places of the matches in it.
pub(crate) type Passage = ((usize, usize), Vec<(usize, usize)>);

/// A passage for display. Data in it that is no text is shown as dots, of the same length in
/// bytes, so that the matches stay where they are.
pub(crate) fn readable(passage: &str) -> String {
    passage
        .chars()
        .map(|c| match (is_data(c), c.len_utf8()) {
            (false, _) => c,
            (true, 1) => '.',
            (true, 2) => '·',
            (true, _) => '…',
        })
        .collect()
}

/// A search for exact bytes.
#[derive(Debug, Clone)]
pub struct HexMatcher {
    /// `None` is any byte.
    pattern: Vec<Option<u8>>,
    re: regex::bytes::Regex,
}

/// Bytes shown in one line of a listing.
pub const ROW: usize = 16;

impl HexMatcher {
    /// Reads bytes in hexadecimal: `DE AD BE EF`, `deadbeef` or `0xDE, 0xAD`; `??` is any byte.
    pub fn new(input: &str) -> Result<Self, String> {
        let mut pattern = Vec::new();
        for word in input.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-')) {
            let digits = ["0x", "0X", "\\x", "\\X"]
                .iter()
                .find_map(|p| word.strip_prefix(p))
                .unwrap_or(word);
            let digits: Vec<char> = digits.chars().collect();
            if !digits.len().is_multiple_of(2) {
                return Err(format!(
                    "'{word}' is not whole bytes: write two digits for each"
                ));
            }
            for pair in digits.as_chunks::<2>().0 {
                pattern.push(match (pair[0].to_digit(16), pair[1].to_digit(16)) {
                    (Some(a), Some(b)) => u8::try_from(a * 16 + b).ok(),
                    _ if *pair == ['?', '?'] => None,
                    _ => {
                        return Err(format!(
                            "'{word}' is not hexadecimal: write bytes as DE AD BE EF, and ?? for \
                             any byte"
                        ));
                    }
                });
            }
        }
        if pattern.iter().all(Option::is_none) {
            return Err("give at least one byte, such as DE AD BE EF".into());
        }
        if pattern.len() > 4096 {
            return Err("at most 4096 bytes can be searched for".into());
        }
        let source: String = pattern
            .iter()
            .map(|b| b.map_or_else(|| ".".to_string(), |b| format!("\\x{b:02X}")))
            .collect();
        let re = regex::bytes::RegexBuilder::new(&source)
            .unicode(false)
            .dot_matches_new_line(true)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(HexMatcher { pattern, re })
    }

    /// The number of bytes searched for.
    pub fn width(&self) -> usize {
        self.pattern.len()
    }

    /// Where the bytes are, one place after the other without overlaps.
    pub fn places<'a>(&'a self, bytes: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
        self.re.find_iter(bytes).map(|m| m.start())
    }

    /// Searches data held in memory; at most `max_lines` rows are listed. The number of a line is
    /// the place of its first byte.
    pub fn find(&self, bytes: &[u8], max_lines: usize) -> Option<TextMatch> {
        let mut search = HexSearch::new(self, max_lines);
        search.add(bytes, true);
        search.finish()
    }
}

/// Searches data that comes in pieces.
pub struct HexSearch<'a> {
    matcher: &'a HexMatcher,
    max_lines: usize,
    /// The end of the data so far that is needed again, and its place.
    held: Vec<u8>,
    at: u64,
    /// Matches before this place would overlap an earlier one.
    next: u64,
    /// The place of the last row with a match.
    row: Option<u64>,
    found: TextMatch,
}

impl<'a> HexSearch<'a> {
    pub fn new(matcher: &'a HexMatcher, max_lines: usize) -> Self {
        HexSearch {
            matcher,
            max_lines,
            held: Vec::new(),
            at: 0,
            next: 0,
            row: None,
            found: TextMatch::default(),
        }
    }

    /// Searches the next piece; `last` says that nothing follows.
    pub fn add(&mut self, piece: &[u8], last: bool) {
        let owned;
        let data: &[u8] = if self.held.is_empty() {
            piece
        } else {
            self.held.extend_from_slice(piece);
            owned = std::mem::take(&mut self.held);
            &owned
        };
        let width = self.matcher.width();
        // A match near the end waits for the bytes that are shown after it.
        let ready = if last {
            data.len()
        } else {
            data.len().saturating_sub(width + ROW)
        };
        let from = usize::try_from(self.next.saturating_sub(self.at))
            .unwrap_or(usize::MAX)
            .min(data.len());
        for place in self.matcher.places(&data[from..]) {
            let start = from + place;
            if start >= ready {
                break;
            }
            self.next = self.at + (start + width) as u64;
            self.found.hit_count += 1;
            self.list(data, start);
        }
        if !last {
            // Whole rows are kept, with the row before the first byte still to be searched.
            let keep = ready.saturating_sub(2 * ROW) / ROW * ROW;
            self.held = data[keep..].to_vec();
            self.at += keep as u64;
        }
    }

    /// Lists the rows of a match.
    fn list(&mut self, data: &[u8], start: usize) {
        let end = start + self.matcher.width();
        for row in start / ROW..=(end - 1) / ROW {
            let place = row * ROW;
            let number = self.at + place as u64;
            let (from, to) = (start.max(place) - place, end.min(place + ROW) - place);
            if self.row != Some(number) {
                self.row = Some(number);
                self.found.matched_lines += 1;
                if self.found.lines.len() < self.max_lines {
                    let bytes = &data[place..data.len().min(place + ROW)];
                    self.found.lines.push(LineHit {
                        number,
                        text: row_text(bytes),
                        spans: Vec::new(),
                        before: Vec::new(),
                        after: Vec::new(),
                    });
                }
            }
            // Rows beyond the limit are only counted.
            if let Some(line) = self.found.lines.last_mut().filter(|l| l.number == number) {
                line.spans.push((from * 3, to * 3 - 1));
            }
        }
    }

    pub fn finish(self) -> Option<TextMatch> {
        (self.found.hit_count > 0).then_some(self.found)
    }
}

/// A row of a listing: the bytes, and the same bytes as characters.
pub fn row_text(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(4 * ROW + 1);
    for i in 0..ROW {
        match bytes.get(i) {
            Some(b) => {
                let _ = write!(s, "{b:02X} ");
            }
            None => s.push_str("   "),
        }
    }
    s.push(' ');
    s.extend(bytes.iter().map(|b| match b {
        0x20..=0x7E => char::from(*b),
        _ => '.',
    }));
    s
}

/// The readable text in a binary file, with its places: characters of one byte (at least
/// `shortest` of them) and UTF-16 text.
pub fn strings(bytes: &[u8], shortest: usize, wide: bool) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = utf16_runs(bytes, wide)
        .into_iter()
        .filter(|r| r.text.chars().count() >= shortest)
        .map(|r| (r.start, r.text))
        .collect();
    let mut start = 0;
    for part in bytes.split(|b| !matches!(b, b'\t' | 0x20..=0x7E)) {
        if part.len() >= shortest.max(1) {
            out.push((start, part.iter().map(|b| char::from(*b)).collect()));
        }
        start += part.len() + 1;
    }
    out.sort_by_key(|(at, _)| *at);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{ExprType, LineConfig, TextMatchOptions, TextMatcher};

    fn le(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn be(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_be_bytes).collect()
    }

    fn texts(bytes: &[u8], wide: bool) -> Vec<String> {
        utf16_runs(bytes, wide)
            .into_iter()
            .map(|r| r.text)
            .collect()
    }

    #[test]
    fn utf16_in_both_orders_at_any_place() {
        for word in ["needle", "Über uns", "مرحبا", "Привет мир"] {
            for text in [le(word), be(word)] {
                for before in [&b"\x01\x02"[..], b"\x01\x02\x03", b"\0\0", b"\0\0\0", b""] {
                    for after in [&b"\0\0"[..], b"\0\0\0\0\0", b"\xFF\xFE", b""] {
                        let data = [before, &text, after].concat();
                        let found = texts(&data, false);
                        assert!(
                            found.iter().any(|t| t.contains(word)),
                            "{word} in {data:02X?}: {found:?}"
                        );
                        // Latin text with zeros around it, as usual: only one reading is left.
                        if word == "needle"
                            && before.last().is_none_or(|b| *b == 0)
                            && after != b"\xFF\xFE"
                        {
                            assert_eq!(found.len(), 1, "{data:02X?}: {found:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_usual_byte_order_wins_when_both_end_alike() {
        // The four bytes in front are two letters when read with the high byte first.
        let data = [&b"\x95\x04\x34\x04\0\0"[..], &le("Planted"), b"\0\0"].concat();
        let runs = utf16_runs(&data, false);
        let last = runs.last().unwrap();
        assert_eq!((last.start, last.text.as_str()), (6, "Planted"));
        assert_eq!(runs[0].text, "\u{434}\u{400}");
        // With the high byte first and other data behind, the last letter is not lost.
        let data = [&b"\0\0"[..], &be("needle"), b"\xFF\xFE"].concat();
        assert!(texts(&data, false).iter().any(|t| t == "needle"));
    }

    #[test]
    fn quick_and_thorough_ways_agree() {
        // Made-up data with many zeros, small numbers and letters.
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed >> 24
        };
        for size in [4, 5, 63, 64, 65, 66, 67, 130, 40_000] {
            let data: Vec<u8> = (0..size)
                .map(|_| match next() % 8 {
                    0..3 => 0,
                    3 => (next() % 8) as u8,
                    4 | 5 => b'a' + (next() % 26) as u8,
                    _ => next() as u8,
                })
                .collect();
            let found = |quick: bool| {
                let mut out = Vec::new();
                let mut add = |s: Span| {
                    // Pieces only of rare Latin letters are left to the thorough way.
                    let rare = |u: u16| matches!(u >> 8, 1 | 2 | 0x20);
                    let units: Vec<u16> = units(&data, s).collect();
                    let usual = units
                        .windows(2)
                        .any(|w| w[0] >> 8 == w[1] >> 8 && !rare(w[0]));
                    if usual && letters(&data, s, false) > 0 {
                        out.push(s);
                    }
                };
                if quick {
                    likely_spans(&data, &mut add);
                } else {
                    every_span(&data, false, &mut add);
                }
                out.sort_unstable();
                out
            };
            assert_eq!(found(true), found(false), "{size} bytes");
        }
    }

    #[test]
    fn utf16_of_other_scripts_only_when_wanted() {
        let data = [&b"\x01\0\0"[..], &le("検索"), b"\0\0"].concat();
        assert!(texts(&data, false).is_empty());
        assert!(texts(&data, true).iter().any(|t| t.contains("検索")));
        assert!(needs_wide("検索"));
        assert!(!needs_wide("naïve مرحبا"));
    }

    #[test]
    fn plain_text_and_short_data_have_no_utf16() {
        assert!(utf16_runs(b"a b c d & e & f\r\nplain text", false).is_empty());
        for n in 0..6 {
            let _ = utf16_runs(&vec![0x20; n], true);
        }
        assert!(utf16_runs(b"", false).is_empty());
    }

    #[test]
    fn utf16_lines_follow_the_line_they_are_in() {
        let data = [&b"\0one\n\0"[..], &le("wide"), b"\0\0\nthree"].concat();
        let b = BinaryText::new(&data, false, false);
        let lines: Vec<&str> = b.text.lines().collect();
        assert_eq!(lines[0], "\0one");
        assert_eq!(lines[2], "wide");
        assert_eq!(lines[3], "three");
    }

    fn matcher(text: &str, ty: ExprType) -> TextMatcher {
        TextMatcher::new(text, ty, &TextMatchOptions::default(), None).unwrap()
    }

    const BINARY: LineConfig = LineConfig {
        cr_line_ends: false,
        max_lines: 100,
        context: 2,
        max_line_chars: Some(5000),
        first_line_number: 1,
        binary: true,
    };

    #[test]
    fn matches_have_the_place_in_the_file() {
        let word = "needle";
        let mut data = Vec::new();
        let mut places = Vec::new();
        // Characters of one, two and three bytes in the text; with and without line ends.
        let fill: [&[u8]; 5] = [
            b"\x01\x80\x99\xE9",
            b"\n",
            b"\0\0ab\0",
            b"\xC3\xA9\0",
            b"\r\n\n",
        ];
        for n in 0..200usize {
            for k in 0..n % 7 {
                data.extend_from_slice(fill[(n * 3 + k * 5) % fill.len()]);
            }
            data.extend_from_slice(b"\0\0");
            places.push(data.len() as u64);
            match n % 3 {
                0 => data.extend(le(word)),
                1 => data.extend(be(word)),
                _ => data.extend_from_slice(word.as_bytes()),
            }
            data.extend_from_slice(b"\0\0\x02");
        }
        let cfg = LineConfig {
            max_lines: usize::MAX,
            ..BINARY
        };
        for force_utf8 in [false, true] {
            let b = BinaryText::new(&data, force_utf8, false);
            let mut r = matcher(word, ExprType::Boolean)
                .find(&b.text, &cfg)
                .unwrap();
            b.locate(&mut r.lines, 1000);
            let mut found: Vec<u64> = Vec::new();
            for l in &r.lines {
                assert_eq!(l.spans.len(), 1, "{l:?}");
                assert_eq!(&l.text[l.spans[0].0..l.spans[0].1], word);
                found.push(l.number - 1000);
            }
            found.sort_unstable();
            assert_eq!(found.len(), places.len());
            for (n, (found, place)) in found.iter().zip(&places).enumerate() {
                // With the high byte first, the place can be that of the letter's low byte.
                let more = found.checked_sub(*place);
                assert!(
                    more == Some(0) || n % 3 == 1 && more == Some(1),
                    "{n}: {found} {place}"
                );
            }
        }
    }

    #[test]
    fn matches_in_binary_text_are_shown_readably() {
        let body = "\u{1}\u{2}junk\0a needle, needle here\0\u{3}more\u{7}needle\u{1}";
        let r = matcher("needle", ExprType::Boolean)
            .find(body, &BINARY)
            .unwrap();
        assert_eq!((r.hit_count, r.matched_lines, r.lines.len()), (3, 2, 2));
        assert_eq!(r.lines[0].text, "a needle, needle here");
        assert_eq!((r.lines[0].number, r.lines[0].spans.len()), (9, 2));
        assert_eq!(r.lines[1].text, "needle");
        assert!(r.lines[0].before.is_empty());
        // A match of everything is cut, and other data in it becomes dots.
        let long = format!("\u{1}a\0{}", "é\u{1}".repeat(9000));
        let r = matcher("a\\x00.*", ExprType::Regex)
            .find(&long, &BINARY)
            .unwrap();
        let l = &r.lines[0];
        assert!(l.text.starts_with("a.é.é"));
        assert!(l.text.len() < 5700, "{}", l.text.len());
        // Found for what it does not hold.
        let r = matcher("NOT x", ExprType::Boolean)
            .find("ab\0c", &BINARY)
            .unwrap();
        assert_eq!(
            (r.lines[0].text.as_str(), r.lines[0].spans.len()),
            ("ab.c", 0)
        );
    }

    #[test]
    fn hex_notations_and_mistakes() {
        for s in [
            "DE AD BE EF",
            "deadbeef",
            "0xDE,0xAD, 0xBE 0xEF",
            "\\xDE \\xAD be:ef",
        ] {
            let m = HexMatcher::new(s).unwrap();
            assert_eq!(m.pattern, [0xDE, 0xAD, 0xBE, 0xEF].map(Some), "{s}");
        }
        for s in ["", "  ", "DE A", "XY", "??", "DE ?A"] {
            assert!(HexMatcher::new(s).is_err(), "{s}");
        }
    }

    #[test]
    fn every_byte_value_can_be_found() {
        let data: Vec<u8> = (0..=255).collect();
        for b in 0..=255u8 {
            let r = HexMatcher::new(&format!("{b:02X}"))
                .unwrap()
                .find(&data, 10)
                .unwrap();
            assert_eq!((r.hit_count, r.matched_lines), (1, 1));
            let l = &r.lines[0];
            assert_eq!(l.number, u64::from(b) / 16 * 16);
            assert_eq!(l.text[l.spans[0].0..l.spans[0].1], format!("{b:02X}"));
        }
        let r = HexMatcher::new("80 ?? 82")
            .unwrap()
            .find(&data, 10)
            .unwrap();
        assert_eq!(r.hit_count, 1);
        // Across two rows of the listing.
        let r = HexMatcher::new("0F 10 11")
            .unwrap()
            .find(&data, 10)
            .unwrap();
        assert_eq!((r.hit_count, r.matched_lines, r.lines.len()), (1, 2, 2));
        assert_eq!(
            &r.lines[1].text[r.lines[1].spans[0].0..r.lines[1].spans[0].1],
            "10 11"
        );
    }

    #[test]
    fn pieces_give_the_same_as_the_whole() {
        let mut data = vec![0u8; 1000];
        for at in [0, 15, 97, 98, 300, 511, 640, 997] {
            data[at] = 7;
            data[at + 1] = 7;
            data[at + 2] = 9;
        }
        for pattern in ["07", "07 07", "07 ?? 09", "00 00 00", "09 00", "07 09"] {
            let m = HexMatcher::new(pattern).unwrap();
            for limit in [3, usize::MAX] {
                let whole = m.find(&data, limit);
                for size in [1, 7, 16, 33, 100, 999] {
                    let mut s = HexSearch::new(&m, limit);
                    for piece in data.chunks(size) {
                        s.add(piece, false);
                    }
                    s.add(&[], true);
                    assert_eq!(s.finish(), whole, "{pattern} in pieces of {size}");
                }
            }
        }
    }

    #[test]
    fn strings_with_their_places() {
        let data = [&b"\x01\x02ab\0longer\0\0"[..], &le("wide text"), b"\0\0"].concat();
        assert_eq!(
            strings(&data, 4, false),
            vec![(5, "longer".to_string()), (13, "wide text".to_string())]
        );
        assert!(row_text(b"AB\0").starts_with("41 42 00 "));
        assert_eq!(row_text(b"AB\0").len(), 3 * ROW + 1 + 3);
    }
}
