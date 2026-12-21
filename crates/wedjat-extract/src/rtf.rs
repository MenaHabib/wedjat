// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! RTF to text: control words are interpreted for paragraphs, tabs, special characters,
//! hexadecimal (code page 1252) and Unicode escapes; destinations such as font tables,
//! pictures and other ignorable groups are skipped.

use encoding_rs::WINDOWS_1252;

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
}

/// Converts RTF bytes to text.
pub fn to_text(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut stack: Vec<State> = Vec::new();
    let mut st = State { skip: false, uc: 1 };
    let mut pending_skip = 0usize;
    let mut i = 0;
    let push = |out: &mut String, st: &State, s: &str| {
        if !st.skip {
            out.push_str(s);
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
                        } else {
                            let byte = [v];
                            let (s, _, _) = WINDOWS_1252.decode(&byte);
                            push(&mut out, &st, &s);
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
                            if let Some(ch) = u32::try_from(code).ok().and_then(char::from_u32) {
                                push(&mut out, &st, &ch.to_string());
                            }
                            pending_skip = st.uc;
                        }
                    }
                    w if SKIP.contains(&w) => st.skip = true,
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
                    let (s, _, _) = WINDOWS_1252.decode(&bytes[start..i]);
                    out.push_str(&s);
                    continue;
                }
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::to_text;

    #[test]
    fn rtf_text() {
        let rtf =
            br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\*\generator Writer;}\f0 Hello \b world\b0\par
Caf\'e9 costs \u8364?5\tnet\par{\pict 0123abcd}End}";
        let t = to_text(rtf);
        assert!(t.starts_with("Hello world\n"), "{t:?}");
        assert!(t.contains("Café costs €5\tnet\n"), "{t:?}");
        assert!(t.contains("End"));
        assert!(!t.contains("Arial") && !t.contains("Writer") && !t.contains("0123abcd"));
    }
}
