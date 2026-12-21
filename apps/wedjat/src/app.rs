// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The application shell: tabs, menus, shortcuts, panels and saved settings.

use crate::form::CriteriaForm;
use crate::history::{History, Recent};
use crate::tab::{DetailTab, SearchTab};
use crate::{format, theme, ui_criteria, ui_detail, ui_results};
use egui::{Key, KeyboardShortcut, Modifiers, Ui};
use std::time::Duration;

/// Where the detail pane is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanePlacement {
    Right,
    Below,
    Hidden,
}

impl PanePlacement {
    fn key(self) -> &'static str {
        match self {
            PanePlacement::Right => "right",
            PanePlacement::Below => "below",
            PanePlacement::Hidden => "hidden",
        }
    }

    fn from_key(s: &str) -> Self {
        match s {
            "below" => PanePlacement::Below,
            "hidden" => PanePlacement::Hidden,
            _ => PanePlacement::Right,
        }
    }
}

pub struct WedjatApp {
    pub tabs: Vec<SearchTab>,
    pub active: usize,
    pub full_mode: bool,
    pub pane: PanePlacement,
    pub history: History,
    /// Text of the location-list editor while it is open.
    pub locations_editor: Option<String>,
    show_about: bool,
    /// A short message shown in the status bar (e.g. "Copied 3 paths").
    pub notice: Option<String>,
}

const NEW_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::T);
const CLOSE_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
const START: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F5);
const STOP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Escape);
const NEXT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F3);
const PREVIOUS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::F3);
const SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);
const COPY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::C);

impl WedjatApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup: crate::Startup) -> Self {
        theme::install(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let get = |key: &str| cc.storage.and_then(|s| s.get_string(key));
        let history = History {
            names: Recent::load(&get("history.names").unwrap_or_default()),
            texts: Recent::load(&get("history.texts").unwrap_or_default()),
            locations: Recent::load(&get("history.locations").unwrap_or_default()),
        };
        let mut form = CriteriaForm::default();
        if let Some(last) = history.locations.items().first() {
            form.locations = last.clone();
        }
        if let Some(n) = startup.name {
            form.name = n;
        }
        if let Some(t) = startup.text {
            form.text = t;
        }
        if !startup.locations.is_empty() {
            form.locations = startup.locations.join(";");
        }
        let mut tab = SearchTab::new(form);
        if startup.start {
            tab.start();
        }
        WedjatApp {
            tabs: vec![tab],
            active: 0,
            full_mode: get("ui.full_mode").is_some_and(|v| v == "true"),
            pane: PanePlacement::from_key(&get("ui.pane").unwrap_or_default()),
            history,
            locations_editor: None,
            show_about: false,
            notice: None,
        }
    }

    pub fn tab(&mut self) -> &mut SearchTab {
        &mut self.tabs[self.active]
    }

    pub fn new_tab(&mut self) {
        let form = CriteriaForm {
            locations: self.tabs[self.active].form.locations.clone(),
            ..CriteriaForm::default()
        };
        self.tabs.push(SearchTab::new(form));
        self.active = self.tabs.len() - 1;
    }

    pub fn close_tab(&mut self, index: usize) {
        if self.tabs.len() == 1 {
            self.tabs[0].stop();
            self.tabs[0] = SearchTab::new(CriteriaForm::default());
            return;
        }
        self.tabs[index].stop();
        self.tabs.remove(index);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
    }

    /// Starts the active tab's search and records its values in the history.
    pub fn start_search(&mut self) {
        let form = self.tabs[self.active].form.clone();
        self.history.names.push(&form.name);
        self.history.texts.push(&form.text);
        self.history.locations.push(&form.locations);
        self.tab().start();
        self.notice = None;
    }

    /// Copies the selected paths (one per line) to the clipboard.
    pub fn copy_selected(&mut self, ctx: &egui::Context, names_only: bool) {
        let tab = &self.tabs[self.active];
        let lines: Vec<String> = tab
            .selected()
            .iter()
            .map(|h| {
                if names_only {
                    h.name.clone()
                } else {
                    h.path.display().to_string()
                }
            })
            .collect();
        if lines.is_empty() {
            return;
        }
        ctx.copy_text(lines.join("\n"));
        self.notice = Some(format!(
            "Copied {} {}",
            lines.len(),
            if names_only { "name(s)" } else { "path(s)" }
        ));
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let no_text_focus = ctx.memory(|m| m.focused().is_none());
        let pressed = |s: &KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(s));
        if pressed(&NEW_TAB) {
            self.new_tab();
        }
        if pressed(&CLOSE_TAB) {
            self.close_tab(self.active);
        }
        if pressed(&START) {
            self.start_search();
        }
        if self.tabs[self.active].is_running() && pressed(&STOP) {
            self.tab().stop();
        }
        if self.tabs[self.active].detail == DetailTab::Viewer {
            if pressed(&PREVIOUS) {
                if let Some(v) = &mut self.tab().viewer {
                    v.previous_match();
                }
            } else if pressed(&NEXT)
                && let Some(v) = &mut self.tab().viewer
            {
                v.next_match();
            }
        }
        if no_text_focus {
            if pressed(&SELECT_ALL) {
                self.tab().select_all();
            }
            if pressed(&COPY) {
                self.copy_selected(ctx, false);
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.label(egui::RichText::new("👁 Wedjat").strong().color(theme::GOLD));
            ui.add_space(8.0);
            ui.menu_button("File", |ui| {
                if ui
                    .add(
                        egui::Button::new("New search tab")
                            .shortcut_text(ui.ctx().format_shortcut(&NEW_TAB)),
                    )
                    .clicked()
                {
                    self.new_tab();
                }
                if ui
                    .add(
                        egui::Button::new("Close tab")
                            .shortcut_text(ui.ctx().format_shortcut(&CLOSE_TAB)),
                    )
                    .clicked()
                {
                    self.close_tab(self.active);
                }
                ui.separator();
                if ui.button("Clear history").clicked() {
                    self.history.clear();
                }
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button("Search", |ui| {
                if ui
                    .add(egui::Button::new("Start").shortcut_text(ui.ctx().format_shortcut(&START)))
                    .clicked()
                {
                    self.start_search();
                }
                let running = self.tabs[self.active].is_running();
                if ui
                    .add_enabled(
                        running,
                        egui::Button::new("Stop").shortcut_text(ui.ctx().format_shortcut(&STOP)),
                    )
                    .clicked()
                {
                    self.tab().stop();
                }
                ui.separator();
                if ui.button("Clear column filters").clicked() {
                    self.tab().clear_filters();
                }
            });
            ui.menu_button("View", |ui| {
                ui.checkbox(&mut self.full_mode, "Options drawer");
                ui.separator();
                ui.label("Detail pane");
                ui.radio_value(&mut self.pane, PanePlacement::Right, "Beside the results");
                ui.radio_value(&mut self.pane, PanePlacement::Below, "Below the results");
                ui.radio_value(&mut self.pane, PanePlacement::Hidden, "Hidden");
                ui.separator();
                ui.label("Theme");
                let mut theme = ui.ctx().options(|o| o.theme_preference);
                let before = theme;
                ui.radio_value(&mut theme, egui::ThemePreference::System, "Follow system");
                ui.radio_value(&mut theme, egui::ThemePreference::Light, "Light");
                ui.radio_value(&mut theme, egui::ThemePreference::Dark, "Dark");
                if theme != before {
                    ui.ctx().set_theme(theme);
                }
            });
            ui.menu_button("Help", |ui| {
                if ui.button("About Wedjat").clicked() {
                    self.show_about = true;
                }
            });
        });
    }

    fn tab_strip(&mut self, ui: &mut Ui) {
        let mut close: Option<usize> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for i in 0..self.tabs.len() {
                let tab = &self.tabs[i];
                let active = i == self.active;
                let label = if tab.is_running() {
                    format!("⏳ {}", tab.title)
                } else {
                    format!("🔍 {}", tab.title)
                };
                let text = if active {
                    egui::RichText::new(label).strong()
                } else {
                    egui::RichText::new(label)
                };
                if ui.selectable_label(active, text).clicked() {
                    self.active = i;
                }
                if self.tabs.len() > 1
                    && ui
                        .add(egui::Button::new(egui::RichText::new("×").small()).frame(false))
                        .on_hover_text("Close tab")
                        .clicked()
                {
                    close = Some(i);
                }
                ui.add_space(6.0);
            }
            if ui
                .add(egui::Button::new("＋").frame(false))
                .on_hover_text("New search tab (Ctrl+T)")
                .clicked()
            {
                self.new_tab();
            }
        });
        if let Some(i) = close {
            self.close_tab(i);
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let tab = &self.tabs[self.active];
        ui.horizontal(|ui| {
            if let Some(err) = &tab.error {
                ui.colored_label(ui.visuals().error_fg_color, err);
                return;
            }
            match tab.current_stats() {
                Some(s) if tab.is_running() => {
                    ui.spinner();
                    ui.label(format!(
                        "Searching…  {} found · {} files read · {} checked",
                        s.found_files, s.searched_files, s.checked_files
                    ));
                }
                Some(s) => {
                    let state = if s.cancelled {
                        "⏹ Stopped"
                    } else {
                        "✔ Done"
                    };
                    ui.label(format!(
                        "{state}  ·  {} found ({})  ·  {} match(es)  ·  {}",
                        s.found_files,
                        format::size(s.found_bytes),
                        s.hits,
                        format::duration(s.elapsed)
                    ));
                    if s.errors > 0 {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!("{} error(s) — see Overview", s.errors),
                        );
                    }
                }
                None => {
                    ui.label(
                        egui::RichText::new("Ready — type what to look for and press Search (F5).")
                            .weak(),
                    );
                }
            }
            if !tab.selection.is_empty() {
                ui.separator();
                ui.label(format!("{} selected", tab.selection.len()));
            }
            if tab.view.len() != tab.results.len() {
                ui.separator();
                ui.label(format!("{} of {} shown", tab.view.len(), tab.results.len()));
            }
            if let Some(n) = &self.notice {
                ui.separator();
                ui.label(n);
            }
        });
    }

    fn windows(&mut self, ctx: &egui::Context) {
        if self.show_about {
            let mut open = true;
            egui::Window::new("About Wedjat")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.heading(wedjat_core::banner());
                    ui.label("A fast, cross-platform file and content search tool.");
                    ui.label("Copyright (C) 2026 Mena Nabil Habib.");
                    ui.label("Free software under the GNU AGPL, version 3.");
                });
            self.show_about = open;
        }
        if let Some(mut text) = self.locations_editor.take() {
            let mut open = true;
            let mut apply = false;
            let mut cancel = false;
            egui::Window::new("Locations")
                .collapsible(false)
                .open(&mut open)
                .default_width(460.0)
                .show(ctx, |ui| {
                    ui.label(
                        "One location or filter per line (!path, folder:NAME, skip:NAME, @file).",
                    );
                    ui.add(
                        egui::TextEdit::multiline(&mut text)
                            .desired_rows(12)
                            .desired_width(f32::INFINITY)
                            .code_editor(),
                    );
                    ui.horizontal(|ui| {
                        apply = ui.button("Apply").clicked();
                        cancel = ui.button("Cancel").clicked();
                    });
                });
            if apply {
                let joined = text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| {
                        if l.contains(';') {
                            format!("\"{l}\"")
                        } else {
                            l.to_string()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(";");
                self.tab().form.locations = joined;
            } else if open && !cancel {
                self.locations_editor = Some(text);
            }
        }
    }
}

impl eframe::App for WedjatApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut running = false;
        for tab in &mut self.tabs {
            tab.poll();
            tab.refresh_view();
            running |= tab.is_running();
        }
        if running {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        let bar = egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .inner_margin(egui::Margin::symmetric(12, 4));
        egui::Panel::top("menu")
            .frame(bar)
            .show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("tabs")
            .frame(bar)
            .show(ui, |ui| self.tab_strip(ui));
        let search_fill = if ui.visuals().dark_mode {
            egui::Color32::from_rgb(30, 33, 40)
        } else {
            egui::Color32::WHITE
        };
        egui::Panel::top("search")
            .frame(
                egui::Frame::new()
                    .fill(search_fill)
                    .inner_margin(egui::Margin::symmetric(16, 8))
                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke),
            )
            .show(ui, |ui| ui_criteria::search_bar(self, ui));
        egui::Panel::bottom("status")
            .frame(bar)
            .show(ui, |ui| self.status_bar(ui));
        if self.full_mode {
            egui::Panel::left("options")
                .resizable(true)
                .default_size(300.0)
                .min_size(240.0)
                .show(ui, |ui| ui_criteria::options_drawer(self, ui));
        }
        let show_detail = !self.tabs[self.active].selection.is_empty();
        match self.pane {
            PanePlacement::Right if show_detail => {
                egui::Panel::right("detail")
                    .resizable(true)
                    .default_size(440.0)
                    .min_size(260.0)
                    .show(ui, |ui| ui_detail::show(self, ui));
            }
            PanePlacement::Below if show_detail => {
                egui::Panel::bottom("detail")
                    .resizable(true)
                    .default_size(300.0)
                    .min_size(140.0)
                    .show(ui, |ui| ui_detail::show(self, ui));
            }
            _ => {}
        }
        egui::CentralPanel::default_margins().show(ui, |ui| ui_results::show(self, ui));
        self.windows(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string("history.names", self.history.names.save());
        storage.set_string("history.texts", self.history.texts.save());
        storage.set_string("history.locations", self.history.locations.save());
        storage.set_string("ui.full_mode", self.full_mode.to_string());
        storage.set_string("ui.pane", self.pane.key().to_string());
    }
}
