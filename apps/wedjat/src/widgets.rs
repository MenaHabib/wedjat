// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Small shared UI helpers.

use egui::text::LayoutJob;
use egui::{Color32, FontId, TextFormat, Ui};

/// Background of the search's matches.
pub const PRIMARY: Color32 = Color32::from_rgb(255, 210, 70);
/// Background of the viewer's local search.
pub const SECONDARY: Color32 = Color32::from_rgb(110, 210, 240);
/// Background where both overlap.
pub const OVERLAP: Color32 = Color32::from_rgb(250, 110, 110);

/// Backgrounds given to search terms in turn when term colours are on.
pub const TERM_COLOURS: [Color32; 10] = [
    Color32::from_rgb(255, 210, 70),
    Color32::from_rgb(140, 225, 140),
    Color32::from_rgb(255, 170, 205),
    Color32::from_rgb(160, 200, 255),
    Color32::from_rgb(255, 185, 120),
    Color32::from_rgb(205, 170, 255),
    Color32::from_rgb(210, 240, 110),
    Color32::from_rgb(255, 150, 140),
    Color32::from_rgb(130, 230, 220),
    Color32::from_rgb(230, 210, 160),
];

/// How a highlighted line is painted: match styles and source-code colours.
#[derive(Debug, Clone, Copy, Default)]
pub struct Paint<'a> {
    pub term_colours: bool,
    pub underline: bool,
    pub syntax: &'a [crate::syntax::Span],
}

impl<'a> Paint<'a> {
    pub fn new(look: crate::settings::Look, syntax: &'a [crate::syntax::Span]) -> Self {
        Paint {
            term_colours: look.term_colours,
            underline: look.underline,
            syntax,
        }
    }
}

/// The term index of the primary span covering `pos`, if any (`u8::MAX` = no term).
fn primary_at(spans: &[(usize, usize, u8)], pos: usize) -> Option<u8> {
    spans
        .iter()
        .find(|&&(s, e, _)| pos >= s && pos < e)
        .map(|&(_, _, t)| t)
}

fn in_spans(spans: &[(usize, usize)], pos: usize) -> bool {
    spans.iter().any(|&(s, e)| pos >= s && pos < e)
}

/// Lays out `text` with highlighted spans (byte ranges). `primary` spans carry the index of
/// the search term that produced them. Overlaps with the viewer's own search are shown in red.
pub fn highlighted(
    ui: &Ui,
    text: &str,
    primary: &[(usize, usize, u8)],
    secondary: &[(usize, usize)],
    font: FontId,
    paint: &Paint<'_>,
) -> LayoutJob {
    let normal = ui.visuals().text_color();
    let dark = ui.visuals().dark_mode;
    let mut cuts: Vec<usize> = vec![0, text.len()];
    let mut cut = |p: usize| {
        if p <= text.len() && text.is_char_boundary(p) {
            cuts.push(p);
        }
    };
    for &(s, e, _) in primary {
        cut(s);
        cut(e);
    }
    for &(s, e) in secondary {
        cut(s);
        cut(e);
    }
    for &(s, e, _) in paint.syntax {
        cut(s);
        cut(e);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut job = LayoutJob::default();
    for w in cuts.windows(2) {
        let (s, e) = (w[0], w[1]);
        if s == e {
            continue;
        }
        let p = primary_at(primary, s);
        let q = in_spans(secondary, s);
        let term_bg = |t: u8| {
            if paint.term_colours && t != u8::MAX {
                TERM_COLOURS[usize::from(t) % TERM_COLOURS.len()]
            } else {
                PRIMARY
            }
        };
        let syntax_color = paint
            .syntax
            .iter()
            .find(|&&(a, b, _)| s >= a && s < b)
            .map(|&(_, _, tok)| tok.color(dark));
        let (background, color) = match (p, q) {
            (Some(_), true) => (OVERLAP, Color32::BLACK),
            (Some(t), false) => (term_bg(t), Color32::BLACK),
            (None, true) => (SECONDARY, Color32::BLACK),
            (None, false) => (Color32::TRANSPARENT, syntax_color.unwrap_or(normal)),
        };
        let marked = p.is_some();
        let mut format = TextFormat {
            font_id: font.clone(),
            color,
            background,
            ..Default::default()
        };
        if marked && paint.underline {
            format.underline = egui::Stroke::new(1.5, Color32::BLACK);
        }
        job.append(&text[s..e], 0.0, format);
    }
    job
}

/// Contents of a window that scroll when the screen is too low for them.
pub fn scrolled<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let room = (ui.ctx().content_rect().height() - 110.0).max(200.0);
    egui::ScrollArea::vertical()
        .max_height(room)
        .min_scrolled_height(room)
        .show(ui, contents)
        .inner
}

/// The label of a row in a grid, beside the row's first line.
pub fn row_label(ui: &mut Ui, text: &str) {
    ui.vertical(|ui| ui.horizontal(|ui| ui.label(text)));
}

/// A text field of one line, as high as the buttons beside it.
pub fn field(value: &mut dyn egui::TextBuffer) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(value)
        .margin(egui::Margin::symmetric(8, 2))
        .min_size(egui::vec2(0.0, crate::theme::CONTROL))
        .align(egui::Align2::LEFT_CENTER)
}

/// Tenths of points.
static CONTENT_FONT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(130);

/// Sets the size of [`mono`], from the settings.
pub fn set_content_font(points: f32) {
    CONTENT_FONT.store((points * 10.0) as u32, std::sync::atomic::Ordering::Relaxed);
}

/// Monospace font used for file contents.
pub fn mono() -> FontId {
    let size = CONTENT_FONT.load(std::sync::atomic::Ordering::Relaxed) as f32 / 10.0;
    FontId::monospace(size.clamp(6.0, 60.0))
}
