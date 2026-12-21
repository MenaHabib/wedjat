// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! User settings: theme, accent colour, how matches are shown, and history behaviour.

use egui::Color32;
use serde::{Deserialize, Serialize};

/// Accent colour used for the main button, links and badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Accent {
    #[default]
    Gold,
    Lapis,
    Turquoise,
    Carnelian,
    Malachite,
}

impl Accent {
    pub const ALL: [Accent; 5] = [
        Accent::Gold,
        Accent::Lapis,
        Accent::Turquoise,
        Accent::Carnelian,
        Accent::Malachite,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Accent::Gold => "Gold",
            Accent::Lapis => "Lapis",
            Accent::Turquoise => "Turquoise",
            Accent::Carnelian => "Carnelian",
            Accent::Malachite => "Malachite",
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            Accent::Gold => Color32::from_rgb(226, 168, 40),
            Accent::Lapis => Color32::from_rgb(64, 124, 230),
            Accent::Turquoise => Color32::from_rgb(38, 180, 170),
            Accent::Carnelian => Color32::from_rgb(214, 88, 52),
            Accent::Malachite => Color32::from_rgb(46, 160, 92),
        }
    }

    /// Text colour readable on the accent.
    pub fn on_color(self) -> Color32 {
        match self {
            Accent::Gold | Accent::Turquoise => Color32::from_rgb(20, 18, 10),
            _ => Color32::WHITE,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub fn preference(self) -> egui::ThemePreference {
        match self {
            ThemeChoice::System => egui::ThemePreference::System,
            ThemeChoice::Light => egui::ThemePreference::Light,
            ThemeChoice::Dark => egui::ThemePreference::Dark,
        }
    }
}

/// How matches are drawn in the Matches tab and the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub term_colours: bool,
    pub underline: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    pub accent: Accent,
    /// A different background colour for each search term.
    pub term_colours: bool,
    pub underline_matches: bool,
    /// Colour keywords, strings and comments of source code in the viewer.
    pub syntax_colouring: bool,
    /// Recent values kept per field.
    pub history_size: usize,
    pub clear_history_on_exit: bool,
    /// Open the last search's criteria at start.
    pub restore_last_search: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeChoice::System,
            accent: Accent::Gold,
            term_colours: true,
            underline_matches: false,
            syntax_colouring: true,
            history_size: 20,
            clear_history_on_exit: false,
            restore_last_search: true,
        }
    }
}

impl Settings {
    pub fn look(&self) -> Look {
        Look {
            term_colours: self.term_colours,
            underline: self.underline_matches,
        }
    }
}

/// The settings window. Returns true when a setting changed.
pub fn window(ctx: &egui::Context, open: &mut bool, s: &mut Settings) -> bool {
    let before = s.clone();
    egui::Window::new("Settings")
        .collapsible(false)
        .resizable(false)
        .open(open)
        .show(ctx, |ui| {
            egui::Grid::new("settings_grid")
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label("Theme");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut s.theme, ThemeChoice::System, "Follow system");
                        ui.radio_value(&mut s.theme, ThemeChoice::Light, "Light");
                        ui.radio_value(&mut s.theme, ThemeChoice::Dark, "Dark");
                    });
                    ui.end_row();
                    ui.label("Accent colour");
                    ui.horizontal(|ui| {
                        for a in Accent::ALL {
                            let text =
                                egui::RichText::new(format!("● {}", a.label())).color(a.color());
                            ui.selectable_value(&mut s.accent, a, text);
                        }
                    });
                    ui.end_row();
                    ui.label("Matches");
                    ui.vertical(|ui| {
                        ui.checkbox(
                            &mut s.term_colours,
                            "A different colour for each search term",
                        );
                        ui.checkbox(&mut s.underline_matches, "Underline matches");
                    });
                    ui.end_row();
                    ui.label("Viewer");
                    ui.checkbox(&mut s.syntax_colouring, "Colour source code");
                    ui.end_row();
                    ui.label("History");
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label("Keep");
                            ui.add(egui::DragValue::new(&mut s.history_size).range(0..=100));
                            ui.label("recent values per field");
                        });
                        ui.checkbox(
                            &mut s.clear_history_on_exit,
                            "Clear history when Wedjat closes",
                        );
                        ui.checkbox(&mut s.restore_last_search, "Open the last search at start");
                    });
                    ui.end_row();
                });
        });
    *s != before
}
