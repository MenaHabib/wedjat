// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Approximate (fuzzy) term matching using the optimal-string-alignment edit distance
//! (insertions, deletions, substitutions and adjacent transpositions each cost 1).

/// How different a word may be from the search term.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum FuzzySensitivity {
    /// One edit allowed (terms of 4+ characters).
    Close,
    /// Roughly one edit per four characters.
    #[default]
    Medium,
    /// Roughly one edit per three characters.
    Loose,
}

/// The largest edit distance accepted for a term of `len` characters.
pub fn max_distance(len: usize, sensitivity: FuzzySensitivity) -> usize {
    match sensitivity {
        FuzzySensitivity::Close => usize::from(len >= 4),
        FuzzySensitivity::Medium if len >= 3 => (len / 4).max(1),
        FuzzySensitivity::Medium => 0,
        FuzzySensitivity::Loose if len >= 3 => len.div_ceil(3),
        FuzzySensitivity::Loose => 0,
    }
}

/// Optimal-string-alignment distance between `a` and `b`, or `None` if it exceeds `max`.
pub fn distance_within(a: &[char], b: &[char], max: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let n = b.len();
    let mut prev2 = vec![0usize; n + 1];
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut cur = vec![0usize; n + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        let mut row_min = cur[0];
        for j in 1..=n {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur[j] = v;
            row_min = row_min.min(v);
        }
        if row_min > max {
            return None;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    let d = prev[n];
    (d <= max).then_some(d)
}

/// A compiled fuzzy term (one or more words).
#[derive(Debug, Clone)]
pub struct FuzzyTerm {
    term: Vec<char>,
    word_count: usize,
    max: usize,
    case_sensitive: bool,
}

impl FuzzyTerm {
    pub fn new(term: &str, sensitivity: FuzzySensitivity, case_sensitive: bool) -> Self {
        let words: Vec<String> = term.split_whitespace().map(str::to_string).collect();
        let joined = words.join(" ");
        let joined = if case_sensitive {
            joined
        } else {
            joined.to_lowercase()
        };
        let term: Vec<char> = joined.chars().collect();
        let max = max_distance(term.len(), sensitivity);
        FuzzyTerm {
            term,
            word_count: words.len().max(1),
            max,
            case_sensitive,
        }
    }

    /// Appends the byte spans of every word (or run of words) in `text` that is close enough.
    pub fn find_into(&self, text: &str, out: &mut Vec<(usize, usize)>) {
        let words = word_spans(text);
        if words.len() < self.word_count {
            return;
        }
        let mut candidate = String::new();
        for w in 0..=words.len() - self.word_count {
            let group = &words[w..w + self.word_count];
            let start = group[0].0;
            let end = group[self.word_count - 1].1;
            candidate.clear();
            for (i, (s, e)) in group.iter().enumerate() {
                if i > 0 {
                    candidate.push(' ');
                }
                candidate.push_str(&text[*s..*e]);
            }
            let char_len = candidate.chars().count();
            if char_len.abs_diff(self.term.len()) > self.max {
                continue;
            }
            let chars: Vec<char> = if self.case_sensitive {
                candidate.chars().collect()
            } else {
                candidate.chars().flat_map(char::to_lowercase).collect()
            };
            if distance_within(&chars, &self.term, self.max).is_some() {
                out.push((start, end));
            }
        }
    }
}

fn word_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        let is_word = c.is_alphanumeric() || c == '_' || c == '\'';
        match (is_word, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                spans.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        spans.push((s, text.len()));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn distances() {
        assert_eq!(
            distance_within(&chars("separate"), &chars("seperate"), 2),
            Some(1)
        );
        assert_eq!(distance_within(&chars("form"), &chars("from"), 1), Some(1));
        assert_eq!(
            distance_within(&chars("kitten"), &chars("sitting"), 2),
            None
        );
        assert_eq!(
            distance_within(&chars("kitten"), &chars("sitting"), 3),
            Some(3)
        );
    }

    #[test]
    fn thresholds() {
        assert_eq!(max_distance(9, FuzzySensitivity::Close), 1);
        assert_eq!(max_distance(3, FuzzySensitivity::Close), 0);
        assert_eq!(max_distance(9, FuzzySensitivity::Medium), 2);
        assert_eq!(max_distance(9, FuzzySensitivity::Loose), 3);
    }

    #[test]
    fn finds_misspellings() {
        let t = FuzzyTerm::new("separate", FuzzySensitivity::Close, false);
        let text = "It is Seperate, not separat or unseparated-ish.";
        let mut out = Vec::new();
        t.find_into(text, &mut out);
        let found: Vec<&str> = out.iter().map(|(s, e)| &text[*s..*e]).collect();
        assert_eq!(found, vec!["Seperate", "separat"]);
    }

    #[test]
    fn multi_word_terms() {
        let t = FuzzyTerm::new("red wine", FuzzySensitivity::Medium, false);
        let text = "a glass of Red Wien today";
        let mut out = Vec::new();
        t.find_into(text, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(&text[out[0].0..out[0].1], "Red Wien");
    }
}
