// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! User settings: theme, accent colour, how matches are shown, and history behaviour.

use crate::columns::{self, Column};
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
    /// Size of the letters of file contents, in points.
    pub content_font: f32,
    /// A tab character reaches to the next multiple of this many letters.
    pub tab_width: usize,
    /// The columns of the result table, in order.
    pub columns: Vec<Column>,
    /// Location filters for every search, each switched on or off.
    pub filters: Vec<(bool, String)>,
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
    /// Look for new versions now and then (`None`: the user was not asked yet).
    pub check_for_updates: Option<bool>,
    /// When that was done last, in seconds since 1970.
    pub last_update_check: u64,
    /// A version the user does not want to hear of again.
    pub skipped_version: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeChoice::System,
            accent: Accent::Gold,
            term_colours: true,
            underline_matches: false,
            syntax_colouring: true,
            content_font: 13.0,
            tab_width: 4,
            columns: columns::USUAL.to_vec(),
            filters: Vec::new(),
            history_size: 20,
            clear_history_on_exit: false,
            restore_last_search: true,
            editor: String::new(),
            sound_finished: false,
            sound_found: false,
            sound_file: String::new(),
            notify_finished: true,
            single_window: false,
            check_for_updates: None,
            last_update_check: 0,
            skipped_version: String::new(),
        }
    }
}

impl Settings {
    /// The filters that are switched on.
    pub fn active_filters(&self) -> Vec<String> {
        self.filters
            .iter()
            .filter(|(on, f)| *on && !f.trim().is_empty())
            .map(|(_, f)| f.trim().to_string())
            .collect()
    }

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
        .show(ctx, |ui| crate::widgets::scrolled(ui, |ui| {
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
                            // The square in the colour itself, the name easy to read.
                            let mut text = egui::text::LayoutJob::default();
                            for (part, color) in [
                                ("■ ", a.color()),
                                (a.label(), ui.visuals().strong_text_color()),
                            ] {
                                text.append(
                                    part,
                                    0.0,
                                    egui::TextFormat::simple(egui::FontId::proportional(14.0), color),
                                );
                            }
                            ui.selectable_value(&mut s.accent, a, text);
                        }
                    });
                    ui.end_row();
                    crate::widgets::row_label(ui, "Matches");
                    ui.vertical(|ui| {
                        ui.checkbox(
                            &mut s.term_colours,
                            "A different colour for each search term",
                        );
                        ui.checkbox(&mut s.underline_matches, "Underline matches");
                    });
                    ui.end_row();
                    crate::widgets::row_label(ui, "Viewer");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut s.syntax_colouring, "Colour source code");
                        ui.horizontal(|ui| {
                            ui.label("Letter size");
                            ui.add(egui::DragValue::new(&mut s.content_font).range(8.0..=32.0));
                            ui.label("Tab width");
                            ui.add(egui::DragValue::new(&mut s.tab_width).range(1..=16));
                        });
                    });
                    ui.end_row();
                    crate::widgets::row_label(ui, "Every search");
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(
                                "Location filters used in every search, for example skip:node_modules",
                            )
                            .small()
                            .weak(),
                        )
                        });
                        let mut gone = None;
                        for (i, (on, filter)) in s.filters.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.checkbox(on, "");
                                ui.add(
                                    crate::widgets::field(filter)
                                        .hint_text("skip:NAME, folder:NAME or !path")
                                        .desired_width(280.0),
                                );
                                if ui.button("✖").on_hover_text("Remove").clicked() {
                                    gone = Some(i);
                                }
                            });
                        }
                        if let Some(i) = gone {
                            s.filters.remove(i);
                        }
                        if ui.button("➕ Add a filter").clicked() {
                            s.filters.push((true, String::new()));
                        }
                    });
                    ui.end_row();
                    crate::widgets::row_label(ui, "Editor");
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
                            crate::widgets::field(&mut s.editor)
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
                    crate::widgets::row_label(ui, "Alerts");
                    ui.vertical(|ui| {
                        ui.checkbox(&mut s.notify_finished, "Notify me when a search finishes in the background");
                        ui.checkbox(&mut s.sound_finished, "Sound when a search finishes");
                        ui.checkbox(&mut s.sound_found, "Sound when the first result is found");
                        ui.horizontal(|ui| {
                            ui.add(
                                crate::widgets::field(&mut s.sound_file)
                                    .hint_text("system sound")
                                    .desired_width(220.0),
                            );
                            if ui.button("…").clicked()
                                && let Some(p) = rfd::FileDialog::new()
                                    .add_filter("Sound", &["wav", "ogg", "oga", "aiff", "mp3"])
                                    .pick_file()
                            {
                                s.sound_file = p.display().to_string();
                            }
                            if ui.button("▶ Try").clicked() {
                                crate::alerts::play(crate::alerts::Event::Finished, &s.sound_file);
                            }
                        });
                    });
                    ui.end_row();
                    ui.label("Window");
                    ui.checkbox(&mut s.single_window, "Open further launches as tabs in this window");
                    ui.end_row();
                    ui.label("Updates");
                    if crate::updates::allowed() {
                        let mut on = s.check_for_updates == Some(true);
                        if ui
                            .checkbox(&mut on, "Look for new versions once a week")
                            .on_hover_text(
                                "Asks GitHub for the list of versions. Nothing about you, your files or your searches is sent.",
                            )
                            .changed()
                        {
                            s.check_for_updates = Some(on);
                        }
                    } else {
                        ui.weak("Turned off by your administrator");
                    }
                    ui.end_row();
                    #[cfg(windows)]
                    {
                        ui.label("Keys");
                        // Whether the keys are set, and what went wrong when they were changed.
                        let known = egui::Id::unique("start-menu-keys");
                        let (mut on, mut problem) = ui
                            .data(|d| d.get_temp::<(bool, String)>(known))
                            .unwrap_or_else(|| (crate::shell::has_hotkey(), String::new()));
                        ui.vertical(|ui| {
                            if ui
                                .checkbox(&mut on, "Ctrl+Alt+F opens Wedjat from any program")
                                .on_hover_text("The keys belong to Wedjat's entry in the Start menu")
                                .changed()
                            {
                                problem = crate::shell::set_hotkey(on).err().unwrap_or_default();
                                on = crate::shell::has_hotkey();
                            }
                            if !problem.is_empty() {
                                ui.colored_label(ui.visuals().error_fg_color, &problem);
                            }
                        });
                        ui.data_mut(|d| d.insert_temp(known, (on, problem)));
                        ui.end_row();
                    }
                    crate::widgets::row_label(ui, "Folders");
                    ui.vertical(|ui| {
                        let mode = wedjat_core::paths::mode();
                        ui.label(egui::RichText::new(format!("Using {}", mode.describe())).small());
                        for (label, dir) in [
    ("Settings", wedjat_core::paths::config_dir()),
    ("Indexes", wedjat_core::paths::data_dir()),
    ("Cache", wedjat_core::paths::cache_dir()),
] {
    ui.horizontal(|ui| {
        if ui.button("Open").clicked() {
            let _ = std::fs::create_dir_all(&dir);
            let _ = crate::platform::open(&dir);
        }
        let text = format!("{label}: {}", dir.display());
        ui.label(egui::RichText::new(text).small().weak());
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
                    crate::widgets::row_label(ui, "History");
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
        }));
    *s != before
}
