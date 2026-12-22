// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! PDF documents: their text, with the place of every piece on the page, and pictures of pages.

mod text;

use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro::hayro_interpret::hayro_syntax::{LoadPdfError, Pdf};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{Context, InterpreterCache, InterpreterSettings, interpret_page};
use hayro::kurbo::Rect;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

/// Most pixels a page's picture may have.
const MAX_PIXELS: f32 = 60_000_000.0;

/// A line of text on a page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub text: String,
    /// For each letter or group of letters: where it starts in `text`, and its place.
    pub places: Vec<(usize, Place)>,
}

/// A rectangle on a page: left, top, right and bottom, in points from the top left corner.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Place {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Line {
    /// The place of a part of the text (byte offsets).
    pub fn place(&self, from: usize, to: usize) -> Option<Place> {
        let ends = self.places.iter().skip(1).map(|p| p.0);
        self.places
            .iter()
            .zip(ends.chain([self.text.len()]))
            .filter(|((start, _), end)| *start < to && *end > from)
            .map(|((_, place), _)| *place)
            .reduce(|a, b| Place {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            })
    }
}

/// A picture of a page: opaque RGBA pixels, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// An open PDF document.
pub struct Document(Pdf);

impl Document {
    pub fn open(bytes: Vec<u8>) -> Result<Document, String> {
        match Pdf::new(bytes) {
            Ok(pdf) => Ok(Document(pdf)),
            Err(LoadPdfError::Decryption(_)) => {
                Err("the PDF is protected with a password or an unknown encryption".into())
            }
            Err(LoadPdfError::Invalid) => Err("not a readable PDF document".into()),
        }
    }

    pub fn page_count(&self) -> usize {
        self.0.pages().len()
    }

    /// Width and height of a page in points; pages count from 0.
    pub fn page_size(&self, page: usize) -> Option<(f32, f32)> {
        self.0.pages().get(page).map(Page::render_dimensions)
    }

    /// The text lines of a page.
    pub fn lines(&self, page: usize) -> Vec<Line> {
        let cache = InterpreterCache::new();
        self.0
            .pages()
            .get(page)
            .map(|p| collect(p, &cache).lines())
            .unwrap_or_default()
    }

    /// The text of the whole document, with an empty line after each page.
    pub fn text(&self) -> String {
        let cache = InterpreterCache::new();
        let mut out = String::new();
        for page in self.0.pages().iter() {
            for line in collect(page, &cache).lines() {
                out.push_str(&line.text);
                out.push('\n');
            }
            out.push('\n');
        }
        out
    }

    /// Whether a picture covers a good part of the page, as on scanned pages.
    pub fn is_scan(&self, page: usize) -> bool {
        self.0.pages().get(page).is_some_and(|p| {
            let (w, h) = p.render_dimensions();
            let picture = collect(p, &InterpreterCache::new()).picture;
            picture.is_some_and(|(area, _)| area > f64::from(w * h) / 3.0)
        })
    }

    /// The scale for recognising a page's text. Scans get their own resolution; everything else
    /// 300 dots per inch, or less when the page is very large.
    pub fn scan_scale(&self, page: usize) -> f32 {
        const USUAL: f32 = 300.0 / 72.0;
        /// The longer side of an A4 page with 300 dots per inch.
        const SIDE: f32 = 3508.0;
        let Some(page) = self.0.pages().get(page) else {
            return USUAL;
        };
        let (w, h) = page.render_dimensions();
        let side = w.max(h).max(1.0);
        match collect(page, &InterpreterCache::new()).picture {
            Some((area, scale)) if area > f64::from(w * h) / 3.0 => {
                (scale as f32).clamp(1000.0 / side, 2.0 * SIDE / side)
            }
            _ => USUAL.min(SIDE / side),
        }
    }

    /// Draws a page; `scale` is in pixels per point (72 points are one inch). Very large
    /// pictures are made smaller.
    pub fn render(&self, page: usize, scale: f32) -> Option<Picture> {
        let page = self.0.pages().get(page)?;
        let (w, h) = page.render_dimensions();
        if !(w > 0.0 && h > 0.0) {
            return None;
        }
        let scale = scale
            .min((MAX_PIXELS / (w * h)).sqrt())
            .min(f32::from(u16::MAX) / w.max(h));
        let picture = hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        Some(Picture {
            width: picture.width().into(),
            height: picture.height().into(),
            rgba: picture.data_as_u8_slice().to_vec(),
        })
    }
}

fn collect<'a>(page: &'a Page<'a>, cache: &InterpreterCache<'a>) -> text::Collector {
    let (w, h) = page.render_dimensions();
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, w.into(), h.into()),
        cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    let mut found = text::Collector::default();
    interpret_page(page, &mut context, &mut found);
    found
}
