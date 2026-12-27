// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Text matching: compiles a content (or name) expression and finds matching lines.
//!
//! Boolean-family expressions are evaluated in one of two modes:
//!
//! * **line by line** (default): a line matches when the expression is true for that line;
//!   the text matches when at least one line does.
//! * **whole text**: each term is true when it occurs anywhere (within any `LINERANGE:` range);
//!   the matching lines reported are those containing hits of non-negated terms.
//!
//! `NEAR` measures the number of characters between the end of one occurrence and the start
//! of the other (0 when they overlap). Plain-text and regex searches are single-term Boolean
//! expressions; multi-line regex runs over the whole text.

use crate::fuzzy::{FuzzySensitivity, FuzzyTerm};
use crate::re::Re;
use std::collections::{BTreeMap, BTreeSet};
use wedjat_expr::boolean::{self, BoolExpr, FileLoader, LineRange, Node, Term, TermKind};

/// Expression types available for file names and contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ExprType {
    /// Extended wildcards (file names only).
    Wildcard,
    /// Boolean operators over plain phrases (optionally with `* ? < >` wildcards).
    #[default]
    Boolean,
    /// Boolean operators over regular expressions.
    BooleanRegex,
    /// Boolean operators over whole words.
    WholeWord,
    /// Boolean operators over approximate (fuzzy) terms.
    Fuzzy,
    /// The text, matched literally.
    Plain,
    /// One regular expression, matched within lines.
    Regex,
    /// One regular expression that may span several lines.
    MultiLineRegex,
    /// File digests (contents only).
    FileHash,
    /// Exact bytes in hexadecimal (contents only).
    HexBytes,
}

/// Regular-expression dialect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum RegexSyntax {
    /// Perl-compatible syntax (look-around, back-references), via `fancy-regex`.
    #[default]
    Perl,
    /// Classic syntax, linear-time, via the `regex` crate.
    Classic,
}

/// Options that affect how an expression is compiled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextMatchOptions {
    pub case_sensitive: bool,
    /// Treat `* ? < >` in plain Boolean terms as wildcards.
    pub boolean_wildcards: bool,
    /// Evaluate Boolean expressions across the whole text instead of line by line.
    pub whole_text: bool,
    pub regex_syntax: RegexSyntax,
    /// Ranges of letters in regular expressions include accented letters.
    pub accented_ranges: bool,
    /// Default `NEAR` distance in characters.
    pub near_distance: usize,
    pub fuzzy_sensitivity: FuzzySensitivity,
    /// Maximum number of lines a multi-line regex match may span.
    pub multiline_max_lines: usize,
}

impl Default for TextMatchOptions {
    fn default() -> Self {
        TextMatchOptions {
            case_sensitive: false,
            boolean_wildcards: true,
            whole_text: false,
            regex_syntax: RegexSyntax::Perl,
            accented_ranges: false,
            near_distance: 100,
            fuzzy_sensitivity: FuzzySensitivity::Medium,
            multiline_max_lines: 10,
        }
    }
}

/// How lines are split and reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineConfig {
    /// Also treat a lone carriage return as a line end (classic Mac files).
    pub cr_line_ends: bool,
    /// Maximum number of matching lines returned (hits are still counted beyond it).
    pub max_lines: usize,
    /// Number of surrounding lines captured before and after each matching line.
    pub context: usize,
    /// Cut long lines to about this many characters around the first hit.
    pub max_line_chars: Option<usize>,
    /// Number given to the first line (normally 1).
    pub first_line_number: u64,
    /// The text is that of a binary file: the readable passages around hits are returned in
    /// place of lines, and their numbers are places (in bytes) in the text.
    pub binary: bool,
}

impl Default for LineConfig {
    fn default() -> Self {
        LineConfig {
            cr_line_ends: false,
            max_lines: 10_000,
            context: 0,
            max_line_chars: None,
            first_line_number: 1,
            binary: false,
        }
    }
}

/// One matching line. `spans` are byte ranges of hits within `text`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LineHit {
    pub number: u64,
    pub text: String,
    pub spans: Vec<(usize, usize)>,
    pub before: Vec<String>,
    pub after: Vec<String>,
}

/// The result of a successful match.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextMatch {
    /// Total number of hits (highlightable term occurrences) in matching lines.
    pub hit_count: u64,
    /// Total number of matching lines (may exceed `lines.len()`).
    pub matched_lines: u64,
    pub lines: Vec<LineHit>,
}

#[derive(Debug, Clone)]
enum TermMatcher {
    Re(Re),
    /// Asks for the start or end of a line, so each line is looked at on its own.
    ByLine(Re),
    Fuzzy(FuzzyTerm),
}

impl TermMatcher {
    /// Calls `found` with the place of every hit in `text`, until it returns `false`.
    fn for_each(&self, text: &str, found: &mut dyn FnMut(usize, usize) -> bool) {
        match self {
            TermMatcher::Re(re) | TermMatcher::ByLine(re) => re.for_each(text, found),
            TermMatcher::Fuzzy(f) => {
                let mut spans = Vec::new();
                f.find_into(text, &mut spans);
                for (s, e) in spans {
                    if !found(s, e) {
                        return;
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct BoolMatcher {
    expr: BoolExpr,
    terms: Vec<TermMatcher>,
    positive: Vec<bool>,
    without_terms: bool,
    whole_text: bool,
    near_distance: usize,
    /// Together these find any of the terms (empty: not possible).
    prefilter: Vec<Re>,
    /// `prefilter` finds a term in every line that has one.
    exact_prefilter: bool,
}

#[derive(Debug, Clone)]
enum Kind {
    Bool(BoolMatcher),
    MultiLine { re: Re, max_lines: usize },
}

/// A compiled text expression.
#[derive(Debug, Clone)]
pub struct TextMatcher {
    kind: Kind,
    rare: crate::binary::RareLetters,
}

impl TextMatcher {
    /// Compiles `input` as an expression of type `ty`. `loader` reads `@file` term lists.
    pub fn new(
        input: &str,
        ty: ExprType,
        opts: &TextMatchOptions,
        loader: Option<FileLoader<'_>>,
    ) -> Result<Self, String> {
        let expr = match ty {
            ExprType::Plain => BoolExpr::single(Term {
                text: input.to_string(),
                kind: TermKind::Quoted,
            }),
            ExprType::Regex => BoolExpr::single(Term {
                text: input.to_string(),
                kind: TermKind::Regex,
            }),
            ExprType::MultiLineRegex => {
                let re = Re::new(
                    &written(input, opts),
                    !opts.case_sensitive,
                    opts.regex_syntax == RegexSyntax::Perl,
                    true,
                )?;
                return Ok(TextMatcher {
                    rare: crate::binary::RareLetters::of(input),
                    kind: Kind::MultiLine {
                        re,
                        max_lines: opts.multiline_max_lines.max(1),
                    },
                });
            }
            ExprType::Boolean | ExprType::BooleanRegex | ExprType::WholeWord | ExprType::Fuzzy => {
                boolean::parse(input, loader).map_err(|e| e.to_string())?
            }
            ExprType::Wildcard | ExprType::FileHash | ExprType::HexBytes => {
                return Err(format!("{ty:?} expressions are not text expressions"));
            }
        };
        Self::from_expr(expr, ty, opts)
    }

    /// Builds a matcher from an already parsed Boolean expression.
    pub fn from_expr(
        expr: BoolExpr,
        ty: ExprType,
        opts: &TextMatchOptions,
    ) -> Result<Self, String> {
        let perl = opts.regex_syntax == RegexSyntax::Perl;
        let ci = !opts.case_sensitive;
        let mut terms = Vec::with_capacity(expr.terms.len());
        let mut sources = Vec::with_capacity(expr.terms.len());
        let mut any_raw = false;
        for term in &expr.terms {
            match term_source(term, ty, opts) {
                TermSource::Fuzzy => terms.push(TermMatcher::Fuzzy(FuzzyTerm::new(
                    &term.text,
                    opts.fuzzy_sensitivity,
                    opts.case_sensitive,
                ))),
                TermSource::Regex { pattern, raw } => {
                    // User-written regexes honour the chosen dialect; generated ones are always
                    // classic (faster, and they contain no Perl-only syntax).
                    let re = Re::new(&pattern, ci, raw && perl, false)?;
                    any_raw |= raw;
                    if raw && crate::re::has_anchors(&pattern) {
                        terms.push(TermMatcher::ByLine(re));
                    } else {
                        sources.push(pattern);
                        terms.push(TermMatcher::Re(re));
                    }
                }
            }
        }
        let without_terms = expr.matches_without_terms();
        let all_std = terms
            .iter()
            .all(|t| matches!(t, TermMatcher::Re(re) if re.is_std()));
        // Long lists of words are too much for one expression.
        const TERMS_IN_ONE: usize = 2000;
        let prefilter: Vec<Re> = if !without_terms && all_std && !sources.is_empty() {
            sources
                .chunks(TERMS_IN_ONE)
                .map(|some| {
                    let any: Vec<String> = some.iter().map(|s| format!("(?:{s})")).collect();
                    Re::new(&any.join("|"), ci, false, false)
                })
                .collect::<Result<_, _>>()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut rare = crate::binary::RareLetters::default();
        expr.terms.iter().for_each(|t| rare.add(&t.text));
        Ok(TextMatcher {
            rare,
            kind: Kind::Bool(BoolMatcher {
                positive: expr.positive_terms(),
                without_terms,
                whole_text: opts.whole_text,
                near_distance: opts.near_distance,
                exact_prefilter: !any_raw && !prefilter.is_empty(),
                prefilter,
                terms,
                expr,
            }),
        })
    }

    /// The letters of the expression that UTF-16 text in binary files is searched for on demand.
    pub fn rare_letters(&self) -> &crate::binary::RareLetters {
        &self.rare
    }

    /// Whether each line is decided on its own, so that a text can be searched in pieces.
    pub fn is_line_based(&self) -> bool {
        match &self.kind {
            Kind::Bool(b) => !b.whole_text,
            Kind::MultiLine { .. } => false,
        }
    }

    /// Whether `text` matches (no line details are collected).
    pub fn is_match(&self, text: &str) -> bool {
        let cfg = LineConfig {
            max_lines: 0,
            ..LineConfig::default()
        };
        self.find(text, &cfg).is_some()
    }

    /// Which search term produced the hit `span` of `line`: its index among the expression's
    /// non-negated terms, for giving each term its own colour. `None` for regular expressions
    /// spanning lines and for spans no single term produces.
    pub fn term_index(&self, line: &str, span: (usize, usize)) -> Option<usize> {
        let Kind::Bool(b) = &self.kind else {
            return None;
        };
        let mut index = 0;
        for (i, term) in b.terms.iter().enumerate() {
            if !b.positive.get(i).copied().unwrap_or(false) {
                continue;
            }
            let mut found = false;
            term.for_each(line, &mut |s, e| {
                found = (s, e) == span;
                !found && s <= span.0
            });
            if found {
                return Some(index);
            }
            index += 1;
        }
        None
    }

    /// The lines with a hit of any non-negated term, whether or not the whole expression is
    /// true for them, for marking the hits in another view of a text that matched.
    pub fn marks(&self, text: &str) -> Vec<LineHit> {
        let cfg = LineConfig {
            max_lines: usize::MAX,
            max_line_chars: None,
            ..LineConfig::default()
        };
        let Kind::Bool(b) = &self.kind else {
            return self.find(text, &cfg).map(|r| r.lines).unwrap_or_default();
        };
        let lines = Lines::split(text, false);
        let mut by_line: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for (term, _) in b.terms.iter().zip(&b.positive).filter(|(_, p)| **p) {
            for o in collect_occurrences(term, text, &lines) {
                let start = lines.starts[o.line];
                let spans = by_line.entry(o.line).or_default();
                spans.push((o.start - start, o.end - start));
            }
        }
        by_line
            .into_iter()
            .map(|(line, mut spans)| {
                spans.sort_unstable();
                build_line(text, 0, &lines, (line, line), merge_spans(spans), &cfg)
            })
            .collect()
    }

    /// Finds matching lines in `text`.
    pub fn find(&self, text: &str, cfg: &LineConfig) -> Option<TextMatch> {
        match &self.kind {
            Kind::Bool(b) => b.find(text, cfg),
            Kind::MultiLine { re, max_lines } => find_multiline(re, *max_lines, text, cfg),
        }
    }
}

enum TermSource {
    Fuzzy,
    Regex { pattern: String, raw: bool },
}

/// A regular expression as the user wrote it, with accented letters added when wanted.
fn written(pattern: &str, opts: &TextMatchOptions) -> String {
    if opts.accented_ranges {
        crate::accents::widen(pattern)
    } else {
        pattern.to_string()
    }
}

fn term_source(term: &Term, ty: ExprType, opts: &TextMatchOptions) -> TermSource {
    let literal = || TermSource::Regex {
        pattern: regex::escape(&term.text),
        raw: false,
    };
    let raw = || TermSource::Regex {
        pattern: written(&term.text, opts),
        raw: true,
    };
    match (&term.kind, ty) {
        (TermKind::Fuzzy, _) => TermSource::Fuzzy,
        (TermKind::Regex, _) => raw(),
        (_, ExprType::BooleanRegex) => raw(),
        (_, ExprType::Fuzzy) => TermSource::Fuzzy,
        (_, ExprType::WholeWord) => TermSource::Regex {
            pattern: whole_word(&term.text),
            raw: false,
        },
        (TermKind::Plain, ExprType::Boolean) if opts.boolean_wildcards => TermSource::Regex {
            pattern: wildcard_term(&term.text),
            raw: false,
        },
        _ => literal(),
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn whole_word(text: &str) -> String {
    let mut p = String::new();
    if text.chars().next().is_some_and(is_word_char) {
        p.push_str(r"\b");
    }
    p.push_str(&regex::escape(text));
    if text.chars().last().is_some_and(is_word_char) {
        p.push_str(r"\b");
    }
    p
}

/// `?` = any one character, `*` = the rest of the word.
fn wildcard_term(text: &str) -> String {
    let mut p = String::new();
    for c in text.chars() {
        match c {
            '*' => p.push_str(r"\w*"),
            '?' => p.push('.'),
            other => p.push_str(&regex::escape(&other.to_string())),
        }
    }
    p
}

#[derive(Debug, Clone, Copy)]
struct Occ {
    line: usize,
    start: usize,
    end: usize,
}

struct Lines {
    starts: Vec<usize>,
    ends: Vec<usize>,
    /// The size of the text.
    size: usize,
}

impl Lines {
    fn split(text: &str, cr_line_ends: bool) -> Lines {
        let bytes = text.as_bytes();
        let mut starts = vec![0];
        let mut ends = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\n' => {
                    let end = if i > 0 && bytes[i - 1] == b'\r' {
                        i - 1
                    } else {
                        i
                    };
                    ends.push(end.max(*starts.last().unwrap_or(&0)));
                    starts.push(i + 1);
                }
                b'\r' if cr_line_ends && bytes.get(i + 1) != Some(&b'\n') => {
                    ends.push(i);
                    starts.push(i + 1);
                }
                _ => {}
            }
            i += 1;
        }
        if *starts.last().unwrap_or(&0) < bytes.len()
            || ends.len() < starts.len() && bytes.is_empty()
        {
            ends.push(bytes.len());
        } else {
            starts.pop();
        }
        if starts.is_empty() {
            starts.push(0);
            ends.push(0);
        }
        Lines {
            starts,
            ends,
            size: bytes.len(),
        }
    }

    fn len(&self) -> usize {
        self.starts.len()
    }

    fn line_of(&self, pos: usize) -> usize {
        self.starts.partition_point(|&s| s <= pos).saturating_sub(1)
    }

    fn text<'t>(&self, text: &'t str, line: usize) -> &'t str {
        &text[self.starts[line]..self.ends[line]]
    }
}

fn collect_occurrences(term: &TermMatcher, text: &str, lines: &Lines) -> Vec<Occ> {
    let mut occs = Vec::new();
    let by_line = |line: usize, occs: &mut Vec<Occ>| {
        let start = lines.starts[line];
        term.for_each(lines.text(text, line), &mut |s, e| {
            occs.push(Occ {
                line,
                start: start + s,
                end: start + e,
            });
            true
        });
    };
    let every_line = |occs: &mut Vec<Occ>| {
        occs.clear();
        (0..lines.len()).for_each(|line| by_line(line, occs));
    };
    if matches!(term, TermMatcher::ByLine(_)) {
        every_line(&mut occs);
        return occs;
    }
    let earlier = crate::re::take_limit_hit();
    let mut rescan = BTreeSet::new();
    let mut line = 0;
    term.for_each(text, &mut |s, e| {
        // Hits come in rising order, so the line is this one or one of the next.
        if lines.starts.get(line + 1).is_some_and(|next| *next <= s) {
            line = lines.line_of(s);
        }
        if e > lines.ends[line] {
            rescan.insert(line);
        } else {
            occs.push(Occ {
                line,
                start: s,
                end: e,
            });
        }
        true
    });
    if crate::re::take_limit_hit() {
        // Too many steps over the whole text: go line by line, so that only the lines that are
        // really too much for the expression are missed (and reported).
        every_line(&mut occs);
        return occs;
    }
    if earlier {
        crate::re::note_limit();
    }
    if !rescan.is_empty() {
        occs.retain(|o| !rescan.contains(&o.line));
        rescan.iter().for_each(|line| by_line(*line, &mut occs));
        occs.sort_by_key(|o| (o.start, o.end));
    }
    occs
}

fn line_range(occs: &[Occ], line: usize) -> &[Occ] {
    let lo = occs.partition_point(|o| o.line < line);
    let hi = occs.partition_point(|o| o.line <= line);
    &occs[lo..hi]
}

struct Eval<'a> {
    text: &'a str,
    occs: Vec<Vec<Occ>>,
    max_span: Vec<usize>,
    first_line_number: u64,
    near_default: usize,
}

impl Eval<'_> {
    fn line_no(&self, line: usize) -> u64 {
        self.first_line_number + line as u64
    }

    fn gap_chars(&self, a: &Occ, b: &Occ) -> usize {
        let (first, second) = if a.start <= b.start { (a, b) } else { (b, a) };
        if second.start <= first.end {
            0
        } else {
            self.text[first.end..second.start].chars().count()
        }
    }

    /// Whether some occurrence in `a` and some in `b` (both pre-filtered by `keep`) are within
    /// `distance` characters.
    fn near(
        &self,
        a_idx: usize,
        b_idx: usize,
        a: &[Occ],
        b: &[Occ],
        distance: usize,
        keep: &dyn Fn(&Occ) -> bool,
    ) -> bool {
        // A character is at most 4 bytes, so a byte gap above 4 * distance is too far.
        let reach = distance.saturating_mul(4);
        let back = reach.saturating_add(self.max_span[b_idx]);
        let _ = a_idx;
        for oa in a.iter().filter(|o| keep(o)) {
            let from = oa.start.saturating_sub(back);
            let to = oa.end.saturating_add(reach);
            let lo = b.partition_point(|o| o.start < from);
            for ob in b[lo..].iter().take_while(|o| o.start <= to) {
                if keep(ob) && self.gap_chars(oa, ob) <= distance {
                    return true;
                }
            }
        }
        false
    }

    fn eval_line(&self, node: &Node, line: usize) -> bool {
        match node {
            Node::Term(i) => !line_range(&self.occs[*i], line).is_empty(),
            Node::And(a, b) => self.eval_line(a, line) && self.eval_line(b, line),
            Node::Or(a, b) => self.eval_line(a, line) || self.eval_line(b, line),
            Node::Not(inner) => !self.eval_line(inner, line),
            Node::Near {
                left,
                right,
                distance,
            } => {
                let a = line_range(&self.occs[*left], line);
                let b = line_range(&self.occs[*right], line);
                !a.is_empty()
                    && !b.is_empty()
                    && self.near(
                        *left,
                        *right,
                        a,
                        b,
                        distance.unwrap_or(self.near_default),
                        &|_| true,
                    )
            }
            Node::Lines { range, inner } => {
                range.contains(self.line_no(line)) && self.eval_line(inner, line)
            }
        }
    }

    fn eval_text(&self, node: &Node, scopes: &mut Vec<LineRange>) -> bool {
        match node {
            Node::Term(i) => self.occs[*i].iter().any(|o| self.in_scope(o.line, scopes)),
            Node::And(a, b) => self.eval_text(a, scopes) && self.eval_text(b, scopes),
            Node::Or(a, b) => self.eval_text(a, scopes) || self.eval_text(b, scopes),
            Node::Not(inner) => !self.eval_text(inner, scopes),
            Node::Near {
                left,
                right,
                distance,
            } => {
                let scopes_now = scopes.clone();
                let keep = |o: &Occ| self.in_scope(o.line, &scopes_now);
                self.near(
                    *left,
                    *right,
                    &self.occs[*left],
                    &self.occs[*right],
                    distance.unwrap_or(self.near_default),
                    &keep,
                )
            }
            Node::Lines { range, inner } => {
                scopes.push(*range);
                let r = self.eval_text(inner, scopes);
                scopes.pop();
                r
            }
        }
    }

    fn in_scope(&self, line: usize, scopes: &[LineRange]) -> bool {
        let n = self.line_no(line);
        scopes.iter().all(|r| r.contains(n))
    }
}

/// Texts are searched in blocks of about this size where possible, so that the memory for hits
/// stays small even when nearly everything is one.
///
/// Tests use tiny blocks, so that they also try what happens between two.
const BLOCK: usize = if cfg!(test) { 16 } else { 4 * 1024 * 1024 };

/// With more terms than this, only the lines with any of them are searched for each.
const MANY_TERMS: usize = 8;

/// The end of the block that starts at `start`: behind a line, and in a binary file (whose
/// lines can be very long) also behind zeros.
fn block_end(text: &str, start: usize, cfg: &LineConfig) -> usize {
    let bytes = text.as_bytes();
    let mut i = start.saturating_add(BLOCK);
    while i < bytes.len() {
        let ends = match bytes[i] {
            b'\n' => true,
            b'\r' => cfg.cr_line_ends && bytes.get(i + 1) != Some(&b'\n'),
            0 => cfg.binary && bytes[i - 1] == 0,
            _ => false,
        };
        i += 1;
        if ends {
            return i;
        }
    }
    bytes.len()
}

/// How the lines that count are chosen.
#[derive(Clone, Copy, PartialEq)]
enum Choose {
    /// Those for which the expression is true.
    True,
    /// The whole text matched: those with a hit of a non-negated term.
    Hits,
}

impl BoolMatcher {
    fn find(&self, text: &str, cfg: &LineConfig) -> Option<TextMatch> {
        if !self.prefilter.is_empty() && !self.prefilter.iter().any(|p| p.is_match(text)) {
            return None;
        }
        let choose = if !self.whole_text {
            Choose::True
        } else if needs_places(&self.expr.root) {
            return self.find_whole(text, cfg);
        } else {
            let mut known = vec![None; self.terms.len()];
            if !self.is_true(&self.expr.root, text, cfg, &mut known) {
                return None;
            }
            Choose::Hits
        };
        let mut result = TextMatch::default();
        let mut found = false;
        let mut number = cfg.first_line_number;
        let mut start = 0;
        loop {
            let end = block_end(text, start, cfg);
            let lines = Lines::split(&text[start..end], cfg.cr_line_ends);
            found |= self.find_block(text, start, &lines, number, choose, cfg, &mut result);
            number += lines.len() as u64;
            start = end;
            if start >= text.len() {
                break;
            }
        }
        (found || choose == Choose::Hits).then_some(result)
    }

    /// Whether the expression is true for a whole text, when only the terms count and not where
    /// they are.
    fn is_true(
        &self,
        node: &Node,
        text: &str,
        cfg: &LineConfig,
        known: &mut [Option<bool>],
    ) -> bool {
        match node {
            Node::Term(i) => *known[*i].get_or_insert_with(|| self.occurs(*i, text, cfg)),
            Node::And(a, b) => {
                self.is_true(a, text, cfg, known) && self.is_true(b, text, cfg, known)
            }
            Node::Or(a, b) => {
                self.is_true(a, text, cfg, known) || self.is_true(b, text, cfg, known)
            }
            Node::Not(a) => !self.is_true(a, text, cfg, known),
            Node::Near { .. } | Node::Lines { .. } => false,
        }
    }

    /// Whether a term is in any line of a text.
    fn occurs(&self, term: usize, text: &str, cfg: &LineConfig) -> bool {
        let mut start = 0;
        while start < text.len() {
            let end = block_end(text, start, cfg);
            let block = &text[start..end];
            let lines = Lines::split(block, cfg.cr_line_ends);
            if !collect_occurrences(&self.terms[term], block, &lines).is_empty() {
                return true;
            }
            start = end;
        }
        false
    }

    /// Adds the lines that count in the block of `text` that starts at `start`. Its first line
    /// has the number `number`. Returns whether there was any.
    #[allow(clippy::too_many_arguments)]
    fn find_block(
        &self,
        text: &str,
        start: usize,
        lines: &Lines,
        number: u64,
        choose: Choose,
        cfg: &LineConfig,
        result: &mut TextMatch,
    ) -> bool {
        let block = &text[start..start + lines.size];
        let eval = self.evaluate(block, lines, number);
        let candidates: BTreeSet<usize> = if self.without_terms && choose == Choose::True {
            (0..lines.len()).collect()
        } else {
            let all = choose == Choose::True;
            eval.occs
                .iter()
                .enumerate()
                .filter(|(i, _)| all || self.positive[*i])
                .flat_map(|(_, v)| v.iter().map(|o| o.line))
                .collect()
        };
        let mut found = false;
        for line in candidates {
            if choose == Choose::Hits || eval.eval_line(&self.expr.root, line) {
                found = true;
                self.add_line(text, start, lines, number, line, &eval, cfg, result);
            }
        }
        found
    }

    /// Searches a text whose hits all have to be known at once.
    fn find_whole(&self, text: &str, cfg: &LineConfig) -> Option<TextMatch> {
        let lines = Lines::split(text, cfg.cr_line_ends);
        let eval = self.evaluate(text, &lines, cfg.first_line_number);
        if !eval.eval_text(&self.expr.root, &mut Vec::new()) {
            return None;
        }
        let with_hits: BTreeSet<usize> = eval
            .occs
            .iter()
            .zip(&self.positive)
            .filter(|(_, positive)| **positive)
            .flat_map(|(v, _)| v.iter().map(|o| o.line))
            .collect();
        let mut result = TextMatch::default();
        for line in with_hits {
            let number = cfg.first_line_number;
            self.add_line(text, 0, &lines, number, line, &eval, cfg, &mut result);
        }
        Some(result)
    }

    /// Finds the hits of all terms.
    fn evaluate<'t>(&self, text: &'t str, lines: &Lines, number: u64) -> Eval<'t> {
        let occs: Vec<Vec<Occ>> = if self.exact_prefilter && self.terms.len() > MANY_TERMS {
            let mut with_any = BTreeSet::new();
            for any in &self.prefilter {
                let mut last = usize::MAX;
                any.for_each(text, &mut |s, _| {
                    let line = lines.line_of(s);
                    if line != last {
                        with_any.insert(line);
                        last = line;
                    }
                    true
                });
            }
            let in_lines = |term: &TermMatcher| {
                let mut occs = Vec::new();
                for &line in &with_any {
                    let start = lines.starts[line];
                    term.for_each(lines.text(text, line), &mut |s, e| {
                        occs.push(Occ {
                            line,
                            start: start + s,
                            end: start + e,
                        });
                        true
                    });
                }
                occs
            };
            self.terms.iter().map(in_lines).collect()
        } else {
            self.terms
                .iter()
                .map(|t| collect_occurrences(t, text, lines))
                .collect()
        };
        Eval {
            text,
            max_span: occs
                .iter()
                .map(|v| v.iter().map(|o| o.end - o.start).max().unwrap_or(0))
                .collect(),
            occs,
            first_line_number: number,
            near_default: self.near_distance,
        }
    }

    /// Adds a line that counts, with its hits, to the result.
    #[allow(clippy::too_many_arguments)]
    fn add_line(
        &self,
        text: &str,
        start: usize,
        lines: &Lines,
        number: u64,
        line: usize,
        eval: &Eval<'_>,
        cfg: &LineConfig,
        result: &mut TextMatch,
    ) {
        let first = lines.starts[line];
        let mut spans: Vec<(usize, usize)> = eval
            .occs
            .iter()
            .zip(&self.positive)
            .filter(|(_, positive)| **positive)
            .flat_map(|(v, _)| line_range(v, line).iter())
            .map(|o| (o.start - first, o.end - first))
            .collect();
        spans.sort_unstable();
        let spans = merge_spans(spans);
        result.hit_count += spans.len() as u64;
        if cfg.binary {
            let place = (start + first, start + lines.ends[line]);
            add_passages(result, text, place, &spans, cfg);
            return;
        }
        result.matched_lines += 1;
        if result.lines.len() < cfg.max_lines {
            let cfg = LineConfig {
                first_line_number: number,
                ..*cfg
            };
            result
                .lines
                .push(build_line(text, start, lines, (line, line), spans, &cfg));
        }
    }
}

/// Whether it matters where the terms of an expression are.
fn needs_places(node: &Node) -> bool {
    match node {
        Node::Term(_) => false,
        Node::And(a, b) | Node::Or(a, b) => needs_places(a) || needs_places(b),
        Node::Not(a) => needs_places(a),
        Node::Near { .. } | Node::Lines { .. } => true,
    }
}

fn merge_spans(spans: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
    for (s, e) in spans {
        match out.last_mut() {
            Some(last) if s < last.1 => last.1 = last.1.max(e),
            _ => out.push((s, e)),
        }
    }
    out
}

/// Adds the readable passages around the hits `spans` in the line at `start..end`.
fn add_passages(
    result: &mut TextMatch,
    text: &str,
    (start, end): (usize, usize),
    spans: &[(usize, usize)],
    cfg: &LineConfig,
) {
    let body = &text[start..end];
    crate::binary::passages(
        body,
        spans,
        cfg.max_line_chars,
        &mut |(from, to), places| {
            result.matched_lines += 1;
            if result.lines.len() < cfg.max_lines {
                result.lines.push(LineHit {
                    // The first match, or the start of a passage without one.
                    number: (start + places.first().map_or(from, |p| p.0)) as u64,
                    text: crate::binary::readable(&body[from..to]),
                    spans: places
                        .iter()
                        .map(|(s, e)| (s - from, e.min(&to) - from))
                        .collect(),
                    before: Vec::new(),
                    after: Vec::new(),
                });
            }
        },
    );
}

/// The line breaks before (`back`) or behind the place `at`, up to `count` of them.
fn neighbours(text: &str, at: usize, count: usize, back: bool, cr: bool) -> Vec<String> {
    let bytes = text.as_bytes();
    let is_end =
        |i: usize| bytes[i] == b'\n' || cr && bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n');
    if count == 0 {
        return Vec::new();
    }
    let (mut from, mut to) = (at, at);
    if back {
        // `at` is behind a line break.
        let mut left = count;
        from = from.saturating_sub(1);
        while from > 0 && {
            left -= usize::from(is_end(from - 1));
            left > 0
        } {
            from -= 1;
        }
    } else {
        let mut left = count;
        while to < bytes.len() && left > 0 {
            left -= usize::from(is_end(to));
            to += 1;
        }
    }
    if from == to {
        return Vec::new();
    }
    let lines = Lines::split(&text[from..to], cr);
    (0..lines.len())
        .map(|l| lines.text(&text[from..to], l).to_string())
        .collect()
}

/// The lines `first` to `last` of the block of `text` that starts at `start`, for the result.
fn build_line(
    text: &str,
    start: usize,
    lines: &Lines,
    (first, last): (usize, usize),
    spans: Vec<(usize, usize)>,
    cfg: &LineConfig,
) -> LineHit {
    let from = start + lines.starts[first];
    let body = &text[from..start + lines.ends[last]];
    let (line_text, spans) = match cfg.max_line_chars {
        Some(max) if body.len() > max && max > 0 => truncate_around(body, spans, max),
        _ => (body.to_string(), spans),
    };
    // The next line can be in the next block.
    let next = start + lines.starts.get(last + 1).copied().unwrap_or(lines.size);
    LineHit {
        number: cfg.first_line_number + first as u64,
        text: line_text,
        spans,
        before: neighbours(text, from, cfg.context, true, cfg.cr_line_ends),
        after: neighbours(text, next, cfg.context, false, cfg.cr_line_ends),
    }
}

pub(crate) fn floor_boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Cuts `body` to roughly `max` bytes centred on the first hit, marking cuts with "…".
fn truncate_around(
    body: &str,
    spans: Vec<(usize, usize)>,
    max: usize,
) -> (String, Vec<(usize, usize)>) {
    let anchor = spans.first().map_or(0, |s| s.0);
    let start = floor_boundary(body, anchor.saturating_sub(max / 2));
    let end = floor_boundary(body, start.saturating_add(max));
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    let shift = out.len();
    out.push_str(&body[start..end]);
    if end < body.len() {
        out.push('…');
    }
    let spans = spans
        .into_iter()
        .filter(|&(s, e)| e > start && s < end)
        .map(|(s, e)| (s.max(start) - start + shift, e.min(end) - start + shift))
        .collect();
    (out, spans)
}

fn find_multiline(re: &Re, max_lines: usize, text: &str, cfg: &LineConfig) -> Option<TextMatch> {
    // Matches that start on the same line: the first and last line, and their places.
    type Group = (usize, usize, Vec<(usize, usize)>);
    let mut lines: Option<Lines> = None;
    let mut result = TextMatch::default();
    let add = |(first, last, spans): Group, lines: &Lines, result: &mut TextMatch| {
        let (base, end) = (lines.starts[first], lines.ends[last]);
        // A match can start or end with the line break, which is not part of the line.
        let spans: Vec<_> = spans
            .into_iter()
            .map(|(s, e)| (s.min(end) - base, e.min(end).max(s.min(end)) - base))
            .collect();
        if cfg.binary {
            add_passages(result, text, (base, end), &spans, cfg);
            return;
        }
        result.matched_lines += 1;
        if result.lines.len() < cfg.max_lines {
            result
                .lines
                .push(build_line(text, 0, lines, (first, last), spans, cfg));
        }
    };
    let mut open: Option<Group> = None;
    re.for_each(text, &mut |s, e| {
        let lines = lines.get_or_insert_with(|| Lines::split(text, cfg.cr_line_ends));
        let first = lines.line_of(s);
        let last = lines.line_of(e.saturating_sub(1).max(s));
        if last - first + 1 > max_lines {
            return true;
        }
        result.hit_count += 1;
        match &mut open {
            Some(g) if g.0 == first => {
                g.1 = g.1.max(last);
                g.2.push((s, e));
            }
            _ => {
                if let Some(done) = open.replace((first, last, vec![(s, e)])) {
                    add(done, lines, &mut result);
                }
            }
        }
        true
    });
    if let (Some(done), Some(lines)) = (open, &lines) {
        add(done, lines, &mut result);
    }
    (result.hit_count > 0).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> TextMatchOptions {
        TextMatchOptions::default()
    }

    fn matcher(expr: &str, ty: ExprType, o: TextMatchOptions) -> TextMatcher {
        TextMatcher::new(expr, ty, &o, None).unwrap()
    }

    fn line_numbers(m: &TextMatcher, text: &str) -> Vec<u64> {
        m.find(text, &LineConfig::default())
            .map(|r| r.lines.iter().map(|l| l.number).collect())
            .unwrap_or_default()
    }

    const DOC: &str = "Alpha list\nBeta version of Alpha\nnothing here\nBeta only\n";

    #[test]
    fn line_by_line_and() {
        let m = matcher("Alpha AND Beta", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, DOC), vec![2]);
        assert!(m.find("Alpha\nBeta\n", &LineConfig::default()).is_none());
    }

    #[test]
    fn whole_file_and() {
        let o = TextMatchOptions {
            whole_text: true,
            ..opts()
        };
        let m = matcher("Alpha AND Beta", ExprType::Boolean, o);
        let r = m.find("Alpha\nBeta\n", &LineConfig::default()).unwrap();
        assert_eq!(r.lines.len(), 2);
        let m = matcher("invoice NOT payment", ExprType::Boolean, o);
        assert!(
            m.find("invoice\nmore invoice\n", &LineConfig::default())
                .is_some()
        );
        assert!(
            m.find("invoice\npayment\n", &LineConfig::default())
                .is_none()
        );
    }

    #[test]
    fn or_not_and_case() {
        let m = matcher("invoice OR payment", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, "a invoice\nb\nPayment c\n"), vec![1, 3]);
        let m = matcher("invoice NOT payment", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, "invoice payment\ninvoice\n"), vec![2]);
        let cs = TextMatchOptions {
            case_sensitive: true,
            ..opts()
        };
        let m = matcher("Invoice", ExprType::Boolean, cs);
        assert_eq!(line_numbers(&m, "invoice\nInvoice\n"), vec![2]);
    }

    #[test]
    fn partial_words_and_wildcards() {
        let m = matcher("bird", ExprType::Boolean, opts());
        assert_eq!(
            line_numbers(&m, "bird\nbirding\nredbird\ncat\n"),
            vec![1, 2, 3]
        );
        let m = matcher("bird*", ExprType::Boolean, opts());
        assert_eq!(
            line_numbers(&m, "bird\nbirding\nredbird\ncat\n"),
            vec![1, 2, 3]
        );
        let m = matcher("\"bird*\"", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, "bird\nbird*\n"), vec![2]);
        let m = matcher("b?rd", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, "bard\nbrd\n"), vec![1]);
    }

    #[test]
    fn whole_word_type() {
        let m = matcher("bird", ExprType::WholeWord, opts());
        assert_eq!(line_numbers(&m, "bird\nbirding\nredbird\n"), vec![1]);
    }

    #[test]
    fn boolean_regex_type() {
        let m = matcher("[0-9]+ AND payment", ExprType::BooleanRegex, opts());
        assert_eq!(line_numbers(&m, "payment 12\npayment\n42\n"), vec![1]);
        let m = matcher(
            "\"[a-z]+@[a-z]+\" NOT \"\\.(com|net)\"",
            ExprType::BooleanRegex,
            opts(),
        );
        assert_eq!(line_numbers(&m, "a@b.org\nc@d.com\n"), vec![1]);
    }

    #[test]
    fn regex_operator_and_plain_and_regex_types() {
        let m = matcher("invoice AND REGEX \"\\d{5,6}\"", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, "invoice 12345\ninvoice 12\n"), vec![1]);
        let m = matcher("a+b", ExprType::Plain, opts());
        assert_eq!(line_numbers(&m, "a+b\naab\n"), vec![1]);
        let m = matcher("a+b", ExprType::Regex, opts());
        assert_eq!(line_numbers(&m, "a+b\naab\n"), vec![2]);
        // Perl syntax: look-behind.
        let m = matcher("(?<=\\$)\\d+", ExprType::Regex, opts());
        assert_eq!(line_numbers(&m, "cost $12\ncost 12\n"), vec![1]);
        let classic = TextMatchOptions {
            regex_syntax: RegexSyntax::Classic,
            ..opts()
        };
        assert!(TextMatcher::new("(?<=\\$)\\d+", ExprType::Regex, &classic, None).is_err());
    }

    #[test]
    fn near_operator() {
        let m = matcher("invoice NEAR:5 payment", ExprType::Boolean, opts());
        assert_eq!(
            line_numbers(&m, "invoice a payment\ninvoice is far from the payment\n"),
            vec![1]
        );
        let m = matcher("invoice NEAR payment", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, "payment then invoice\n"), vec![1]);
        let o = TextMatchOptions {
            whole_text: true,
            ..opts()
        };
        let m = matcher("invoice NEAR:3 payment", ExprType::Boolean, o);
        assert!(
            m.find("invoice\npayment\n", &LineConfig::default())
                .is_some()
        );
    }

    #[test]
    fn fuzzy_operator() {
        let m = matcher("FUZZY separate", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, "seperate\nunrelated\n"), vec![1]);
        let m = matcher("seperate", ExprType::Fuzzy, opts());
        assert_eq!(line_numbers(&m, "separate\n"), vec![1]);
    }

    #[test]
    fn line_range_operator() {
        let text = "river delta\nx\nriver delta\nx\nx\nx\n";
        let m = matcher("LINERANGE:3-5 (river AND delta)", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, text), vec![3]);
        let m = matcher("LINERANGE:4+ river", ExprType::Boolean, opts());
        assert!(m.find(text, &LineConfig::default()).is_none());
        let o = TextMatchOptions {
            whole_text: true,
            ..opts()
        };
        let m = matcher("LINERANGE:1-2 delta AND x", ExprType::Boolean, o);
        assert!(m.find(text, &LineConfig::default()).is_some());
        let m = matcher("LINERANGE:2-2 delta", ExprType::Boolean, o);
        assert!(m.find(text, &LineConfig::default()).is_none());
    }

    #[test]
    fn lone_not_matches_lines_without_term() {
        let m = matcher("NOT secret", ExprType::Boolean, opts());
        assert_eq!(line_numbers(&m, "secret\npublic\n"), vec![2]);
    }

    #[test]
    fn spans_counts_and_limits() {
        let m = matcher("ab", ExprType::Boolean, opts());
        let cfg = LineConfig {
            max_lines: 1,
            context: 1,
            ..LineConfig::default()
        };
        let r = m.find("x\nab ab\nab\ny\n", &cfg).unwrap();
        assert_eq!(r.hit_count, 3);
        assert_eq!(r.matched_lines, 2);
        assert_eq!(r.lines.len(), 1);
        assert_eq!(r.lines[0].spans, vec![(0, 2), (3, 5)]);
        assert_eq!(r.lines[0].before, vec!["x"]);
        assert_eq!(r.lines[0].after, vec!["ab"]);
    }

    #[test]
    fn crlf_and_cr_line_ends() {
        let m = matcher("b", ExprType::Boolean, opts());
        let r = m.find("a\r\nb\r\n", &LineConfig::default()).unwrap();
        assert_eq!(r.lines[0].number, 2);
        assert_eq!(r.lines[0].text, "b");
        assert!(
            m.find("a\rb", &LineConfig::default())
                .is_some_and(|r| r.lines[0].number == 1)
        );
        let cr = LineConfig {
            cr_line_ends: true,
            ..LineConfig::default()
        };
        assert_eq!(m.find("a\rb", &cr).unwrap().lines[0].number, 2);
    }

    #[test]
    fn regex_never_spans_lines_in_line_mode() {
        let m = matcher("a\\s+b", ExprType::Regex, opts());
        assert!(m.find("a\nb\n", &LineConfig::default()).is_none());
        assert_eq!(line_numbers(&m, "a\nb\na  b\n"), vec![3]);
    }

    #[test]
    fn multiline_regex() {
        let m = matcher("begin\\s+end", ExprType::MultiLineRegex, opts());
        let r = m.find("x\nbegin\n  end\n", &LineConfig::default()).unwrap();
        assert_eq!(r.lines[0].number, 2);
        assert_eq!(r.lines[0].text, "begin\n  end");
        let tight = TextMatchOptions {
            multiline_max_lines: 1,
            ..opts()
        };
        let m = matcher("begin\\s+end", ExprType::MultiLineRegex, tight);
        assert!(m.find("begin\nend\n", &LineConfig::default()).is_none());
    }

    #[test]
    fn truncates_long_lines_around_hit() {
        let m = matcher("needle", ExprType::Boolean, opts());
        let text = format!("{}needle{}", "a".repeat(100), "b".repeat(100));
        let cfg = LineConfig {
            max_line_chars: Some(20),
            ..LineConfig::default()
        };
        let r = m.find(&text, &cfg).unwrap();
        let line = &r.lines[0];
        let (s, e) = line.spans[0];
        assert_eq!(&line.text[s..e], "needle");
        assert!(line.text.starts_with('…') && line.text.ends_with('…'));
    }

    #[test]
    fn matches_of_line_breaks_stay_within_the_line() {
        for text in ["ab\r\ncd\r\n", "ab\ncd\n", "\r\n\r\n", "ab\n"] {
            for pattern in [r"\s", r"\n", r"(?s).{0,2}\s", r"\s+c?", r"\r?\n"] {
                let m = matcher(pattern, ExprType::MultiLineRegex, opts());
                for binary in [false, true] {
                    let cfg = LineConfig {
                        binary,
                        ..LineConfig::default()
                    };
                    let r = m.find(text, &cfg).unwrap();
                    for l in &r.lines {
                        for &(s, e) in &l.spans {
                            assert!(l.text.get(s..e).is_some(), "{pattern} in {text:?}: {l:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn anchors_are_those_of_lines() {
        let text = "a\nfoo bar\nb foo\r\nfoo\r\n\nfoo";
        for syntax in [RegexSyntax::Perl, RegexSyntax::Classic] {
            let o = TextMatchOptions {
                regex_syntax: syntax,
                ..opts()
            };
            for (pattern, wanted) in [
                ("^foo", vec![2, 4, 6]),
                ("foo$", vec![3, 4, 6]),
                ("^foo$", vec![4, 6]),
                (r"\Afoo\z", vec![4, 6]),
                (r"^(a|b)\b", vec![1, 3]),
                (r"[^o]$", vec![1, 2]),
                (r"[$^x]", vec![]),
            ] {
                let m = matcher(pattern, ExprType::Regex, o);
                assert_eq!(line_numbers(&m, text), wanted, "{pattern} {syntax:?}");
                let whole = TextMatchOptions {
                    whole_text: true,
                    ..o
                };
                let m = matcher(pattern, ExprType::Regex, whole);
                assert_eq!(line_numbers(&m, text), wanted, "{pattern} {syntax:?}");
            }
            let m = matcher(r#"REGEX "^foo" AND bar"#, ExprType::Boolean, o);
            assert_eq!(line_numbers(&m, text), vec![2]);
            // In expressions over several lines, `$` is in front of CR LF as well.
            let m = matcher(r"foo$\r?\nfoo$", ExprType::MultiLineRegex, o);
            assert_eq!(line_numbers(&m, text), vec![3], "{syntax:?}");
        }
        assert!(!crate::re::has_anchors(r"\$5 [^a$] \^ []^]"));
        assert!(crate::re::has_anchors(r"a|[]]$"));
    }

    #[test]
    fn blocks_change_nothing() {
        // Lines of different lengths; each line is looked at on its own for comparison.
        let mut text = String::new();
        for i in 0..300usize {
            text.push_str(&"xy ".repeat(i * 7 % 11));
            if i % 3 == 0 {
                text.push_str("one");
            }
            if i % 5 == 0 {
                text.push_str(" two");
            }
            text.push_str(["\n", "\r\n", "\n\n"][i % 3]);
        }
        let lines: Vec<&str> = text.lines().collect();
        for (expression, wanted) in [
            ("one", (|l| l.contains("one")) as fn(&str) -> bool),
            ("one AND two", |l| l.contains("one") && l.contains("two")),
            ("one NOT two", |l| l.contains("one") && !l.contains("two")),
            ("NOT one", |l| !l.contains("one")),
            (
                "one OR two OR a1 OR a2 OR a3 OR a4 OR a5 OR a6 OR a7",
                |l| l.contains("one") || l.contains("two"),
            ),
        ] {
            let cfg = LineConfig {
                context: 2,
                max_lines: 50,
                ..LineConfig::default()
            };
            let m = matcher(expression, ExprType::Boolean, opts());
            let r = m.find(&text, &cfg).unwrap();
            let all: Vec<usize> = (0..lines.len()).filter(|i| wanted(lines[*i])).collect();
            assert_eq!(r.matched_lines as usize, all.len(), "{expression}");
            assert_eq!(r.lines.len(), all.len().min(50));
            for (hit, i) in r.lines.iter().zip(all) {
                assert_eq!((hit.number as usize, hit.text.as_str()), (i + 1, lines[i]));
                assert_eq!(
                    hit.before,
                    lines[i.saturating_sub(2)..i],
                    "{expression} {i}"
                );
                let after = &lines[(i + 1).min(lines.len())..(i + 3).min(lines.len())];
                assert_eq!(hit.after, after, "{expression} {i}");
            }
        }
    }

    #[test]
    fn first_line_number_offset() {
        let m = matcher("x", ExprType::Boolean, opts());
        let cfg = LineConfig {
            first_line_number: 0,
            ..LineConfig::default()
        };
        assert_eq!(m.find("x\n", &cfg).unwrap().lines[0].number, 0);
    }

    #[test]
    fn empty_text_and_is_match() {
        let m = matcher("x", ExprType::Boolean, opts());
        assert!(m.find("", &LineConfig::default()).is_none());
        assert!(m.is_match("a x b"));
        let not = matcher("NOT x", ExprType::Boolean, opts());
        assert!(not.is_match(""));
    }
}
