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
    /// Command that opens a file in an editor at a line (`{file}`, `{line}`, `{folder}`);
    /// empty = no editor.
    pub editor: String,
    /// Play a sound when a search finishes.
    pub sound_finished: bool,
    /// Play a sound when a search finds its first result.
    pub sound_found: bool,
    /// Sound file to play instead of the system's sound (empty = system sound).
    pub sound_file: String,
    /// Show a desktop notification when a search finishes while Wedjat is in the background.
    pub notify_finished: bool,
    /// Open further launches as tabs in the running window.
    pub single_window: bool,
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
            editor: String::new(),
            sound_finished: false,
            sound_found: false,
            sound_file: String::new(),
            notify_finished: true,
            single_window: false,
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
                    ui.label("Editor");
                    ui.vertical(|ui| {
                        egui::ComboBox::from_id_salt("editor_preset")
                            .selected_text(
                                crate::platform::EDITORS
                                    .iter()
                                    .find(|(_, c)| *c == s.editor)
                                    .map_or(if s.editor.is_empty() { "None" } else { "Custom" }, |(n, _)| *n),
                            )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut s.editor, String::new(), "None");
                                for (name, cmd) in crate::platform::EDITORS {
                                    ui.selectable_value(&mut s.editor, (*cmd).to_string(), *name);
                                }
                            });
                        ui.add(
                            egui::TextEdit::singleline(&mut s.editor)
                                .hint_text("command, e.g. myeditor +{line} \"{file}\"")
                                .desired_width(320.0),
                        );
                        ui.label(
                            egui::RichText::new("{file}, {line} and {folder} are replaced when a file is opened.")
                                .small()
                                .weak(),
                        );
                    });
                    ui.end_row();
                    ui.label("Alerts");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut s.notify_finished, "Notify me when a search finishes in the background");
                        ui.checkbox(&mut s.sound_finished, "Sound when a search finishes");
                        ui.checkbox(&mut s.sound_found, "Sound when the first result is found");
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut s.sound_file)
                                    .hint_text("system sound")
                                    .desired_width(220.0),
                            );
                            if ui.small_button("…").clicked()
                                && let Some(p) = rfd::FileDialog::new()
                                    .add_filter("Sound", &["wav", "ogg", "oga", "aiff", "mp3"])
                                    .pick_file()
                            {
                                s.sound_file = p.display().to_string();
                            }
                            if ui.small_button("▶ Try").clicked() {
                                crate::alerts::play(crate::alerts::Event::Finished, &s.sound_file);
                            }
                        });
                    });
                    ui.end_row();
                    ui.label("Window");
                    ui.checkbox(&mut s.single_window, "Open further launches as tabs in this window");
                    ui.end_row();
                    ui.label("Folders");
                    ui.vertical(|ui| {
                        let mode = wedjat_core::paths::mode();
                        ui.label(egui::RichText::new(format!("Using {}", mode.describe())).small());
                        for (label, dir) in [
                            ("Settings", wedjat_core::paths::config_dir()),
                            ("Indexes", wedjat_core::paths::data_dir()),
                            ("Cache", wedjat_core::paths::cache_dir()),
                        ] {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(format!("{label}: {}", dir.display())).small().weak());
                                if ui.small_button("Open").clicked() {
                                    let _ = std::fs::create_dir_all(&dir);
                                    let _ = crate::platform::open(&dir);
                                }
                            });
                        }
                        ui.label(
                            egui::RichText::new(format!(
                                "For portable use, put a file named “{}” next to the program; or set WEDJAT_HOME.",
                                wedjat_core::paths::PORTABLE_MARKER
                            ))
                            .small()
                            .weak(),
                        );
                        let p = wedjat_core::policy::policy();
                        if let Some(src) = &p.source {
                            ui.label(egui::RichText::new(format!("Administrator policy: {src}")).small());
                        }
                    });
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
