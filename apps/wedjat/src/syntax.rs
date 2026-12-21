// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! A small, fast colouring of source code for the viewer: comments, strings, numbers and
//! keywords for common languages, and tags for markup. It is line-based with the state of
//! block comments carried from line to line.

use egui::Color32;

/// What a coloured span is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Comment,
    Str,
    Number,
    Keyword,
    Tag,
}

impl Token {
    pub fn color(self, dark: bool) -> Color32 {
        match (self, dark) {
            (Token::Comment, true) => Color32::from_rgb(120, 132, 150),
            (Token::Comment, false) => Color32::from_rgb(110, 118, 130),
            (Token::Str, true) => Color32::from_rgb(152, 200, 120),
            (Token::Str, false) => Color32::from_rgb(40, 120, 40),
            (Token::Number, true) => Color32::from_rgb(230, 160, 100),
            (Token::Number, false) => Color32::from_rgb(170, 80, 10),
            (Token::Keyword, true) => Color32::from_rgb(130, 170, 255),
            (Token::Keyword, false) => Color32::from_rgb(30, 80, 200),
            (Token::Tag, true) => Color32::from_rgb(230, 120, 150),
            (Token::Tag, false) => Color32::from_rgb(170, 30, 80),
        }
    }
}

/// A coloured byte range of a line.
pub type Span = (usize, usize, Token);

pub struct Lang {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
    keywords: &'static [&'static str],
    ignore_case: bool,
    markup: bool,
}

const C_LIKE: &[&str] = &[
    "auto",
    "break",
    "case",
    "char",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "register",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "typedef",
    "union",
    "unsigned",
    "void",
    "volatile",
    "while",
    "class",
    "namespace",
    "template",
    "typename",
    "public",
    "private",
    "protected",
    "virtual",
    "override",
    "new",
    "delete",
    "this",
    "true",
    "false",
    "nullptr",
    "using",
    "try",
    "catch",
    "throw",
    "bool",
    "constexpr",
    "noexcept",
    "operator",
    "friend",
];
const RUST: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while", "Some", "None", "Ok", "Err",
];
const CSHARP_JAVA: &[&str] = &[
    "abstract",
    "as",
    "base",
    "bool",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "foreach",
    "if",
    "implements",
    "import",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "override",
    "package",
    "private",
    "protected",
    "public",
    "readonly",
    "return",
    "sealed",
    "short",
    "static",
    "string",
    "struct",
    "super",
    "switch",
    "this",
    "throw",
    "throws",
    "true",
    "try",
    "using",
    "var",
    "virtual",
    "void",
    "while",
    "async",
    "await",
    "record",
];
const JS: &[&str] = &[
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "of",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "yield",
];
const PYTHON: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "False", "finally", "for", "from", "global", "if", "import", "in", "is",
    "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True", "try", "while",
    "with", "yield", "self",
];
const GO: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "false",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "map",
    "nil",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "true",
    "type",
    "var",
];
const SHELL: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "in", "function", "return", "local", "export", "echo", "exit", "set", "unset", "readonly",
];
const POWERSHELL: &[&str] = &[
    "begin",
    "break",
    "catch",
    "class",
    "continue",
    "data",
    "do",
    "dynamicparam",
    "else",
    "elseif",
    "end",
    "enum",
    "exit",
    "filter",
    "finally",
    "for",
    "foreach",
    "function",
    "if",
    "in",
    "param",
    "process",
    "return",
    "switch",
    "throw",
    "trap",
    "try",
    "until",
    "while",
];
const SQL: &[&str] = &[
    "select",
    "from",
    "where",
    "and",
    "or",
    "not",
    "insert",
    "into",
    "values",
    "update",
    "set",
    "delete",
    "create",
    "table",
    "drop",
    "alter",
    "index",
    "view",
    "join",
    "left",
    "right",
    "inner",
    "outer",
    "on",
    "group",
    "by",
    "order",
    "having",
    "as",
    "distinct",
    "union",
    "all",
    "null",
    "is",
    "like",
    "in",
    "between",
    "case",
    "when",
    "then",
    "else",
    "end",
    "primary",
    "key",
    "foreign",
    "references",
    "limit",
    "exists",
];
const LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in",
    "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];
const RUBY: &[&str] = &[
    "begin", "break", "case", "class", "def", "do", "else", "elsif", "end", "ensure", "false",
    "for", "if", "in", "module", "next", "nil", "not", "or", "and", "redo", "rescue", "retry",
    "return", "self", "super", "then", "true", "unless", "until", "when", "while", "yield",
];
const PHP: &[&str] = &[
    "abstract",
    "and",
    "array",
    "as",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "echo",
    "else",
    "elseif",
    "extends",
    "false",
    "final",
    "for",
    "foreach",
    "function",
    "if",
    "implements",
    "interface",
    "namespace",
    "new",
    "null",
    "or",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "switch",
    "throw",
    "true",
    "try",
    "use",
    "while",
];
const DATA: &[&str] = &["true", "false", "null", "yes", "no", "on", "off"];

const fn lang(
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
    keywords: &'static [&'static str],
) -> Lang {
    Lang {
        line_comments,
        block_comment,
        quotes,
        keywords,
        ignore_case: false,
        markup: false,
    }
}

static L_C: Lang = lang(&["//"], Some(("/*", "*/")), &['"', '\''], C_LIKE);
static L_RUST: Lang = lang(&["//"], Some(("/*", "*/")), &['"'], RUST);
static L_CS: Lang = lang(&["//"], Some(("/*", "*/")), &['"', '\''], CSHARP_JAVA);
static L_JS: Lang = lang(&["//"], Some(("/*", "*/")), &['"', '\'', '`'], JS);
static L_PY: Lang = lang(&["#"], None, &['"', '\''], PYTHON);
static L_GO: Lang = lang(&["//"], Some(("/*", "*/")), &['"', '\'', '`'], GO);
static L_SH: Lang = lang(&["#"], None, &['"', '\''], SHELL);
static L_PS: Lang = Lang {
    ignore_case: true,
    ..lang(&["#"], Some(("<#", "#>")), &['"', '\''], POWERSHELL)
};
static L_SQL: Lang = Lang {
    ignore_case: true,
    ..lang(&["--"], Some(("/*", "*/")), &['\''], SQL)
};
static L_LUA: Lang = lang(&["--"], Some(("--[[", "]]")), &['"', '\''], LUA);
static L_RUBY: Lang = lang(&["#"], None, &['"', '\''], RUBY);
static L_PHP: Lang = lang(&["//", "#"], Some(("/*", "*/")), &['"', '\''], PHP);
static L_DATA: Lang = lang(&["#", ";"], None, &['"', '\''], DATA);
static L_JSON: Lang = lang(&[], None, &['"'], DATA);
static L_CSS: Lang = lang(&[], Some(("/*", "*/")), &['"', '\''], &[]);
static L_MARKUP: Lang = Lang {
    markup: true,
    ..lang(&[], Some(("<!--", "-->")), &['"', '\''], &[])
};

/// The language of a file, from its name.
pub fn lang_for(name: &str) -> Option<&'static Lang> {
    let lower = name.to_ascii_lowercase();
    let ext = std::path::Path::new(&lower)
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(match ext.as_str() {
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" | "m" | "mm" => &L_C,
        "rs" => &L_RUST,
        "cs" | "java" | "kt" | "kts" | "scala" | "swift" | "dart" => &L_CS,
        "js" | "mjs" | "cjs" | "jsx" | "ts" | "tsx" => &L_JS,
        "py" | "pyw" => &L_PY,
        "go" => &L_GO,
        "sh" | "bash" | "zsh" | "ksh" => &L_SH,
        "ps1" | "psm1" | "psd1" => &L_PS,
        "sql" => &L_SQL,
        "lua" => &L_LUA,
        "rb" => &L_RUBY,
        "php" => &L_PHP,
        "toml" | "ini" | "cfg" | "conf" | "yaml" | "yml" | "properties" => &L_DATA,
        "json" => &L_JSON,
        "css" | "scss" | "less" => &L_CSS,
        "xml" | "html" | "htm" | "xhtml" | "svg" | "xaml" | "csproj" | "vbproj" | "props"
        | "targets" | "plist" | "config" => &L_MARKUP,
        _ => match lower.as_str() {
            "makefile" | "dockerfile" => &L_SH,
            _ => return None,
        },
    })
}

/// Colours every line. Lines longer than `max_line` bytes are left plain.
pub fn colour(lines: &[String], lang: &Lang, max_line: usize) -> Vec<Vec<Span>> {
    let mut in_block = false;
    lines
        .iter()
        .map(|line| {
            if line.len() > max_line {
                return Vec::new();
            }
            colour_line(line, lang, &mut in_block)
        })
        .collect()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn colour_line(line: &str, lang: &Lang, in_block: &mut bool) -> Vec<Span> {
    let mut spans = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_tag = false;
    while i < line.len() {
        if !line.is_char_boundary(i) {
            i += 1;
            continue;
        }
        let rest = &line[i..];
        if let Some((open, close)) = lang.block_comment {
            let body_from = if *in_block {
                Some(i)
            } else if rest.starts_with(open) {
                Some(i + open.len())
            } else {
                None
            };
            if let Some(from) = body_from {
                let end = match line[from..].find(close) {
                    Some(p) => {
                        *in_block = false;
                        from + p + close.len()
                    }
                    None => {
                        *in_block = true;
                        line.len()
                    }
                };
                spans.push((i, end, Token::Comment));
                i = end;
                continue;
            }
        }
        if lang.line_comments.iter().any(|c| rest.starts_with(c)) && !in_tag {
            spans.push((i, line.len(), Token::Comment));
            break;
        }
        let c = rest.chars().next().unwrap_or(' ');
        if lang.quotes.contains(&c) && (!lang.markup || in_tag) {
            let mut j = i + c.len_utf8();
            let mut escaped = false;
            while j < line.len() {
                let d = line[j..].chars().next().unwrap_or(' ');
                j += d.len_utf8();
                if escaped {
                    escaped = false;
                } else if d == '\\' && !lang.markup {
                    escaped = true;
                } else if d == c {
                    break;
                }
            }
            spans.push((i, j, Token::Str));
            i = j;
            continue;
        }
        if lang.markup {
            if c == '<' {
                let mut j = i + 1;
                while j < line.len()
                    && (is_word(bytes[j] as char)
                        || matches!(bytes[j], b'/' | b'?' | b'!' | b':' | b'-' | b'.'))
                {
                    j += 1;
                }
                spans.push((i, j, Token::Tag));
                in_tag = true;
                i = j;
                continue;
            }
            if in_tag && (c == '>' || rest.starts_with("/>")) {
                let j = if c == '>' { i + 1 } else { i + 2 };
                spans.push((i, j, Token::Tag));
                in_tag = false;
                i = j;
                continue;
            }
            i += c.len_utf8();
            continue;
        }
        let prev_is_word = i > 0 && line[..i].chars().next_back().is_some_and(is_word);
        if c.is_ascii_digit() && !prev_is_word {
            let mut j = i;
            while j < line.len()
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'.' || bytes[j] == b'_')
            {
                j += 1;
            }
            spans.push((i, j, Token::Number));
            i = j;
            continue;
        }
        if is_word(c) && !prev_is_word {
            let mut j = i;
            for ch in rest.chars() {
                if !is_word(ch) {
                    break;
                }
                j += ch.len_utf8();
            }
            let word = &line[i..j];
            let keyword = if lang.ignore_case {
                lang.keywords.iter().any(|k| k.eq_ignore_ascii_case(word))
            } else {
                lang.keywords.contains(&word)
            };
            if keyword {
                spans.push((i, j, Token::Keyword));
            }
            i = j;
            continue;
        }
        i += c.len_utf8();
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds<'a>(line: &'a str, lang: &Lang) -> Vec<(&'a str, Token)> {
        let mut state = false;
        colour_line(line, lang, &mut state)
            .into_iter()
            .map(|(s, e, t)| (&line[s..e], t))
            .collect()
    }

    #[test]
    fn rust_tokens() {
        let got = kinds("let x = \"a\\\"b\" + 42; // note", &L_RUST);
        assert_eq!(
            got,
            vec![
                ("let", Token::Keyword),
                ("\"a\\\"b\"", Token::Str),
                ("42", Token::Number),
                ("// note", Token::Comment)
            ]
        );
    }

    #[test]
    fn block_comments_span_lines() {
        let lines: Vec<String> = ["a /* one", "two", "three */ return"]
            .map(String::from)
            .to_vec();
        let out = colour(&lines, &L_C, 1000);
        assert_eq!(out[0], vec![(2, 8, Token::Comment)]);
        assert_eq!(out[1], vec![(0, 3, Token::Comment)]);
        assert_eq!(out[2][0], (0, 8, Token::Comment));
        assert_eq!(out[2][1].2, Token::Keyword);
    }

    #[test]
    fn markup_and_lookup() {
        let got = kinds("<a href=\"x\">text</a>", &L_MARKUP);
        assert_eq!(got[0], ("<a", Token::Tag));
        assert_eq!(got[1], ("\"x\"", Token::Str));
        assert!(lang_for("Main.RS").is_some());
        assert!(lang_for("notes.txt").is_none());
        assert_eq!(kinds("SELECT 1", &L_SQL)[0].1, Token::Keyword);
    }
}
