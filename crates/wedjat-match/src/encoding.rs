// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Decoding file bytes into text.
//!
//! Order of detection: byte-order mark (UTF-8, UTF-16LE, UTF-16BE), XML encoding declaration,
//! UTF-16 without a mark (recognised by the zero bytes of mostly Latin text), valid UTF-8, a forced UTF-8 default for configured file types, and finally Windows-1252.
//! Windows-1252 maps every byte to a character, so binary files can still be searched for
//! ASCII text.

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};
use std::borrow::Cow;

/// Decoded text and the name of the encoding that was used.
#[derive(Debug)]
pub struct Decoded<'a> {
    pub text: Cow<'a, str>,
    pub encoding: &'static str,
}

/// How many leading bytes are inspected for binary content.
pub const BINARY_SNIFF_LEN: usize = 8192;

/// Whether the data looks binary: it has a NUL byte near the start and is not UTF-16 text.
pub fn is_binary(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(&[0xFE, 0xFF])
        || unmarked_utf16(bytes).is_some()
    {
        return false;
    }
    bytes[..bytes.len().min(BINARY_SNIFF_LEN)].contains(&0)
}

/// UTF-16 text without a byte-order mark: nearly every second byte is zero, always on the same
/// side, and the characters are printable.
fn unmarked_utf16(bytes: &[u8]) -> Option<&'static Encoding> {
    let head = &bytes[..bytes.len().min(4096) & !1];
    if head.len() < 8 {
        return None;
    }
    let units = head.len() / 2;
    let zeros = |side: usize| {
        head.iter()
            .skip(side)
            .step_by(2)
            .filter(|b| **b == 0)
            .count()
    };
    let (first, second) = (zeros(0), zeros(1));
    let (enc, big) = if second * 10 >= units * 7 && first == 0 {
        (UTF_16LE, false)
    } else if first * 10 >= units * 7 && second == 0 {
        (UTF_16BE, true)
    } else {
        return None;
    };
    let odd = head
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            if big {
                u16::from_be_bytes(*p)
            } else {
                u16::from_le_bytes(*p)
            }
        })
        .filter(|u| (*u < 0x20 && !matches!(u, 9 | 10 | 12 | 13)) || (0x7F..0xA0).contains(u))
        .count();
    (odd * 50 <= units).then_some(enc)
}

/// The encoding a text starting with `head` declares or shows (byte-order mark, XML
/// declaration, UTF-16), for decoding it in pieces. `None` when each piece can be decoded
/// with [`decode`]. Also returns the length of the byte-order mark.
pub fn declared(head: &[u8]) -> Option<(&'static Encoding, usize)> {
    if let Some((enc, len)) = Encoding::for_bom(head) {
        return (enc != UTF_8).then_some((enc, len));
    }
    xml_declared_encoding(head)
        .filter(|e| *e != UTF_8)
        .or_else(|| unmarked_utf16(head))
        .map(|e| (e, 0))
}

/// Decodes `bytes` into text. `force_utf8` treats undeclared, invalid UTF-8 as (lossy) UTF-8
/// instead of Windows-1252.
pub fn decode(bytes: &[u8], force_utf8: bool) -> Decoded<'_> {
    if let Some((enc, bom_len)) = Encoding::for_bom(bytes) {
        let (text, _) = enc.decode_without_bom_handling(&bytes[bom_len..]);
        return Decoded {
            text,
            encoding: enc.name(),
        };
    }
    if let Some(enc) = xml_declared_encoding(bytes)
        && enc != UTF_8
    {
        let (text, _) = enc.decode_without_bom_handling(bytes);
        return Decoded {
            text,
            encoding: enc.name(),
        };
    }
    if let Some(enc) = unmarked_utf16(bytes) {
        let (text, _) = enc.decode_without_bom_handling(bytes);
        return Decoded {
            text,
            encoding: enc.name(),
        };
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return Decoded {
            text: Cow::Borrowed(s),
            encoding: UTF_8.name(),
        };
    }
    if force_utf8 {
        return Decoded {
            text: String::from_utf8_lossy(bytes),
            encoding: UTF_8.name(),
        };
    }
    let (text, _) = WINDOWS_1252.decode_without_bom_handling(bytes);
    Decoded {
        text,
        encoding: WINDOWS_1252.name(),
    }
}

fn xml_declared_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    // UTF-16 XML without a BOM starts with "<\0?\0" or "\0<\0?".
    if bytes.starts_with(b"<\0?\0") {
        return Some(UTF_16LE);
    }
    if bytes.starts_with(b"\0<\0?") {
        return Some(UTF_16BE);
    }
    if !bytes.starts_with(b"<?xml") {
        return None;
    }
    let head = &bytes[..bytes.len().min(256)];
    let end = head.windows(2).position(|w| w == b"?>")?;
    let decl = std::str::from_utf8(&head[..end]).ok()?;
    let pos = decl.find("encoding")?;
    let rest = decl[pos + "encoding".len()..]
        .trim_start()
        .strip_prefix('=')?
        .trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    let label = &value[..value.find(quote)?];
    Encoding::for_label(label.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_plain_and_bom() {
        assert_eq!(decode("héllo".as_bytes(), false).text, "héllo");
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice("x".as_bytes());
        assert_eq!(decode(&b, false).text, "x");
    }

    #[test]
    fn utf16_boms() {
        let le: Vec<u8> = [0xFF, 0xFE, b'h', 0, b'i', 0].to_vec();
        assert_eq!(decode(&le, false).text, "hi");
        let be: Vec<u8> = [0xFE, 0xFF, 0, b'h', 0, b'i'].to_vec();
        assert_eq!(decode(&be, false).text, "hi");
        assert!(!is_binary(&le));
    }

    #[test]
    fn utf16_without_mark() {
        let le: Vec<u8> = "needle in text\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(decode(&le, false).text, "needle in text\r\n");
        assert!(!is_binary(&le));
        // Small little-endian numbers are data, not text.
        let nums: Vec<u8> = (0..64u16).flat_map(u16::to_le_bytes).collect();
        assert!(is_binary(&nums));
    }

    #[test]
    fn xml_declaration() {
        let mut b = b"<?xml version='1.0' encoding='ISO-8859-1'?><a>".to_vec();
        b.push(0xE9);
        b.extend_from_slice(b"</a>");
        let d = decode(&b, false);
        assert!(d.text.contains("<a>\u{e9}</a>"));
    }

    #[test]
    fn fallbacks() {
        let bytes = [b'c', b'a', b'f', 0xE9];
        assert_eq!(decode(&bytes, false).text, "caf\u{e9}");
        assert_eq!(decode(&bytes, true).text, "caf\u{fffd}");
        assert!(is_binary(b"MZ\0\0abc"));
        assert!(!is_binary(b"plain"));
    }
}
