// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Boolean expression parser.
//!
//! Grammar (operators are only recognised in upper case; anything else is a search term):
//!
//! ```text
//! expr    := or
//! or      := and ( "OR" and )*
//! and     := unary ( ["AND"] unary )*          -- juxtaposition is an implicit AND
//! unary   := "NOT" unary | near
//! near    := primary ( ("NEAR" | "NEAR:"n) primary )*
//! primary := "(" expr ")"
//!          | "FUZZY" term | "REGEX" term | "@"path | "@" "quoted path"
//!          | "LINERANGE:"a"-"b primary | "LINERANGE:"n"+" primary | "LINERANGE:"n primary
//!          | term
//! term    := word | "quoted phrase"
//! ```
//!
//! `a NOT b` therefore means `a AND NOT b`, and a lone `NOT a` is allowed.

use std::collections::HashMap;
use std::fmt;

/// How a term was written, which decides how it is matched.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TermKind {
    /// A bare word (may contain wildcard characters, depending on options).
    Plain,
    /// A double-quoted phrase, matched literally.
    Quoted,
    /// `FUZZY term`: approximate match.
    Fuzzy,
    /// `REGEX term`: regular expression.
    Regex,
}

/// A search term.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Term {
    pub text: String,
    pub kind: TermKind,
}

/// A 1-based, inclusive line range used by `LINERANGE:`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineRange {
    /// `LINERANGE:a-b` (or `LINERANGE:a`, meaning `a-a`).
    Between(u64, u64),
    /// `LINERANGE:n+`.
    From(u64),
}

impl LineRange {
    pub fn contains(&self, line: u64) -> bool {
        match *self {
            LineRange::Between(a, b) => line >= a && line <= b,
            LineRange::From(a) => line >= a,
        }
    }
}

/// Expression tree. Terms are referenced by index into [`BoolExpr::terms`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Term(usize),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    Not(Box<Node>),
    /// Both terms must occur within `distance` characters of each other
    /// (`None` = the configured default distance).
    Near {
        left: usize,
        right: usize,
        distance: Option<usize>,
    },
    /// The inner expression is only evaluated on the given lines.
    Lines {
        range: LineRange,
        inner: Box<Node>,
    },
}

/// A parsed Boolean expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoolExpr {
    pub root: Node,
    pub terms: Vec<Term>,
}

/// A parse failure, with the character offset where it was detected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub position: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at position {})", self.message, self.position)
    }
}

impl std::error::Error for ParseError {}

/// Loads the contents of an `@path` term list. Each non-empty line becomes a term.
pub type FileLoader<'a> = &'a dyn Fn(&str) -> Result<String, String>;

impl BoolExpr {
    /// A single-term expression (used for plain-text and regex searches).
    pub fn single(term: Term) -> Self {
        BoolExpr {
            root: Node::Term(0),
            terms: vec![term],
        }
    }

    /// For each term, whether it appears outside any `NOT` (i.e. its hits should be shown).
    pub fn positive_terms(&self) -> Vec<bool> {
        let mut positive = vec![false; self.terms.len()];
        mark_positive(&self.root, true, &mut positive);
        positive
    }

    /// The value of the expression when no term occurs at all. When this is `false`, a text
    /// can only match if at least one term occurs in it, which allows fast pre-filtering.
    pub fn matches_without_terms(&self) -> bool {
        eval_all_false(&self.root)
    }

    /// Indices of the terms that are used as `NEAR` operands.
    pub fn uses_near(&self) -> bool {
        uses_near(&self.root)
    }
}

fn mark_positive(node: &Node, positive: bool, out: &mut [bool]) {
    match node {
        Node::Term(i) => out[*i] |= positive,
        Node::And(a, b) | Node::Or(a, b) => {
            mark_positive(a, positive, out);
            mark_positive(b, positive, out);
        }
        Node::Not(inner) => mark_positive(inner, !positive, out),
        Node::Near { left, right, .. } => {
            out[*left] |= positive;
            out[*right] |= positive;
        }
        Node::Lines { inner, .. } => mark_positive(inner, positive, out),
    }
}

fn eval_all_false(node: &Node) -> bool {
    match node {
        Node::Term(_) | Node::Near { .. } => false,
        Node::And(a, b) => eval_all_false(a) && eval_all_false(b),
        Node::Or(a, b) => eval_all_false(a) || eval_all_false(b),
        Node::Not(inner) => !eval_all_false(inner),
        Node::Lines { inner, .. } => eval_all_false(inner),
    }
}

fn uses_near(node: &Node) -> bool {
    match node {
        Node::Term(_) => false,
        Node::Near { .. } => true,
        Node::And(a, b) | Node::Or(a, b) => uses_near(a) || uses_near(b),
        Node::Not(inner) | Node::Lines { inner, .. } => uses_near(inner),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    LParen,
    RParen,
    And,
    Or,
    Not,
    Fuzzy,
    Regex,
    FileRef(String),
    Near(Option<usize>),
    Lines(LineRange),
    Word(String),
    Quoted(String),
}

fn tokenize(input: &str) -> Result<Vec<(Tok, usize)>, ParseError> {
    let chars: Vec<char> = input.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '(' {
            toks.push((Tok::LParen, i));
            i += 1;
        } else if c == ')' {
            toks.push((Tok::RParen, i));
            i += 1;
        } else if c == '@' {
            // `@path` or `@"path with spaces"`: a file listing one term per line.
            let start = i;
            i += 1;
            let mut path = String::new();
            if chars.get(i) == Some(&'"') {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    path.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(ParseError {
                        message: "unterminated quoted path".into(),
                        position: start,
                    });
                }
                i += 1;
            } else {
                while i < chars.len()
                    && !chars[i].is_whitespace()
                    && chars[i] != '('
                    && chars[i] != ')'
                {
                    path.push(chars[i]);
                    i += 1;
                }
            }
            if path.is_empty() {
                return Err(ParseError {
                    message: "'@' must be followed by a file path".into(),
                    position: start,
                });
            }
            toks.push((Tok::FileRef(path), start));
        } else if c == '"' {
            let start = i;
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != '"' {
                s.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                return Err(ParseError {
                    message: "unterminated quoted phrase".into(),
                    position: start,
                });
            }
            i += 1;
            toks.push((Tok::Quoted(s), start));
        } else {
            let start = i;
            let mut s = String::new();
            while i < chars.len()
                && !chars[i].is_whitespace()
                && chars[i] != '('
                && chars[i] != ')'
                && chars[i] != '"'
            {
                s.push(chars[i]);
                i += 1;
            }
            toks.push((classify(&s, start)?, start));
        }
    }
    Ok(toks)
}

fn classify(word: &str, pos: usize) -> Result<Tok, ParseError> {
    Ok(match word {
        "AND" => Tok::And,
        "OR" => Tok::Or,
        "NOT" => Tok::Not,
        "FUZZY" => Tok::Fuzzy,
        "REGEX" => Tok::Regex,
        "NEAR" => Tok::Near(None),
        _ => {
            if let Some(n) = word.strip_prefix("NEAR:") {
                let d = n.parse::<usize>().map_err(|_| ParseError {
                    message: format!("invalid NEAR distance '{n}'"),
                    position: pos,
                })?;
                Tok::Near(Some(d))
            } else if let Some(spec) = word.strip_prefix("LINERANGE:") {
                Tok::Lines(parse_line_range(spec).ok_or_else(|| ParseError {
                    message: format!("invalid LINERANGE '{spec}' (use a-b, n+ or n)"),
                    position: pos,
                })?)
            } else {
                Tok::Word(word.to_string())
            }
        }
    })
}

fn parse_line_range(spec: &str) -> Option<LineRange> {
    if let Some(n) = spec.strip_suffix('+') {
        return n.parse().ok().filter(|n| *n >= 1).map(LineRange::From);
    }
    if let Some((a, b)) = spec.split_once('-') {
        let (a, b): (u64, u64) = (a.parse().ok()?, b.parse().ok()?);
        return (a >= 1 && b >= a).then_some(LineRange::Between(a, b));
    }
    let n: u64 = spec.parse().ok()?;
    (n >= 1).then_some(LineRange::Between(n, n))
}

struct Parser<'a> {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    terms: Vec<Term>,
    end: usize,
    loader: Option<FileLoader<'a>>,
    /// How many parentheses and operators the parser is inside of.
    depth: usize,
    /// Position of each known term, so long term lists are read quickly.
    known: HashMap<(String, TermKind), usize>,
}

/// Deepest nesting of parentheses, `NOT` and `LINERANGE:` in one expression.
const MAX_DEPTH: usize = 200;

/// Joins `nodes` with `join` as a balanced tree, so that long lists of terms stay shallow.
/// The order of the nodes is kept.
fn balanced(mut nodes: Vec<Node>, join: fn(Box<Node>, Box<Node>) -> Node) -> Option<Node> {
    match nodes.len() {
        0 => None,
        1 => nodes.pop(),
        // Short expressions keep the usual left-to-right shape.
        n if n <= 16 => nodes
            .into_iter()
            .reduce(|a, b| join(Box::new(a), Box::new(b))),
        n => {
            let right = nodes.split_off(n / 2);
            let (a, b) = (balanced(nodes, join)?, balanced(right, join)?);
            Some(join(Box::new(a), Box::new(b)))
        }
    }
}

/// Parses a Boolean expression. `@path` term lists are read through `loader`;
/// without a loader they are rejected.
pub fn parse(input: &str, loader: Option<FileLoader<'_>>) -> Result<BoolExpr, ParseError> {
    let toks = tokenize(input)?;
    if toks.is_empty() {
        return Err(ParseError {
            message: "empty expression".into(),
            position: 0,
        });
    }
    let mut p = Parser {
        toks,
        pos: 0,
        terms: Vec::new(),
        end: input.chars().count(),
        loader,
        depth: 0,
        known: HashMap::new(),
    };
    let root = p.parse_or()?;
    if let Some((tok, at)) = p.toks.get(p.pos) {
        return Err(ParseError {
            message: format!("unexpected {}", describe(tok)),
            position: *at,
        });
    }
    Ok(BoolExpr {
        root,
        terms: p.terms,
    })
}

fn describe(tok: &Tok) -> String {
    match tok {
        Tok::LParen => "'('".into(),
        Tok::RParen => "')'".into(),
        Tok::And => "AND".into(),
        Tok::Or => "OR".into(),
        Tok::Not => "NOT".into(),
        Tok::Fuzzy => "FUZZY".into(),
        Tok::Regex => "REGEX".into(),
        Tok::FileRef(p) => format!("@{p}"),
        Tok::Near(_) => "NEAR".into(),
        Tok::Lines(_) => "LINERANGE".into(),
        Tok::Word(w) => format!("'{w}'"),
        Tok::Quoted(q) => format!("\"{q}\""),
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|(t, _)| t)
    }

    fn here(&self) -> usize {
        self.toks.get(self.pos).map_or(self.end, |(_, p)| *p)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).map(|(t, _)| t.clone());
        self.pos += 1;
        t
    }

    fn err<T>(&self, message: impl Into<String>) -> Result<T, ParseError> {
        Err(ParseError {
            message: message.into(),
            position: self.here(),
        })
    }

    fn add_term(&mut self, text: String, kind: TermKind) -> usize {
        if let Some(&i) = self.known.get(&(text.clone(), kind.clone())) {
            return i;
        }
        self.known
            .insert((text.clone(), kind.clone()), self.terms.len());
        self.terms.push(Term { text, kind });
        self.terms.len() - 1
    }

    /// Runs `f` one nesting level deeper; too much nesting is an error, not a crash.
    fn nested(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<Node, ParseError>,
    ) -> Result<Node, ParseError> {
        if self.depth >= MAX_DEPTH {
            return self.err(format!(
                "the expression is nested too deeply (at most {MAX_DEPTH} levels)"
            ));
        }
        self.depth += 1;
        let r = f(self);
        self.depth -= 1;
        r
    }

    fn parse_or(&mut self) -> Result<Node, ParseError> {
        let first = self.parse_and()?;
        let mut parts = Vec::new();
        while self.peek() == Some(&Tok::Or) {
            self.next();
            parts.push(self.parse_and()?);
        }
        if parts.is_empty() {
            return Ok(first);
        }
        parts.insert(0, first);
        match balanced(parts, Node::Or) {
            Some(n) => Ok(n),
            None => self.err("expression ends unexpectedly"),
        }
    }

    fn parse_and(&mut self) -> Result<Node, ParseError> {
        let mut parts = vec![self.parse_unary()?];
        loop {
            match self.peek() {
                Some(Tok::And) => {
                    self.next();
                }
                Some(
                    Tok::Word(_)
                    | Tok::Quoted(_)
                    | Tok::LParen
                    | Tok::Not
                    | Tok::Fuzzy
                    | Tok::Regex
                    | Tok::FileRef(_)
                    | Tok::Lines(_),
                ) => {}
                _ => break,
            }
            parts.push(self.parse_unary()?);
        }
        match balanced(parts, Node::And) {
            Some(n) => Ok(n),
            None => self.err("expression ends unexpectedly"),
        }
    }

    fn parse_unary(&mut self) -> Result<Node, ParseError> {
        if self.peek() == Some(&Tok::Not) {
            self.next();
            let inner = self.nested(Self::parse_unary)?;
            return Ok(Node::Not(Box::new(inner)));
        }
        self.parse_near()
    }

    fn parse_near(&mut self) -> Result<Node, ParseError> {
        let first = self.parse_primary()?;
        let mut parts: Vec<Node> = Vec::new();
        let mut prev = first;
        while let Some(Tok::Near(distance)) = self.peek().cloned() {
            self.next();
            let at = self.here();
            let right = self.parse_primary()?;
            let (Node::Term(l), Node::Term(r)) = (&prev, &right) else {
                return Err(ParseError {
                    message: "NEAR can only join two single terms".into(),
                    position: at,
                });
            };
            parts.push(Node::Near {
                left: *l,
                right: *r,
                distance,
            });
            prev = right;
        }
        Ok(balanced(parts, Node::And).unwrap_or(prev))
    }

    fn parse_term_text(&mut self, op: &str) -> Result<(String, bool), ParseError> {
        match self.next() {
            Some(Tok::Word(w)) => Ok((w, false)),
            Some(Tok::Quoted(q)) => Ok((q, true)),
            _ => {
                self.pos -= 1;
                self.err(format!("{op} must be followed by a term"))
            }
        }
    }

    fn parse_primary(&mut self) -> Result<Node, ParseError> {
        let at = self.here();
        match self.next() {
            Some(Tok::LParen) => {
                let inner = self.nested(Self::parse_or)?;
                if self.next() != Some(Tok::RParen) {
                    return Err(ParseError {
                        message: "missing ')'".into(),
                        position: at,
                    });
                }
                Ok(inner)
            }
            Some(Tok::Fuzzy) => {
                let (text, _) = self.parse_term_text("FUZZY")?;
                Ok(Node::Term(self.add_term(text, TermKind::Fuzzy)))
            }
            Some(Tok::Regex) => {
                let (text, _) = self.parse_term_text("REGEX")?;
                Ok(Node::Term(self.add_term(text, TermKind::Regex)))
            }
            Some(Tok::FileRef(path)) => self.file_list(&path, at),
            Some(Tok::Lines(range)) => {
                let inner = self.nested(Self::parse_primary)?;
                Ok(Node::Lines {
                    range,
                    inner: Box::new(inner),
                })
            }
            Some(Tok::Word(w)) => Ok(Node::Term(self.add_term(w, TermKind::Plain))),
            Some(Tok::Quoted(q)) => Ok(Node::Term(self.add_term(q, TermKind::Quoted))),
            Some(other) => Err(ParseError {
                message: format!("expected a term, found {}", describe(&other)),
                position: at,
            }),
            None => Err(ParseError {
                message: "expression ends unexpectedly".into(),
                position: at,
            }),
        }
    }

    fn file_list(&mut self, path: &str, at: usize) -> Result<Node, ParseError> {
        let Some(loader) = self.loader else {
            return Err(ParseError {
                message: "@path term lists are not available here".into(),
                position: at,
            });
        };
        let contents = loader(path).map_err(|e| ParseError {
            message: format!("cannot read term list '{path}': {e}"),
            position: at,
        })?;
        let terms: Vec<Node> = contents
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|line| Node::Term(self.add_term(line.to_string(), TermKind::Plain)))
            .collect();
        balanced(terms, Node::Or).ok_or_else(|| ParseError {
            message: format!("term list '{path}' contains no terms"),
            position: at,
        })
    }
}

/// Parses a list of terms written one per line (a keyword list file) into an OR expression.
pub fn from_term_list(contents: &str) -> Option<BoolExpr> {
    let terms: Vec<Term> = contents
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| Term {
            text: l.to_string(),
            kind: TermKind::Plain,
        })
        .collect();
    balanced((0..terms.len()).map(Node::Term).collect(), Node::Or)
        .map(|root| BoolExpr { root, terms })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> BoolExpr {
        parse(s, None).unwrap()
    }

    fn t(i: usize) -> Box<Node> {
        Box::new(Node::Term(i))
    }

    #[test]
    fn implicit_and() {
        let e = p("invoice payment");
        assert_eq!(e.root, Node::And(t(0), t(1)));
        assert_eq!(e.terms[1].text, "payment");
    }

    #[test]
    fn long_and_deep_expressions() {
        let deep = format!("{}a{}", "(".repeat(50_000), ")".repeat(50_000));
        assert!(parse(&deep, None).unwrap_err().message.contains("deeply"));
        let nots = format!("{}a", "NOT ".repeat(50_000));
        assert!(parse(&nots, None).is_err());
        let long: Vec<String> = (0..50_000).map(|i| format!("t{i}")).collect();
        assert_eq!(p(&long.join(" ")).terms.len(), 50_000);
        assert_eq!(
            from_term_list(&long.join("\n")).unwrap().terms.len(),
            50_000
        );
    }

    #[test]
    fn explicit_operators_and_precedence() {
        let e = p("invoice AND payment OR receipt");
        assert_eq!(e.root, Node::Or(Box::new(Node::And(t(0), t(1))), t(2)));
    }

    #[test]
    fn not_is_and_not() {
        let e = p("invoice NOT payment");
        assert_eq!(e.root, Node::And(t(0), Box::new(Node::Not(t(1)))));
    }

    #[test]
    fn lone_not() {
        assert_eq!(p("NOT x").root, Node::Not(t(0)));
        assert!(p("NOT x").matches_without_terms());
        assert!(!p("a NOT x").matches_without_terms());
    }

    #[test]
    fn lowercase_operators_are_terms() {
        let e = p("invoice and payment");
        assert_eq!(e.terms.len(), 3);
        assert_eq!(e.terms[1].text, "and");
    }

    #[test]
    fn parentheses_group() {
        let e = p("invoice AND (payment OR receipt)");
        assert_eq!(e.root, Node::And(t(0), Box::new(Node::Or(t(1), t(2)))));
    }

    #[test]
    fn quoted_phrase() {
        let e = p("\"invoice payment\"");
        assert_eq!(e.terms[0].kind, TermKind::Quoted);
        assert_eq!(e.terms[0].text, "invoice payment");
    }

    #[test]
    fn near_with_and_without_distance() {
        assert_eq!(
            p("invoice NEAR payment").root,
            Node::Near {
                left: 0,
                right: 1,
                distance: None
            }
        );
        assert_eq!(
            p("invoice NEAR:20 payment").root,
            Node::Near {
                left: 0,
                right: 1,
                distance: Some(20)
            }
        );
        assert!(parse("(a OR b) NEAR c", None).is_err());
    }

    #[test]
    fn fuzzy_and_regex_terms() {
        let e = p("FUZZY separate AND REGEX \"\\d{5,6}\"");
        assert_eq!(e.terms[0].kind, TermKind::Fuzzy);
        assert_eq!(e.terms[1].kind, TermKind::Regex);
        assert_eq!(e.terms[1].text, "\\d{5,6}");
    }

    #[test]
    fn lines_ranges() {
        let e = p("LINERANGE:3-5 (river AND delta)");
        assert_eq!(
            e.root,
            Node::Lines {
                range: LineRange::Between(3, 5),
                inner: Box::new(Node::And(t(0), t(1)))
            }
        );
        assert_eq!(
            p("LINERANGE:10+ river").root,
            Node::Lines {
                range: LineRange::From(10),
                inner: t(0)
            }
        );
        assert!(parse("LINERANGE:5-3 x", None).is_err());
        assert!(LineRange::From(10).contains(11));
        assert!(!LineRange::Between(3, 5).contains(6));
    }

    #[test]
    fn term_list_file_uses_loader() {
        let loader = |path: &str| -> Result<String, String> {
            assert_eq!(path, "C:\\Keywords.txt");
            Ok("alpha\n\nbeta\n".into())
        };
        let e = parse("invoice AND @\"C:\\Keywords.txt\"", Some(&loader)).unwrap();
        assert_eq!(e.terms.len(), 3);
        assert_eq!(e.root, Node::And(t(0), Box::new(Node::Or(t(1), t(2)))));
        assert!(parse("@x", None).is_err());
    }

    #[test]
    fn positive_terms_skip_negated() {
        assert_eq!(p("a NOT b OR c").positive_terms(), vec![true, false, true]);
    }

    #[test]
    fn errors_have_positions() {
        let e = parse("a AND", None).unwrap_err();
        assert_eq!(e.position, 5);
        assert!(parse("(a", None).is_err());
        assert!(parse("a )", None).is_err());
        assert!(parse("\"open", None).is_err());
        assert!(parse("   ", None).is_err());
    }

    #[test]
    fn term_list() {
        let e = from_term_list("one\ntwo\n").unwrap();
        assert_eq!(e.root, Node::Or(t(0), t(1)));
        assert!(from_term_list("\n \n").is_none());
    }
}
