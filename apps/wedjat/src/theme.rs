// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Wedjat's light and dark themes: gold and lapis-blue accents, larger type, roomier spacing.

use crate::settings::Accent;
use egui::{Color32, CornerRadius, FontId, Margin, Stroke, Style, TextStyle, Theme, Vec2, Visuals};

/// Brand gold (primary action, highlights).
pub const GOLD: Color32 = Color32::from_rgb(226, 168, 40);
/// Lapis blue (selection, focus).
pub const LAPIS: Color32 = Color32::from_rgb(52, 112, 220);

static ACCENT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The accent colour chosen in the settings.
pub fn accent() -> Accent {
    Accent::ALL
        .get(usize::from(
            ACCENT.load(std::sync::atomic::Ordering::Relaxed),
        ))
        .copied()
        .unwrap_or_default()
}

/// The accent colour for writing and drawing on the background; darker on a light one.
pub fn accent_ink(ui: &egui::Ui) -> Color32 {
    let color = accent().color();
    if ui.visuals().dark_mode {
        color
    } else {
        let [r, g, b, _] = color.to_array();
        let darker = |c: u8| (u16::from(c) * 7 / 10) as u8;
        Color32::from_rgb(darker(r), darker(g), darker(b))
    }
}

pub fn install(ctx: &egui::Context, accent: Accent) {
    let index = Accent::ALL.iter().position(|a| *a == accent).unwrap_or(0);
    ACCENT.store(
        u8::try_from(index).unwrap_or(0),
        std::sync::atomic::Ordering::Relaxed,
    );
    ctx.all_styles_mut(common);
    let mut d = dark();
    let mut l = light();
    let c = accent.color();
    for v in [&mut d, &mut l] {
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, c);
    }
    d.hyperlink_color = c;
    l.hyperlink_color = c.gamma_multiply(0.85);
    ctx.set_visuals_of(Theme::Dark, d);
    ctx.set_visuals_of(Theme::Light, l);
}

/// Height of buttons, fields and lists, so that they line up beside each other.
pub const CONTROL: f32 = 28.0;

fn common(s: &mut Style) {
    s.text_styles = [
        (TextStyle::Heading, FontId::proportional(19.0)),
        (TextStyle::Body, FontId::proportional(14.0)),
        (TextStyle::Button, FontId::proportional(14.0)),
        (TextStyle::Small, FontId::proportional(11.5)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
    ]
    .into();
    s.spacing.item_spacing = Vec2::new(8.0, 6.0);
    s.spacing.button_padding = Vec2::new(10.0, 4.0);
    s.spacing.interact_size.y = CONTROL;
    s.spacing.window_margin = Margin::same(14);
    s.spacing.menu_margin = Margin::same(6);
}

fn round(v: &mut Visuals) {
    let r = CornerRadius::same(6);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = r;
    }
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
}

fn dark() -> Visuals {
    let mut v = Visuals::dark();
    v.panel_fill = Color32::from_rgb(23, 25, 30);
    v.window_fill = Color32::from_rgb(30, 33, 39);
    v.extreme_bg_color = Color32::from_rgb(15, 17, 21);
    v.faint_bg_color = Color32::from_rgb(28, 31, 37);
    v.selection.bg_fill = Color32::from_rgb(38, 74, 140);
    v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(230, 236, 248));
    v.hyperlink_color = GOLD;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(44, 48, 56));
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 42, 50);
    v.widgets.inactive.bg_fill = Color32::from_rgb(38, 42, 50);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(50, 55, 65);
    v.widgets.hovered.bg_fill = Color32::from_rgb(50, 55, 65);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(60, 66, 78);
    v.widgets.active.bg_fill = Color32::from_rgb(60, 66, 78);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, LAPIS);
    round(&mut v);
    v
}

fn light() -> Visuals {
    let mut v = Visuals::light();
    // Fields are white by default, and then can't be seen on white.
    v.text_edit_bg_color = Some(Color32::from_rgb(238, 241, 246));
    v.panel_fill = Color32::from_rgb(246, 247, 249);
    v.window_fill = Color32::WHITE;
    v.extreme_bg_color = Color32::WHITE;
    v.faint_bg_color = Color32::from_rgb(240, 242, 246);
    v.selection.bg_fill = Color32::from_rgb(196, 216, 250);
    v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(20, 40, 80));
    v.hyperlink_color = Color32::from_rgb(160, 110, 10);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(222, 225, 231));
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(232, 235, 240);
    v.widgets.inactive.bg_fill = Color32::from_rgb(232, 235, 240);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(220, 225, 233);
    v.widgets.hovered.bg_fill = Color32::from_rgb(220, 225, 233);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, LAPIS);
    round(&mut v);
    v
}

/// A filled call-to-action button in the brand colour.
pub fn primary_button(text: &str) -> egui::Button<'static> {
    let a = accent();
    egui::Button::new(
        egui::RichText::new(text.to_string())
            .strong()
            .color(a.on_color()),
    )
    .fill(a.color())
    .min_size(Vec2::new(116.0, CONTROL))
}

/// Shows a symbol in a place of fixed width, so that what follows lines up from row to row.
pub fn icon(ui: &mut egui::Ui, symbol: &str) {
    let size = Vec2::new(18.0, ui.text_style_height(&TextStyle::Body));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        symbol,
        FontId::proportional(14.0),
        ui.visuals().text_color(),
    );
}

/// A small rounded badge, e.g. a match count.
pub fn badge(ui: &mut egui::Ui, text: &str) {
    let (fill, color) = if ui.visuals().dark_mode {
        (
            Color32::from_rgb(74, 60, 22),
            Color32::from_rgb(255, 214, 120),
        )
    } else {
        (
            Color32::from_rgb(252, 236, 190),
            Color32::from_rgb(110, 72, 0),
        )
    };
    egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).small().strong().color(color));
        });
}

/// Icon for a result row, from its type.
pub fn file_icon(name: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "📁";
    }
    let ext = std::path::Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "tif" | "tiff" | "heic"
        | "ico" => "🖼",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" | "wma" => "🎵",
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" => "🎞",
        "zip" | "7z" | "tar" | "gz" | "bz2" | "xz" | "rar" | "jar" => "📦",
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "epub" | "mobi" => "📕",
        "xls" | "xlsx" | "ods" | "csv" | "tsv" => "📊",
        "ppt" | "pptx" | "odp" => "📽",
        "eml" | "msg" | "mbox" | "pst" => "✉",
        "rs" | "c" | "h" | "cpp" | "hpp" | "cs" | "java" | "py" | "js" | "ts" | "go" | "rb"
        | "php" | "swift" | "kt" | "sh" | "ps1" | "toml" | "yaml" | "yml" | "json" | "xml"
        | "html" | "css" => "🖹",
        _ => "📄",
    }
}

#[cfg(test)]
mod tests {
    /// Symbols must not depend on the fonts of the computer.
    #[test]
    fn every_symbol_is_built_in() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        let sources = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut missing = std::collections::BTreeSet::new();
        for file in std::fs::read_dir(sources).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap_or_default();
            for c in code.chars().filter(|c| u32::from(*c) > 0x2000) {
                let font = egui::FontId::proportional(14.0);
                if !ctx.fonts_mut(|f| f.has_glyph(&font, c)) {
                    missing.insert(c);
                }
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
    }
}
