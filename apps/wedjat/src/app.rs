// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The application shell: tabs, menus, shortcuts, panels and saved settings.

use crate::assistant::{self, Assistant, RegexBuilder, Target};
use crate::favourites::{self, Draft, FavAction, Favourite, FavouritesUi};
use crate::form::CriteriaForm;
use crate::history::{History, Recent};
use crate::saved::{self, SearchFile, TabFile, TabState, WorkspaceFile};
use crate::settings::{self, Settings};
use crate::tab::{DetailTab, SearchTab, Snapshot};
use crate::ui_index::{self, IndexService, ManagerUi, QuickAction, QuickUi};
use crate::ui_output::{self, CopyJob, CopyUi, ExportUi, Results};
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
    pub settings: Settings,
    show_settings: bool,
    pub favourites: Vec<Favourite>,
    pub fav_ui: FavouritesUi,
    pub assistant: Assistant,
    pub regex: RegexBuilder,
    export_ui: ExportUi,
    copy_ui: CopyUi,
    copy_job: Option<CopyJob>,
    pub indexes: IndexService,
    pub index_ui: ManagerUi,
    pub quick_ui: QuickUi,
    pub ocr_probe: OcrProbe,
    single: Option<crate::single::Listener>,
    /// Portable devices listed in the locations editor.
    devices: Option<Result<Vec<wedjat_mtp::Device>, String>>,
}

/// The Tesseract program found: its path, version and installed languages.
pub type TesseractInfo = (std::path::PathBuf, String, Vec<String>);

/// What was found about the Tesseract program (checked when its configured path changes).
#[derive(Default)]
pub struct OcrProbe {
    checked_for: Option<Option<std::path::PathBuf>>,
    /// Program, version and languages, or why it is unavailable.
    pub result: Option<Result<TesseractInfo, String>>,
}

impl OcrProbe {
    /// Looks for Tesseract (again) if the configured path changed.
    pub fn check(&mut self, configured: &Option<std::path::PathBuf>) {
        if self.checked_for.as_ref() == Some(configured) {
            return;
        }
        self.checked_for = Some(configured.clone());
        self.result = Some(match wedjat_ocr::find_tesseract(configured.as_deref()) {
            Some(exe) => {
                let version = wedjat_ocr::version(&exe).unwrap_or_default();
                let langs = wedjat_ocr::languages(&exe).unwrap_or_default();
                Ok((exe, version, langs))
            }
            None => Err(if configured.is_some() {
                "Tesseract was not found at that path".into()
            } else {
                "Tesseract was not found. Install it (see the Tesseract project's downloads for \
                 Windows and macOS, or your Linux package manager), or give its path below."
                    .into()
            }),
        });
    }
}

const NEW_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::T);
const CLOSE_TAB: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::W);
const START: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F5);
const STOP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Escape);
const NEXT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F3);
const PREVIOUS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::SHIFT, Key::F3);
const SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);
const COPY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::C);
const BACK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowLeft);
const FORWARD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::ArrowRight);
const FAVOURITE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::D);

impl WedjatApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup: crate::Startup) -> Self {
        let mut settings: Settings = cc
            .storage
            .and_then(|s| eframe::get_value(s, "settings"))
            .unwrap_or_default();
        settings.single_window = crate::single::enabled();
        let favourites: Vec<Favourite> = cc
            .storage
            .and_then(|s| eframe::get_value(s, "favourites"))
            .unwrap_or_default();
        let last_form: Option<CriteriaForm> = cc
            .storage
            .and_then(|s| eframe::get_value(s, "last_form"))
            .filter(|_| settings.restore_last_search);
        theme::install(&cc.egui_ctx, settings.accent);
        cc.egui_ctx.set_theme(settings.theme.preference());
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let get = |key: &str| cc.storage.and_then(|s| s.get_string(key));
        let history = History {
            names: Recent::load(&get("history.names").unwrap_or_default()),
            texts: Recent::load(&get("history.texts").unwrap_or_default()),
            locations: Recent::load(&get("history.locations").unwrap_or_default()),
        };
        let mut form = last_form.unwrap_or_default();
        if form == CriteriaForm::default()
            && let Some(last) = history.locations.items().first()
        {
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
        if startup.start && startup.open.is_none() {
            tab.start();
        }
        let open = startup.open.clone();
        let mut app = WedjatApp {
            tabs: vec![tab],
            active: 0,
            full_mode: get("ui.full_mode").is_some_and(|v| v == "true"),
            pane: PanePlacement::from_key(&get("ui.pane").unwrap_or_default()),
            history,
            locations_editor: None,
            show_about: false,
            notice: None,
            settings,
            show_settings: false,
            favourites,
            fav_ui: FavouritesUi::default(),
            assistant: Assistant::default(),
            regex: RegexBuilder::default(),
            export_ui: ExportUi::default(),
            copy_ui: CopyUi::default(),
            copy_job: None,
            indexes: IndexService::load(),
            index_ui: ManagerUi::default(),
            quick_ui: QuickUi::default(),
            ocr_probe: OcrProbe::default(),
            single: crate::single::enabled()
                .then(crate::single::listen)
                .flatten(),
            devices: None,
        };
        if let Some(path) = open {
            app.open_file(&path);
        }
        app
    }

    /// Opens a search handed over by another launch, in a new tab.
    fn open_launch(&mut self, ctx: &egui::Context, launch: crate::single::Launch) {
        let s = crate::parse_startup(&launch.args, &launch.cwd);
        if let Some(path) = &s.open {
            self.open_file(path);
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            return;
        }
        let mut form = CriteriaForm {
            locations: self.tabs[self.active].form.locations.clone(),
            ..CriteriaForm::default()
        };
        if let Some(n) = s.name {
            form.name = n;
        }
        if let Some(t) = s.text {
            form.text = t;
        }
        if !s.locations.is_empty() {
            form.locations = s.locations.join(";");
        }
        self.tabs.push(SearchTab::new(form));
        self.active = self.tabs.len() - 1;
        if s.start {
            self.start_search();
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// The active tab's results, in display order, for exporting and copying.
    fn results(&self) -> Results<'_> {
        let tab = &self.tabs[self.active];
        Results {
            all: tab.view.iter().map(|&i| &tab.results[i]).collect(),
            selected: tab.selected(),
            messages: &tab.messages,
            stats: tab.current_stats().unwrap_or_default(),
            containers: tab.containers.clone(),
        }
    }

    /// Opens a result in the configured editor at `line` (entries of archives and mail are
    /// copied to a temporary file first).
    pub fn edit_result(&mut self, idx: usize, line: u64) {
        let tab = &self.tabs[self.active];
        let Some(hit) = tab.results.get(idx) else {
            return;
        };
        if self.settings.editor.trim().is_empty() {
            self.notice = Some("Choose an editor first: Tools → Settings → Editor".into());
            return;
        }
        let path = match &hit.source {
            Some(src) => match wedjat_core::extract_virtual_temp(src, &tab.containers) {
                Ok(p) => p,
                Err(e) => {
                    self.notice = Some(format!("⚠ {e}"));
                    return;
                }
            },
            None => hit.path.clone(),
        };
        if let Err(e) = crate::platform::open_in_editor(&self.settings.editor, &path, line) {
            self.notice = Some(format!("⚠ {e}"));
        }
    }

    /// Opens a saved search, tab or workspace, by its file type.
    pub fn open_file(&mut self, path: &std::path::Path) {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            e if e == saved::TAB_EXT => self.open_tab_file(path),
            e if e == saved::WORKSPACE_EXT => self.open_workspace_file(path),
            _ => self.open_search_file(path),
        }
    }

    pub fn print(&mut self) {
        let report = if self.tabs[self.active].form.text.trim().is_empty() {
            wedjat_report::Report::Files
        } else {
            wedjat_report::Report::Lines
        };
        let r = ui_output::print(&self.results(), report);
        self.report(r, |p| {
            format!("Opened the print view in your browser ({})", p.display())
        });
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
        self.remember_values();
        self.notice = None;
        let index = self.tabs[self.active].form.index.clone();
        if index.is_empty() {
            self.tab().start();
            return;
        }
        let built = self.tabs[self.active].form.build();
        match built.and_then(|(c, o)| self.indexes.candidates(&index, &c, &o)) {
            Ok((paths, documents)) => self.tab().start_indexed(paths, &index, documents),
            Err(e) => self.tab().error = Some(format!("index '{index}': {e}")),
        }
    }

    fn remember_values(&mut self) {
        let form = self.tabs[self.active].form.clone();
        let max = self.settings.history_size;
        self.history.names.push(&form.name, max);
        self.history.texts.push(&form.text, max);
        self.history.locations.push(&form.locations, max);
    }

    /// Searches again with the current criteria, only within the current results (or only
    /// the selected ones).
    pub fn refine(&mut self, selected_only: bool) {
        self.remember_values();
        let tab = self.tab();
        let paths: Vec<std::path::PathBuf> = if selected_only {
            tab.selected().iter().map(|h| h.path.clone()).collect()
        } else {
            tab.results.iter().map(|h| h.path.clone()).collect()
        };
        tab.start_within(paths);
        self.notice = None;
    }

    /// Opens a new tab that searches the same locations for `text` (as plain text).
    pub fn new_search_for(&mut self, text: String) {
        let base = self.tabs[self.active].form.clone();
        let form = CriteriaForm {
            text,
            text_type: wedjat_core::ExprType::Plain,
            name: String::new(),
            ..base
        };
        self.tabs.push(SearchTab::new(form));
        self.active = self.tabs.len() - 1;
        self.start_search();
    }

    /// Opens the add-to-favourites dialog for the current criteria.
    pub fn add_favourite(&mut self) {
        let form = self.tabs[self.active].form.clone();
        self.fav_ui.draft = Some(Draft {
            index: None,
            name: form.title(),
            form,
            ..Draft::default()
        });
    }

    fn tab_state(tab: &SearchTab) -> TabState {
        TabState {
            current: tab.snapshot().unwrap_or_else(|| Snapshot {
                form: tab.form.clone(),
                ..Snapshot::default()
            }),
            back: tab.back.clone(),
            forward: tab.forward.clone(),
        }
    }

    fn tab_from_state(state: TabState) -> SearchTab {
        let mut tab = SearchTab::new(state.current.form.clone());
        tab.back = state.back;
        tab.forward = state.forward;
        if state.current.stats.is_some() {
            tab.restore(state.current);
        }
        tab
    }

    fn report<T>(&mut self, result: Result<T, String>, done: impl FnOnce(T) -> String) {
        self.notice = Some(match result {
            Ok(v) => done(v),
            Err(e) => format!("⚠ {e}"),
        });
    }

    pub fn save_search(&mut self, with_settings: bool) {
        let form = self.tabs[self.active].form.clone();
        let Some(path) = saved::ask_save(saved::SEARCH_EXT, &saved::file_stem(&form.title()))
        else {
            return;
        };
        let r = saved::write(&path, &SearchFile::new(form, with_settings));
        self.report(r, |()| format!("Saved {}", path.display()));
    }

    pub fn open_search(&mut self) {
        if let Some(path) = saved::ask_open(saved::SEARCH_EXT) {
            self.open_search_file(&path);
        }
    }

    pub fn open_search_file(&mut self, path: &std::path::Path) {
        let r = saved::read::<SearchFile>(path, saved::SEARCH_EXT);
        if let Ok(file) = &r {
            let tab = self.tab();
            if file.with_settings {
                tab.form = file.form.clone();
            } else {
                tab.form.take_criteria(&file.form);
            }
            tab.title = tab.form.title();
        }
        self.report(r, |_| format!("Opened {}", path.display()));
    }

    pub fn save_tab(&mut self) {
        let state = Self::tab_state(&self.tabs[self.active]);
        let title = self.tabs[self.active].title.clone();
        let Some(path) = saved::ask_save(saved::TAB_EXT, &saved::file_stem(&title)) else {
            return;
        };
        let r = saved::write(&path, &TabFile::new(state));
        self.report(r, |()| format!("Saved {}", path.display()));
    }

    pub fn open_tab(&mut self) {
        if let Some(path) = saved::ask_open(saved::TAB_EXT) {
            self.open_tab_file(&path);
        }
    }

    pub fn open_tab_file(&mut self, path: &std::path::Path) {
        let r = saved::read::<TabFile>(path, saved::TAB_EXT);
        let r = r.map(|file| {
            self.tabs.push(Self::tab_from_state(file.tab));
            self.active = self.tabs.len() - 1;
        });
        self.report(r, |()| format!("Opened {}", path.display()));
    }

    pub fn save_workspace(&mut self) {
        let tabs: Vec<TabState> = self.tabs.iter().map(Self::tab_state).collect();
        let Some(path) = saved::ask_save(saved::WORKSPACE_EXT, "workspace") else {
            return;
        };
        let r = saved::write(&path, &WorkspaceFile::new(tabs, self.active));
        self.report(r, |()| format!("Saved {}", path.display()));
    }

    pub fn open_workspace(&mut self) {
        if let Some(path) = saved::ask_open(saved::WORKSPACE_EXT) {
            self.open_workspace_file(&path);
        }
    }

    pub fn open_workspace_file(&mut self, path: &std::path::Path) {
        let r = saved::read::<WorkspaceFile>(path, saved::WORKSPACE_EXT);
        let r = r.and_then(|file| {
            if file.tabs.is_empty() {
                return Err("the workspace has no tabs".into());
            }
            for tab in &mut self.tabs {
                tab.stop();
            }
            self.tabs = file.tabs.into_iter().map(Self::tab_from_state).collect();
            self.active = file.active.min(self.tabs.len() - 1);
            Ok(())
        });
        self.report(r, |()| format!("Opened {}", path.display()));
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
        if pressed(&BACK) {
            self.tab().go_back();
        }
        if pressed(&FORWARD) {
            self.tab().go_forward();
        }
        if pressed(&FAVOURITE) {
            self.add_favourite();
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
            ui.label(
                egui::RichText::new("👁 Wedjat")
                    .strong()
                    .color(theme::accent().color()),
            );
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
                if ui.button("Open search…").clicked() {
                    self.open_search();
                }
                if ui.button("Save search…").clicked() {
                    self.save_search(false);
                }
                if ui
                    .button("Save search with settings…")
                    .on_hover_text("Also stores matching, document and archive settings")
                    .clicked()
                {
                    self.save_search(true);
                }
                ui.separator();
                if ui.button("Open tab…").clicked() {
                    self.open_tab();
                }
                if ui
                    .button("Save tab with results…")
                    .on_hover_text("The results and the Back/Forward steps of this tab")
                    .clicked()
                {
                    self.save_tab();
                }
                if ui.button("Open workspace…").clicked() {
                    self.open_workspace();
                }
                if ui
                    .button("Save workspace…")
                    .on_hover_text("Every tab")
                    .clicked()
                {
                    self.save_workspace();
                }
                ui.separator();
                let has_results = !self.tabs[self.active].results.is_empty();
                if ui
                    .add_enabled(has_results, egui::Button::new("Export results…"))
                    .clicked()
                {
                    self.export_ui.open = true;
                }
                if ui
                    .add_enabled(
                        has_results && self.copy_job.is_none(),
                        egui::Button::new("Copy found files…"),
                    )
                    .clicked()
                {
                    self.copy_ui.open = true;
                }
                if ui
                    .add_enabled(has_results, egui::Button::new("Print…"))
                    .on_hover_text("Opens a printable report in your browser, with print preview")
                    .clicked()
                {
                    self.print();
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
                let has_results = !self.tabs[self.active].results.is_empty() && !running;
                let has_selection = !self.tabs[self.active].selection.is_empty() && !running;
                if ui
                    .add_enabled(has_results, egui::Button::new("Search within results"))
                    .clicked()
                {
                    self.refine(false);
                }
                if ui
                    .add_enabled(has_selection, egui::Button::new("Search within selected"))
                    .clicked()
                {
                    self.refine(true);
                }
                ui.separator();
                let (can_back, can_forward) = {
                    let t = &self.tabs[self.active];
                    (t.can_go_back(), t.can_go_forward())
                };
                if ui
                    .add_enabled(
                        can_back,
                        egui::Button::new("Back").shortcut_text(ui.ctx().format_shortcut(&BACK)),
                    )
                    .clicked()
                {
                    self.tab().go_back();
                }
                if ui
                    .add_enabled(
                        can_forward,
                        egui::Button::new("Forward")
                            .shortcut_text(ui.ctx().format_shortcut(&FORWARD)),
                    )
                    .clicked()
                {
                    self.tab().go_forward();
                }
                ui.separator();
                if ui
                    .add(
                        egui::Button::new("Add to favourites…")
                            .shortcut_text(ui.ctx().format_shortcut(&FAVOURITE)),
                    )
                    .clicked()
                {
                    self.add_favourite();
                }
                if ui.button("Favourites…").clicked() {
                    self.fav_ui.open = true;
                }
                ui.separator();
                if ui.button("Clear column filters").clicked() {
                    self.tab().clear_filters();
                }
            });
            ui.menu_button("Tools", |ui| {
                if ui.button("Indexes…").clicked() {
                    self.indexes.refresh_all();
                    self.index_ui.open = true;
                }
                if ui
                    .button("Index search…")
                    .on_hover_text("Results as you type, from an index")
                    .clicked()
                {
                    self.quick_ui.open = true;
                }
                ui.separator();
                if ui.button("Search assistant…").clicked() {
                    let loc = self.tabs[self.active].form.locations.clone();
                    self.assistant.start(&loc);
                }
                if ui.button("Regular-expression builder…").clicked() {
                    self.regex.open = true;
                }
                ui.separator();
                if crate::shell::installed() {
                    if ui.button("Remove from the file manager menu").clicked() {
                        self.notice =
                            Some(crate::shell::uninstall().unwrap_or_else(|e| format!("⚠ {e}")));
                    }
                } else if ui
                    .button("Add “Search with Wedjat” to the file manager menu")
                    .on_hover_text("Also opens saved searches, tabs and workspaces with Wedjat")
                    .clicked()
                {
                    self.notice =
                        Some(crate::shell::install().unwrap_or_else(|e| format!("⚠ {e}")));
                }
                ui.separator();
                if ui.button("Settings…").clicked() {
                    self.show_settings = true;
                }
            });
            ui.menu_button("View", |ui| {
                ui.checkbox(&mut self.full_mode, "Options drawer");
                ui.separator();
                ui.label("Detail pane");
                ui.radio_value(&mut self.pane, PanePlacement::Right, "Beside the results");
                ui.radio_value(&mut self.pane, PanePlacement::Below, "Below the results");
                ui.radio_value(&mut self.pane, PanePlacement::Hidden, "Hidden");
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
            let updating: Vec<String> = self
                .indexes
                .registry
                .indexes
                .iter()
                .filter(|e| self.indexes.is_running(&e.name))
                .map(|e| e.name.clone())
                .collect();
            if !updating.is_empty() {
                ui.separator();
                ui.label(format!("Updating index: {}", updating.join(", ")));
            }
            if let Some(name) = &tab.via_index {
                ui.separator();
                ui.label(format!("⚡ via index {name}"));
            }
            if let Some(job) = &self.copy_job {
                ui.separator();
                ui.spinner();
                ui.label(format!(
                    "Copying {} of {}",
                    job.done
                        .load(std::sync::atomic::Ordering::Relaxed)
                        .min(job.total),
                    job.total
                ));
                if ui.small_button("Stop").clicked() {
                    job.cancel();
                }
            }
            if let Some(n) = &self.notice {
                ui.separator();
                ui.label(n);
            }
        });
    }

    fn windows(&mut self, ctx: &egui::Context) {
        ui_index::manager_window(ctx, &mut self.index_ui, &mut self.indexes);
        if let Some(QuickAction::FullSearch { text, index }) =
            ui_index::quick_window(ctx, &mut self.quick_ui, &self.indexes)
        {
            let base = self.tabs[self.active].form.clone();
            let locations = self
                .indexes
                .registry
                .resolve(&index)
                .ok()
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|e| self.indexes.info.get(&e.name).and_then(|i| i.def.as_ref()))
                        .map(|d| d.locations.clone())
                        .collect::<Vec<_>>()
                        .join(";")
                })
                .filter(|l| !l.is_empty())
                .unwrap_or(base.locations.clone());
            let form = CriteriaForm {
                text,
                text_type: wedjat_core::ExprType::Boolean,
                name: String::new(),
                locations,
                index,
                ..base
            };
            self.tabs.push(SearchTab::new(form));
            self.active = self.tabs.len() - 1;
            self.start_search();
        }
        if self.export_ui.open || self.copy_ui.open {
            let mut export_ui = std::mem::take(&mut self.export_ui);
            let mut copy_ui = std::mem::take(&mut self.copy_ui);
            let job = {
                let results = self.results();
                ui_output::export_window(ctx, &mut export_ui, &results);
                ui_output::copy_window(ctx, &mut copy_ui, &results)
            };
            self.export_ui = export_ui;
            self.copy_ui = copy_ui;
            if let Some(job) = job {
                self.copy_job = Some(job);
            }
        }
        if self.show_settings {
            let mut open = true;
            if settings::window(ctx, &mut open, &mut self.settings) {
                if self.settings.single_window != crate::single::enabled() {
                    crate::single::set_enabled(self.settings.single_window);
                    self.single = if self.settings.single_window {
                        crate::single::listen()
                    } else {
                        None
                    };
                }
                theme::install(ctx, self.settings.accent);
                ctx.set_theme(self.settings.theme.preference());
                for tab in &mut self.tabs {
                    tab.viewer = None;
                    tab.syntax_colouring = self.settings.syntax_colouring;
                }
            }
            self.show_settings = open;
        }
        match favourites::window(ctx, &mut self.fav_ui, &mut self.favourites) {
            Some(FavAction::Load(form)) => {
                let tab = self.tab();
                tab.form = form;
                tab.title = tab.form.title();
            }
            Some(FavAction::Run(form)) => {
                self.tabs.push(SearchTab::new(form));
                self.active = self.tabs.len() - 1;
                self.start_search();
            }
            None => {}
        }
        let base = self.tabs[self.active].form.clone();
        if let Some(form) = assistant::assistant_window(ctx, &mut self.assistant, &base) {
            self.tabs.push(SearchTab::new(form));
            self.active = self.tabs.len() - 1;
            self.start_search();
        }
        if let Some((target, pattern)) = assistant::regex_window(ctx, &mut self.regex) {
            let case = self.regex.case_sensitive;
            let f = &mut self.tab().form;
            match target {
                Target::Text => {
                    f.text = pattern;
                    f.text_type = wedjat_core::ExprType::Regex;
                    f.text_case = case;
                }
                Target::Name => {
                    f.name = pattern;
                    f.name_type = wedjat_core::ExprType::Regex;
                    f.name_case = case;
                }
            }
        }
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
                    if cfg!(windows) {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .button("Phones and cameras…")
                                .on_hover_text("Portable devices connected with MTP")
                                .clicked()
                            {
                                self.devices = Some(wedjat_mtp::devices());
                            }
                            match &self.devices {
                                Some(Ok(list)) if list.is_empty() => {
                                    ui.label(egui::RichText::new("No devices connected.").weak());
                                }
                                Some(Ok(list)) => {
                                    for d in list {
                                        if ui.button(format!("＋ {}", d.name)).clicked() {
                                            if !text.ends_with('\n') && !text.is_empty() {
                                                text.push('\n');
                                            }
                                            text.push_str(&format!("mtp:{}", d.name));
                                        }
                                    }
                                }
                                Some(Err(e)) => {
                                    ui.colored_label(ui.visuals().error_fg_color, e);
                                }
                                None => {}
                            }
                        });
                    }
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
        if self.indexes.poll() {
            running = true;
        }
        let launches: Vec<crate::single::Launch> = self
            .single
            .as_ref()
            .map(|l| l.launches.try_iter().collect())
            .unwrap_or_default();
        for launch in launches {
            self.open_launch(ctx, launch);
        }
        if self.single.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if self
            .indexes
            .info
            .values()
            .filter_map(|i| i.def.as_ref())
            .any(|d| d.watch || d.schedule_minutes > 0)
        {
            // Schedules and watchers are checked even when nothing else happens.
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if let Some(job) = &mut self.copy_job {
            running = true;
            if let Some(summary) = job.poll() {
                self.notice = Some(ui_output::describe(&summary));
                self.copy_job = None;
            }
        }
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        for tab in &mut self.tabs {
            tab.syntax_colouring = self.settings.syntax_colouring;
            let was_running = tab.is_running();
            tab.poll();
            if was_running && !tab.found_alerted && !tab.results.is_empty() {
                tab.found_alerted = true;
                if self.settings.sound_found {
                    crate::alerts::play(crate::alerts::Event::Found, &self.settings.sound_file);
                }
            }
            if was_running && !tab.is_running() {
                if self.settings.sound_finished {
                    crate::alerts::play(crate::alerts::Event::Finished, &self.settings.sound_file);
                }
                if self.settings.notify_finished && !focused {
                    let found = tab.stats.map_or(0, |s| s.found_files);
                    crate::alerts::notify(
                        "Search finished",
                        &format!("{found} found for “{}”", tab.title),
                    );
                }
            }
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
        let history = if self.settings.clear_history_on_exit {
            History::default()
        } else {
            self.history.clone()
        };
        storage.set_string("history.names", history.names.save());
        storage.set_string("history.texts", history.texts.save());
        storage.set_string("history.locations", history.locations.save());
        eframe::set_value(storage, "settings", &self.settings);
        eframe::set_value(storage, "favourites", &self.favourites);
        eframe::set_value(storage, "last_form", &self.tabs[self.active].form);
        storage.set_string("ui.full_mode", self.full_mode.to_string());
        storage.set_string("ui.pane", self.pane.key().to_string());
    }
}
