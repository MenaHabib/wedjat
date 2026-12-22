// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Puts the letters of a page together to words and lines, from their places.

use crate::{Line, Place};
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Device, DrawMode, DrawProps, Image, ImageDrawProps, SoftMask,
};
use hayro::kurbo::{BezPath, Point, Rect, Vec2};
use unicode_normalization::UnicodeNormalization;

/// A gap wider than this part of the letter size separates words.
const WORD_GAP: f64 = 0.15;
/// Letters further apart across the line than this part of their size are on different lines.
const LINE_GAP: f64 = 0.5;

struct Letter {
    text: String,
    /// Start and end on the baseline.
    from: Point,
    to: Point,
    size: f64,
}

impl Letter {
    fn direction(&self) -> Vec2 {
        let along = self.to - self.from;
        if along.hypot() > 1e-6 {
            along / along.hypot()
        } else {
            Vec2::new(1.0, 0.0)
        }
    }

    /// The box around the letter: most of its height is above the baseline.
    fn place(&self) -> Place {
        let along = self.direction();
        let up = Vec2::new(along.y, -along.x) * self.size;
        let corners = [
            self.from + up * 0.85,
            self.to + up * 0.85,
            self.from - up * 0.25,
            self.to - up * 0.25,
        ];
        let least = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::INFINITY, f64::min);
        Place {
            left: least(|p| p.x) as f32,
            top: least(|p| p.y) as f32,
            right: -least(|p| -p.x) as f32,
            bottom: -least(|p| -p.y) as f32,
        }
    }
}

/// Collects the letters a page draws, and the size of its largest picture.
#[derive(Default)]
pub struct Collector {
    letters: Vec<Letter>,
    /// Its area on the page, and its pixels per point.
    pub picture: Option<(f64, f64)>,
}

/// The special shapes of Arabic letters, and ligatures such as `ﬁ`, as the letters people type.
fn plain(text: &str) -> String {
    let special = |c: char| matches!(u32::from(c), 0xFB00..=0xFDFF | 0xFE70..=0xFEFE);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if special(c) {
            out.extend(std::iter::once(c).nfkc());
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

impl<'a> Device<'a> for Collector {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => plain(c.encode_utf8(&mut [0; 4])),
                Some(BfString::String(s)) => plain(&s),
                // Fonts that don't say what their letters are mostly use the usual codes.
                None => match glyph.char_code() {
                    c @ (0x20..=0x7E | 0xA0..=0xFF) => char::from_u32(c).into_iter().collect(),
                    _ => String::new(),
                },
            };
            if text.is_empty() {
                continue;
            }
            let width = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            };
            // Letters are described in thousandths of their size.
            let place = props.transform * glyph.transform();
            let from = place * Point::ZERO;
            let to = place * Point::new(f64::from(width.unwrap_or(0.0)), 0.0);
            let size = (place * Point::new(0.0, 1000.0) - from).hypot();
            if [from.x, from.y, to.x, to.y, size]
                .iter()
                .all(|v| v.is_finite())
            {
                self.letters.push(Letter {
                    text,
                    from,
                    to,
                    size: size.max(0.1),
                });
            }
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_clip_rect(&mut self, _: &Rect) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        // The transform is for the pixels of the picture.
        let pixel = props.transform.determinant().abs();
        let area = pixel * f64::from(image.width()) * f64::from(image.height());
        if pixel > 0.0 && area.is_finite() && self.picture.is_none_or(|(a, _)| area > a) {
            self.picture = Some((area, 1.0 / pixel.sqrt()));
        }
    }
    fn draw_rect(&mut self, _: &Rect, _: DrawProps<'a>, _: &DrawMode) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn right_to_left(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(u32::from(c), 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE | 0x10800..=0x10FFF
            | 0x1E800..=0x1EFFF)
    })
}

impl Collector {
    /// The lines, in the order the page draws them.
    pub fn lines(&self) -> Vec<Line> {
        self.letters
            .chunk_by(|a, b| {
                let along = a.direction();
                let gap = b.from - a.from;
                let across = (gap.x * along.y - gap.y * along.x).abs();
                across <= a.size.max(b.size) * LINE_GAP
            })
            .map(line)
            .filter(|l| !l.text.is_empty())
            .collect()
    }
}

/// How many of the letters, from the first, are one stretch of right-to-left text. Spaces and
/// signs count when more such text follows them.
fn stretch(letters: &[Letter]) -> usize {
    let mut end = 0;
    for (i, l) in letters.iter().enumerate() {
        if right_to_left(&l.text) {
            end = i + 1;
        } else if l.text.chars().any(char::is_alphanumeric) {
            break;
        }
    }
    end
}

fn line(letters: &[Letter]) -> Line {
    let mut out = Line::default();
    let mut previous: Option<&Letter> = None;
    let mut rest = letters;
    while !rest.is_empty() {
        let rtl = stretch(rest);
        let (part, after) = rest.split_at(rtl.max(1));
        rest = after;
        let mut part: Vec<&Letter> = part.iter().collect();
        if rtl > 1 {
            // Some programs write such text from left to right: into reading order.
            part.sort_by(|a, b| b.from.x.total_cmp(&a.from.x));
        }
        for l in part {
            if let Some(p) = previous {
                let gap = if rtl > 1 {
                    p.from.x.min(p.to.x) - l.from.x.max(l.to.x)
                } else {
                    (l.from - p.to).dot(p.direction())
                };
                let size = p.size.max(l.size);
                let apart = gap > size * WORD_GAP || gap < -size;
                if apart
                    && !out.text.ends_with(char::is_whitespace)
                    && !l.text.starts_with(char::is_whitespace)
                {
                    out.text.push(' ');
                }
            }
            out.places.push((out.text.len(), l.place()));
            out.text.push_str(&l.text);
            previous = Some(l);
        }
    }
    out.text.truncate(out.text.trim_end().len());
    let len = out.text.len();
    out.places.retain(|p| p.0 < len);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters of the size 10, each 5 wide, at the given places.
    fn page(letters: &[(&str, f64, f64)]) -> Vec<Line> {
        let letters = letters
            .iter()
            .map(|&(text, x, y)| Letter {
                text: plain(text),
                from: Point::new(x, y),
                to: Point::new(x + 5.0, y),
                size: 10.0,
            })
            .collect();
        Collector {
            letters,
            picture: None,
        }
        .lines()
    }

    fn texts(letters: &[(&str, f64, f64)]) -> Vec<String> {
        page(letters).into_iter().map(|l| l.text).collect()
    }

    #[test]
    fn words_and_lines() {
        let t = texts(&[
            ("H", 0.0, 10.0),
            ("i", 5.0, 10.0),
            ("y", 13.0, 10.0),
            ("o", 18.0, 10.0),
            ("u", 0.0, 22.0),
        ]);
        assert_eq!(t, ["Hi yo", "u"]);
    }

    #[test]
    fn right_to_left_text_in_reading_order() {
        // Written from right to left, and from left to right.
        let logical = [("ﻣ", 20.0, 10.0), ("ﺼ", 15.0, 10.0), ("ﺮ", 10.0, 10.0)];
        let visual = [("ﺮ", 10.0, 10.0), ("ﺼ", 15.0, 10.0), ("ﻣ", 20.0, 10.0)];
        assert_eq!(texts(&logical), ["مصر"]);
        assert_eq!(texts(&visual), ["مصر"]);
    }

    #[test]
    fn ligatures_and_places() {
        let lines = page(&[("ﬁ", 0.0, 10.0), ("n", 5.0, 10.0), ("d", 10.0, 10.0)]);
        assert_eq!(lines[0].text, "find");
        let place = lines[0].place(2, 4).unwrap();
        assert_eq!((place.left, place.right), (5.0, 15.0));
        assert!(place.top < 10.0 && place.bottom > 10.0);
        assert_eq!(lines[0].place(4, 4), None);
    }
}
