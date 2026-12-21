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

fn in_spans(spans: &[(usize, usize)], pos: usize) -> bool {
    spans.iter().any(|&(s, e)| pos >= s && pos < e)
}

/// Lays out `text` with highlighted spans (byte ranges). Overlapping spans are shown in red.
pub fn highlighted(
    ui: &Ui,
    text: &str,
    primary: &[(usize, usize)],
    secondary: &[(usize, usize)],
    font: FontId,
) -> LayoutJob {
    let normal = ui.visuals().text_color();
    let mut cuts: Vec<usize> = vec![0, text.len()];
    for &(s, e) in primary.iter().chain(secondary) {
        if s <= text.len() && text.is_char_boundary(s) {
            cuts.push(s);
        }
        if e <= text.len() && text.is_char_boundary(e) {
            cuts.push(e);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut job = LayoutJob::default();
    for w in cuts.windows(2) {
        let (s, e) = (w[0], w[1]);
        if s == e {
            continue;
        }
        let (p, q) = (in_spans(primary, s), in_spans(secondary, s));
        let (background, color) = match (p, q) {
            (true, true) => (OVERLAP, Color32::BLACK),
            (true, false) => (PRIMARY, Color32::BLACK),
            (false, true) => (SECONDARY, Color32::BLACK),
            (false, false) => (Color32::TRANSPARENT, normal),
        };
        job.append(
            &text[s..e],
            0.0,
            TextFormat {
                font_id: font.clone(),
                color,
                background,
                ..Default::default()
            },
        );
    }
    job
}

/// Monospace font used for file contents.
pub fn mono() -> FontId {
    FontId::monospace(13.0)
}
