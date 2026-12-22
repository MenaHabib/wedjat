// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! RTF to text: control words are interpreted for paragraphs, tabs, special characters,
//! hexadecimal (in the code page of the document or font) and Unicode escapes; destinations such as font tables,
//! pictures and other ignorable groups are skipped.

use encoding_rs::{Encoding, WINDOWS_1252};
use std::collections::HashMap;

/// Destinations whose content is not document text.
const SKIP: [&str; 18] = [
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "themedata",
    "colorschememapping",
    "datastore",
    "latentstyles",
    "listtable",
    "listoverridetable",
    "rsidtbl",
    "generator",
    "xmlnstbl",
    "filetbl",
    "revtbl",
    "bkmkstart",
];

#[derive(Clone, Copy)]
struct State {
    skip: bool,
    /// Characters to drop after a `\u` escape (`\ucN`).
    uc: usize,
    /// Inside the font table.
    fonts: bool,
    font: i64,
}

/// The encoding of a Windows code page, as documents and messages name it.
pub fn code_page(n: i64) -> Option<&'static Encoding> {
    let label = match n {
        874 | 1250..=1258 => format!("windows-{n}"),
        932 => "shift_jis".into(),
        936 => "gbk".into(),
        949 => "euc-kr".into(),
        950 => "big5".into(),
        10000 => "macintosh".into(),
        866 => "ibm866".into(),
        28591..=28606 => format!("iso-8859-{}", n - 28590),
        20127 => "us-ascii".into(),
        20866 => "koi8-r".into(),
        50220..=50222 => "iso-2022-jp".into(),
        51932 => "euc-jp".into(),
        51949 => "euc-kr".into(),
        54936 => "gb18030".into(),
        65001 => "utf-8".into(),
        _ => return None,
    };
    Encoding::for_label(label.as_bytes())
}

/// The encoding of a font's character set (`\fcharsetN`).
fn charset(n: i64) -> Option<&'static Encoding> {
    code_page(match n {
        0 => 1252,
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

/// Text put together from bytes and characters. Characters of East Asian code pages take two
/// bytes, and those outside the basic plane two Unicode escapes.
#[derive(Default)]
struct Output {
    text: String,
    bytes: Vec<u8>,
    encoding: Option<&'static Encoding>,
    high: Option<u16>,
}

impl Output {
    fn flush(&mut self) {
        if !self.bytes.is_empty() {
            let encoding = self.encoding.unwrap_or(WINDOWS_1252);
            self.text
                .push_str(&encoding.decode_without_bom_handling(&self.bytes).0);
            self.bytes.clear();
        }
        self.high = None;
    }

    fn push(&mut self, s: &str) {
        self.flush();
        self.text.push_str(s);
    }

    fn push_bytes(&mut self, bytes: &[u8], encoding: &'static Encoding) {
        if self.encoding != Some(encoding) || self.high.is_some() {
            self.flush();
            self.encoding = Some(encoding);
        }
        self.bytes.extend_from_slice(bytes);
    }

    fn push_unit(&mut self, unit: u16) {
        let high = self.high.take();
        self.flush();
        if (0xD800..0xDC00).contains(&unit) {
            self.high = Some(unit);
            return;
        }
        let units = high.into_iter().chain([unit]);
        self.text
            .extend(char::decode_utf16(units).filter_map(Result::ok));
    }
}

/// Converts RTF bytes to text.
pub fn to_text(bytes: &[u8]) -> String {
    let mut out = Output::default();
    let mut stack: Vec<State> = Vec::new();
    let mut st = State {
        skip: false,
        uc: 1,
        fonts: false,
        font: -1,
    };
    let mut document = WINDOWS_1252;
    let mut fonts: HashMap<i64, &'static Encoding> = HashMap::new();
    let mut pending_skip = 0usize;
    let mut i = 0;
    let push = |out: &mut Output, st: &State, s: &str| {
        if !st.skip {
            out.push(s);
        }
    };
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'{' => {
                stack.push(st);
                i += 1;
            }
            b'}' => {
                st = stack.pop().unwrap_or(st);
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = bytes.get(i) else { break };
                if c == b'\'' {
                    // \'hh: a byte in the document code page.
                    let hex = bytes
                        .get(i + 1..i + 3)
                        .and_then(|h| std::str::from_utf8(h).ok());
                    if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                        if pending_skip > 0 {
                            pending_skip -= 1;
                        } else if !st.skip {
                            out.push_bytes(&[v], fonts.get(&st.font).copied().unwrap_or(document));
                        }
                    }
                    i += 3;
                    continue;
                }
                if c == b'*' {
                    st.skip = true;
                    i += 1;
                    continue;
                }
                if !c.is_ascii_alphabetic() {
                    match c {
                        b'~' => push(&mut out, &st, " "),
                        b'_' => push(&mut out, &st, "-"),
                        b'\\' | b'{' | b'}' => push(&mut out, &st, &(c as char).to_string()),
                        b'\n' | b'\r' => push(&mut out, &st, "\n"),
                        _ => {}
                    }
                    i += 1;
                    continue;
                }
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = std::str::from_utf8(&bytes[start..i]).unwrap_or_default();
                let num_start = i;
                if i < bytes.len() && (bytes[i] == b'-' || bytes[i].is_ascii_digit()) {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let param: Option<i64> = std::str::from_utf8(&bytes[num_start..i])
                    .ok()
                    .and_then(|s| s.parse().ok());
                if i < bytes.len() && bytes[i] == b' ' {
                    i += 1;
                }
                match word {
                    "par" | "line" | "sect" | "page" | "row" => push(&mut out, &st, "\n"),
                    "tab" | "cell" => push(&mut out, &st, "\t"),
                    "emdash" => push(&mut out, &st, "—"),
                    "endash" => push(&mut out, &st, "–"),
                    "bullet" => push(&mut out, &st, "•"),
                    "lquote" => push(&mut out, &st, "‘"),
                    "rquote" => push(&mut out, &st, "’"),
                    "ldblquote" => push(&mut out, &st, "“"),
                    "rdblquote" => push(&mut out, &st, "”"),
                    "uc" => st.uc = param.unwrap_or(1).max(0) as usize,
                    "u" => {
                        if let Some(n) = param {
                            let code = if n < 0 { n + 65536 } else { n };
                            if !st.skip
                                && let Ok(unit) = u16::try_from(code)
                            {
                                out.push_unit(unit);
                            }
                            pending_skip = st.uc;
                        }
                    }
                    "ansicpg" => {
                        if let Some(e) = param.and_then(code_page) {
                            document = e;
                        }
                    }
                    "f" => st.font = param.unwrap_or(-1),
                    "fcharset" if st.fonts => {
                        if let Some(e) = param.and_then(charset) {
                            fonts.insert(st.font, e);
                        }
                    }
                    w if SKIP.contains(&w) => {
                        st.skip = true;
                        st.fonts = w == "fonttbl";
                    }
                    _ => {}
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                if pending_skip > 0 {
                    pending_skip -= 1;
                } else if !st.skip {
                    // Plain text runs: copy until the next special character.
                    let start = i;
                    while i < bytes.len()
                        && !matches!(bytes[i], b'\\' | b'{' | b'}' | b'\r' | b'\n')
                    {
                        i += 1;
                    }
                    out.push_bytes(
                        &bytes[start..i],
                        fonts.get(&st.font).copied().unwrap_or(document),
                    );
                    continue;
                }
                i += 1;
            }
        }
    }
    out.flush();
    out.text
}

#[cfg(test)]
mod tests {
    use super::to_text;

    #[test]
    fn rtf_text() {
        let rtf =
            br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\*\generator Writer;}\f0 Hello \b world\b0\par
Caf\'e9 costs \u8364?5\tab net\par{\pict 0123abcd}End}";
        let t = to_text(rtf);
        assert!(t.starts_with("Hello world\n"), "{t:?}");
        assert!(t.contains("Café costs €5\tnet\n"), "{t:?}");
        assert!(t.contains("End"));
        assert!(!t.contains("Arial") && !t.contains("Writer") && !t.contains("0123abcd"));
    }

    #[test]
    fn code_pages_and_fonts() {
        assert_eq!(
            to_text(br"{\rtf1\ansi\ansicpg1251 \'cf\'f0\'e8\'e2\'e5\'f2}"),
            "Привет"
        );
        // The font says Arabic, the document Western European.
        let rtf = br"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0\fcharset0 A;}{\f1\fcharset178 B;}}
\f0 caf\'e9 {\f1 \'e3\'d5\'d1} end\'e9}";
        assert_eq!(to_text(rtf), "café مصر endé");
        // Two bytes per character, and one outside the basic plane.
        assert_eq!(to_text(br"{\rtf1\ansicpg932 \'93\'fa\'96\'7b}"), "日本");
        assert_eq!(to_text(br"{\rtf1\uc1 a\u-10179?\u-8704?b}"), "a😀b");
    }
}
