// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The application shell: tabs, menus, shortcuts, panels and saved settings.

use crate::assistant::{self, Assistant, RegexBuilder, Target};
use crate::background::{Done, Latest, Task};
use crate::columns::{self, Column};
use crate::favourites::{self, Draft, FavAction, Favourite, FavouritesUi};
use crate::form::CriteriaForm;
use crate::history::{History, Recent};
use crate::saved::{self, Opened, SearchFile, TabFile, TabState, WorkspaceFile};
use crate::settings::{self, Settings};
use crate::tab::{DetailTab, SearchTab, Snapshot};
use crate::ui_index::{self, IndexService, ManagerUi, QuickAction, QuickUi};
use crate::ui_output::{self, CopyJob, CopyUi, Counts, ExportUi, Results};
use crate::updates::{Updates, Wish};
use crate::{format, theme, ui_criteria, ui_detail, ui_results};
use egui::{Key, KeyboardShortcut, Modifiers, Ui};
use std::path::{Path, PathBuf};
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

/// Boxes to choose the columns of the result table with.
pub fn column_choice(ui: &mut Ui, shown: &mut Vec<Column>) {
    for col in Column::ALL.into_iter().filter(|c| c.is_offered()) {
        let mut on = shown.contains(&col);
        // The name always stays.
        let name = col == Column::Name;
        if ui
            .add_enabled(!name, egui::Checkbox::new(&mut on, col.title()))
            .changed()
        {
            if on {
                // Where it belongs among the others.
                let place = shown
                    .iter()
                    .position(|c| c.index() > col.index())
                    .unwrap_or(shown.len());
                shown.insert(place, col);
            } else {
                shown.retain(|c| *c != col);
            }
        }
    }
    ui.separator();
    if ui.button("Usual columns").clicked() {
        *shown = columns::USUAL.to_vec();
        ui.close();
    }
}

/// Text selected with the mouse, on its way to a new search instead of the clipboard.
#[derive(Default)]
struct Selection {
    wanted: bool,
    given: Option<String>,
}

struct SelectionTaker(std::sync::Arc<std::sync::Mutex<Selection>>);

impl egui::Plugin for SelectionTaker {
    fn debug_name(&self) -> &'static str {
        "selection taker"
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let Ok(mut s) = self.0.lock() else { return };
        if !std::mem::take(&mut s.wanted) {
            return;
        }
        let mut given = String::new();
        output.platform_output.commands.retain(|c| match c {
            egui::OutputCommand::CopyText(text) => {
                given.clone_from(text);
                false
            }
            _ => true,
        });
        s.given = Some(given);
        ctx.request_repaint();
    }
}

/// An opened file that wants to run programs, until the user has decided.
struct Asking {
    path: PathBuf,
    opened: Opened,
    programs: Vec<String>,
}

/// What the system does with the selected files, see [`WedjatApp::hand_over`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handover {
    Drag,
    Menu,
}

type FilesOnDisk = Result<Vec<std::path::PathBuf>, String>;

/// The files of results; entries of archives and mail files are unpacked.
fn on_disk(
    hits: &[std::sync::Arc<wedjat_core::FileHit>],
    containers: &wedjat_core::ContainerOptions,
) -> FilesOnDisk {
    hits.iter()
        .map(|hit| match &hit.source {
            Some(src) => wedjat_core::extract_virtual_temp(src, containers),
            None => std::path::absolute(&hit.path).map_err(|e| e.to_string()),
        })
        .collect()
}

pub struct WedjatApp {
    ctx: egui::Context,
    handover: Option<(Handover, std::sync::mpsc::Receiver<FilesOnDisk>)>,
    /// How many more frames to draw before.
    handover_wait: u8,
    pub tabs: Vec<SearchTab>,
    pub active: usize,
    pub full_mode: bool,
    pub pane: PanePlacement,
    pub history: History,
    /// Text of the location-list editor while it is open.
    pub locations_editor: Option<String>,
    show_about: bool,
    updates: Updates,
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
    /// Things being done in the background.
    tasks: Vec<Task>,
    export_task: Option<Task>,
    asking: Vec<Asking>,
    selection: std::sync::Arc<std::sync::Mutex<Selection>>,
    /// Kept open: on Linux, copied files are gone when their program lets go of them.
    clipboard: std::sync::Arc<std::sync::Mutex<Option<arboard::Clipboard>>>,
    pub script_check: Latest<(String, String), Result<(), String>>,
    pub indexes: IndexService,
    pub index_ui: ManagerUi,
    pub quick_ui: QuickUi,
    pub ocr_probe: OcrProbe,
    single: Option<crate::single::Listener>,
    /// Portable devices listed in the locations editor.
    devices: Latest<u32, Result<Vec<wedjat_mtp::Device>, String>>,
    /// How often the devices were asked for.
    devices_asked: u32,
}

/// The Tesseract program found: its path, version and installed languages.
pub type TesseractInfo = (std::path::PathBuf, String, Vec<String>);

/// What was found about the Tesseract program (checked again when its path changes).
#[derive(Default)]
pub struct OcrProbe {
    found: Latest<Option<PathBuf>, Result<TesseractInfo, String>>,
    /// The path is being typed: nothing is started before it is complete.
    pub typing: bool,
}

impl OcrProbe {
    /// The program, version and languages, or why it is unavailable; `None` until known.
    pub fn check(
        &mut self,
        ctx: &egui::Context,
        configured: &Option<PathBuf>,
    ) -> Option<Result<TesseractInfo, String>> {
        if !self.typing {
            self.found.ask(
                ctx,
                configured,
                |configured| match wedjat_ocr::find_tesseract(configured.as_deref()) {
                    Some(exe) => {
                        let version = wedjat_ocr::version(&exe).unwrap_or_default();
                        let langs = wedjat_ocr::languages(&exe).unwrap_or_default();
                        Ok((exe, version, langs))
                    }
                    None if configured.is_some() => {
                        Err("Tesseract was not found at that path".into())
                    }
                    None => Err(
                        "Tesseract was not found. Install it (see the Tesseract project's \
                         downloads for Windows and macOS, or your Linux package manager), or \
                         give its path below."
                            .into(),
                    ),
                },
            );
        }
        self.found.value().cloned()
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
const SELECTED_TEXT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);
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
        let selection = std::sync::Arc::<std::sync::Mutex<Selection>>::default();
        cc.egui_ctx.add_plugin(SelectionTaker(selection.clone()));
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
            ctx: cc.egui_ctx.clone(),
            handover: None,
            handover_wait: 0,
            tabs: vec![tab],
            active: 0,
            full_mode: get("ui.full_mode").is_some_and(|v| v == "true"),
            pane: PanePlacement::from_key(&get("ui.pane").unwrap_or_default()),
            history,
            locations_editor: None,
            show_about: false,
            updates: Updates::default(),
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
            tasks: Vec::new(),
            export_task: None,
            asking: Vec::new(),
            selection,
            clipboard: std::sync::Arc::default(),
            script_check: Latest::default(),
            indexes: IndexService::load(),
            index_ui: ManagerUi::default(),
            quick_ui: QuickUi::default(),
            ocr_probe: OcrProbe::default(),
            single: crate::single::enabled()
                .then(crate::single::listen)
                .flatten(),
            devices: Latest::default(),
            devices_asked: 0,
        };
        app.take_tabs_of_update(open.is_none());
        if let Some(path) = open {
            app.open_file(&path);
        }
        if startup.update_failed || crate::updates::take_failure_word() {
            app.updates.say(
                "⚠ The new version was not installed. Close all windows of Wedjat and its console \
                 tools, then try again.",
            );
        }
        app
    }

    /// Opens the tabs of the window that was closed for an update again.
    fn take_tabs_of_update(&mut self, wanted: bool) {
        let file = crate::updates::tabs_file();
        if !file.exists() {
            return;
        }
        // This user's own tabs, so their programs and scripts need no new permission.
        let opened = Opened::read(&file);
        let _ = std::fs::remove_file(&file);
        if let Ok(opened) = opened.map_err(|e| self.notice = Some(format!("⚠ {e}")))
            && wanted
        {
            self.use_opened(&file, opened);
            self.notice = Some(format!("This is {}", wedjat_core::banner()));
        }
    }

    fn follow_wish(&mut self, ctx: &egui::Context, wish: Wish) {
        let done = match wish {
            Wish::Page(address) => crate::platform::open_page(&address),
            Wish::Install(file) => self.install(ctx, &file),
        };
        if let Err(e) = done {
            self.updates.say(format!("⚠ {e}"));
        }
    }

    /// Hands over to the installer of a new version, which waits until Wedjat has ended.
    fn install(&mut self, ctx: &egui::Context, installer: &Path) -> Result<(), String> {
        if self.indexes.is_updating()
            || self.copy_job.is_some()
            || self.export_task.is_some()
            || !self.tasks.is_empty()
        {
            return Err(
                "Wedjat is still updating an index or writing files. Install the new version when \
                 that is done."
                    .into(),
            );
        }
        let tabs: Vec<TabState> = self.tabs.iter().map(Self::tab_state).collect();
        let kept = crate::updates::tabs_file();
        saved::write(&kept, &WorkspaceFile::new(tabs, self.active))?;
        // The copy stays where it is: for everyone, or for this user.
        let place = if crate::updates::for_everyone() {
            "/ALLUSERS"
        } else {
            "/CURRENTUSER"
        };
        std::process::Command::new(installer)
            .args(["/S", "/UPDATE", place])
            .spawn()
            .map_err(|e| {
                let _ = std::fs::remove_file(&kept);
                format!("the installer could not be started: {e}")
            })?;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        Ok(())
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
    fn results(&self, selected_only: bool) -> Results {
        let tab = &self.tabs[self.active];
        Results {
            hits: if selected_only {
                tab.selected()
            } else {
                tab.shown()
            },
            messages: tab.messages.clone(),
            stats: tab.current_stats().unwrap_or_default(),
            containers: tab.containers.clone(),
        }
    }

    /// Does something in the background; its outcome is shown in the status bar.
    pub fn run_task(
        &mut self,
        label: &str,
        work: impl FnOnce() -> Result<Done, String> + Send + 'static,
    ) {
        self.tasks.push(Task::start(&self.ctx, label, work));
    }

    /// Opens a result with its default application (entries of archives and mail are copied
    /// to a temporary file first).
    pub fn open_result(&mut self, idx: usize) {
        let tab = &self.tabs[self.active];
        let Some(hit) = tab.results.get(idx).cloned() else {
            return;
        };
        let containers = tab.containers.clone();
        self.run_task("Opening", move || {
            match &hit.source {
                Some(_) if hit.is_dir => Err("folders inside archives cannot be opened".into()),
                Some(src) => wedjat_core::extract_virtual_temp(src, &containers)
                    .and_then(|p| crate::platform::open(&p)),
                None => crate::platform::open(&hit.path),
            }
            .map(|()| Done::default())
        });
    }

    /// Saves an entry of an archive or mail file in the downloads folder.
    pub fn save_result(&mut self, idx: usize) {
        let tab = &self.tabs[self.active];
        let Some(src) = tab.results.get(idx).and_then(|h| h.source.clone()) else {
            return;
        };
        let containers = tab.containers.clone();
        self.run_task("Saving", move || {
            let folder = dirs::download_dir()
                .or_else(dirs::home_dir)
                .ok_or("there is no downloads folder")?;
            wedjat_core::save_virtual(&src, &containers, &folder)
                .map(|p| Done::say(format!("Saved {}", p.display())))
        });
    }

    /// Opens a result in the configured editor at `line` (entries of archives and mail are
    /// copied to a temporary file first).
    pub fn edit_result(&mut self, idx: usize, line: u64) {
        let tab = &self.tabs[self.active];
        let Some(hit) = tab.results.get(idx).cloned() else {
            return;
        };
        let containers = tab.containers.clone();
        if self.settings.editor.trim().is_empty() {
            self.notice = Some("Choose an editor first: Tools ➡ Settings ➡ Editor".into());
            return;
        }
        let editor = self.settings.editor.clone();
        self.run_task("Opening", move || {
            let path = match &hit.source {
                Some(src) => wedjat_core::extract_virtual_temp(src, &containers)?,
                None => hit.path.clone(),
            };
            crate::platform::open_in_editor(&editor, &path, line).map(|()| Done::default())
        });
    }

    /// Opens a saved search, tab or workspace, by its file type.
    pub fn open_file(&mut self, path: &Path) {
        match Opened::read(path) {
            Ok(mut opened) => {
                let programs = opened.programs();
                if programs.is_empty() {
                    self.use_opened(path, opened);
                } else {
                    self.asking.push(Asking {
                        path: path.to_path_buf(),
                        opened,
                        programs,
                    });
                }
            }
            Err(e) => self.notice = Some(format!("⚠ {e}")),
        }
    }

    fn use_opened(&mut self, path: &Path, opened: Opened) {
        let result = match opened {
            Opened::Search(file) => {
                let tab = self.tab();
                if file.with_settings {
                    tab.form = file.form;
                } else {
                    tab.form.take_criteria(&file.form);
                }
                tab.title = tab.form.title();
                Ok(())
            }
            Opened::Tab(state) => {
                self.tabs.push(Self::tab_from_state(*state));
                self.active = self.tabs.len() - 1;
                Ok(())
            }
            Opened::Workspace(file) if file.tabs.is_empty() => {
                Err("the workspace has no tabs".into())
            }
            Opened::Workspace(file) => {
                for tab in &mut self.tabs {
                    tab.stop();
                }
                self.tabs = file.tabs.into_iter().map(Self::tab_from_state).collect();
                self.active = file.active.min(self.tabs.len() - 1);
                Ok(())
            }
        };
        self.report(result, |()| format!("Opened {}", path.display()));
    }

    pub fn print(&mut self) {
        let report = if self.tabs[self.active].form.text.trim().is_empty() {
            wedjat_report::Report::Files
        } else {
            wedjat_report::Report::Lines
        };
        let results = self.results(false);
        self.run_task("Preparing to print", move || {
            ui_output::print(&results, report)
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
        match self.indexes.registry.resolve(&index) {
            Ok(entries) => self.tab().start_indexed(&index, entries),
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

    /// Searches for the text selected with the mouse, once it was handed out.
    fn search_for_selection(&mut self) {
        let given = match self.selection.lock() {
            Ok(mut s) => s.given.take(),
            Err(_) => return,
        };
        match given {
            None => {}
            // A search looks at one line at a time.
            Some(text) => match text.lines().map(str::trim).find(|l| !l.is_empty()) {
                Some(line) => self.new_search_for(line.to_string()),
                None => {
                    self.notice =
                        Some("Select some text in the matches or the viewer first".into());
                }
            },
        }
    }

    /// Hands the selected files to the system: to its context menu, or to be dragged. Entries of
    /// archives and mail files are unpacked to a temporary folder first.
    pub fn hand_over(&mut self, what: Handover) {
        if self.handover.is_some() {
            return;
        }
        let tab = &self.tabs[self.active];
        let (hits, containers) = (tab.selected(), tab.containers.clone());
        if hits.is_empty() {
            return;
        }
        let (send, files) = std::sync::mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(on_disk(&hits, &containers));
            ctx.request_repaint();
        });
        self.handover = Some((what, files));
        self.handover_wait = if what == Handover::Menu { 2 } else { 0 };
    }

    /// Continues with [`Self::hand_over`] once the files are there. The system then takes over
    /// until the menu is closed or the files are dropped.
    fn finish_handover(&mut self, frame: &eframe::Frame) {
        let Some((what, files)) = &self.handover else {
            return;
        };
        let what = *what;
        // First a picture without our own menu: the system's stops all drawing.
        if self.handover_wait > 0 {
            self.handover_wait -= 1;
            self.ctx.request_repaint();
            return;
        }
        let files = match files.try_recv() {
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("the files could not be read".into()),
            Ok(files) => files,
        };
        self.handover = None;
        let done = files.and_then(|files| match what {
            Handover::Drag => crate::native::drag(frame, &files),
            Handover::Menu => crate::native::menu(frame, &files),
        });
        if let Err(e) = done {
            self.notice = Some(format!("⚠ {e}"));
        }
    }

    /// Copies the selected files themselves, for pasting in a file manager. Entries of archives
    /// and mail files are unpacked to a temporary folder first.
    pub fn copy_files(&mut self) {
        let tab = &self.tabs[self.active];
        let (hits, containers) = (tab.selected(), tab.containers.clone());
        if hits.is_empty() {
            return;
        }
        let clipboard = self.clipboard.clone();
        self.run_task("Copying", move || {
            let files = on_disk(&hits, &containers)?;
            let mut held = clipboard
                .lock()
                .map_err(|_| "the clipboard is not available")?;
            if held.is_none() {
                *held = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
            }
            if let Some(c) = held.as_mut() {
                c.set().file_list(&files).map_err(|e| e.to_string())?;
            }
            Ok(Done::say(format!(
                "Copied {} file(s); paste them in a file manager",
                files.len()
            )))
        });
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
            self.open_file(&path);
        }
    }

    pub fn save_tab(&mut self) {
        let state = Self::tab_state(&self.tabs[self.active]);
        let title = self.tabs[self.active].title.clone();
        let Some(path) = saved::ask_save(saved::TAB_EXT, &saved::file_stem(&title)) else {
            return;
        };
        self.run_task("Saving the tab", move || {
            saved::write(&path, &TabFile::new(state))?;
            Ok(Done::say(format!("Saved {}", path.display())))
        });
    }

    pub fn open_tab(&mut self) {
        if let Some(path) = saved::ask_open(saved::TAB_EXT) {
            self.open_file(&path);
        }
    }

    pub fn save_workspace(&mut self) {
        let tabs: Vec<TabState> = self.tabs.iter().map(Self::tab_state).collect();
        let Some(path) = saved::ask_save(saved::WORKSPACE_EXT, "workspace") else {
            return;
        };
        let active = self.active;
        self.run_task("Saving the workspace", move || {
            saved::write(&path, &WorkspaceFile::new(tabs, active))?;
            Ok(Done::say(format!("Saved {}", path.display())))
        });
    }

    pub fn open_workspace(&mut self) {
        if let Some(path) = saved::ask_open(saved::WORKSPACE_EXT) {
            self.open_file(&path);
        }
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
            let ink = theme::accent_ink(ui);
            crate::icon::eye(ui, 16.0, ink);
            ui.label(egui::RichText::new("Wedjat").strong().color(ink));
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
                if ui
                    .add(
                        egui::Button::new("Search for selected text")
                            .shortcut_text(ui.ctx().format_shortcut(&SELECTED_TEXT)),
                    )
                    .on_hover_text("Select text in the matches or the viewer, then press the keys")
                    .clicked()
                {
                    self.notice = Some(format!(
                        "Select text in the matches or the viewer, then press {}",
                        ui.ctx().format_shortcut(&SELECTED_TEXT)
                    ));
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
                ui.separator();
                // Stays open, for choosing several.
                egui::containers::menu::SubMenuButton::new("Columns")
                    .config(
                        egui::containers::menu::MenuConfig::new()
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                    )
                    .ui(ui, |ui| column_choice(ui, &mut self.settings.columns));
            });
            ui.menu_button("Help", |ui| {
                if crate::updates::allowed()
                    && ui
                        .add_enabled(
                            !self.updates.is_looking(),
                            egui::Button::new("Check for updates"),
                        )
                        .clicked()
                {
                    self.updates.look(ui.ctx(), &mut self.settings);
                }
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
                .add(egui::Button::new("➕").frame(false))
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
            for task in self.tasks.iter().chain(&self.export_task) {
                ui.separator();
                ui.spinner();
                ui.label(format!("{}…", task.label));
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

    /// Shows how a background task went.
    fn finish(&mut self, ctx: &egui::Context, outcome: Result<Done, String>) {
        match outcome {
            Ok(done) => {
                if let Some(text) = done.clipboard {
                    ctx.copy_text(text);
                }
                if !done.notice.is_empty() {
                    self.notice = Some(done.notice);
                }
            }
            Err(e) => self.notice = Some(format!("⚠ {e}")),
        }
    }

    /// Asks before programs or scripts named in an opened file are used.
    fn asking_window(&mut self, ctx: &egui::Context) {
        let Some(q) = self.asking.first() else {
            return;
        };
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("asking")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading("This file wants to run programs");
            ui.label(format!(
                "{} contains settings that make a search run the following on your computer. \
                 Use them only if you trust where the file comes from.",
                q.path.display()
            ));
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for p in &q.programs {
                        ui.label(egui::RichText::new(p).monospace());
                        ui.separator();
                    }
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(theme::primary_button("Open without them")).clicked() {
                    answer = Some(Some(false));
                }
                if ui.button("Open and use them").clicked() {
                    answer = Some(Some(true));
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(None);
                }
            });
        });
        if let Some(answer) = answer {
            let mut q = self.asking.remove(0);
            match answer {
                Some(true) => self.use_opened(&q.path, q.opened),
                Some(false) => {
                    q.opened.clear_programs();
                    self.use_opened(&q.path, q.opened);
                }
                None => {}
            }
        }
    }

    fn windows(&mut self, ctx: &egui::Context) {
        self.asking_window(ctx);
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
            let tab = &self.tabs[self.active];
            let counts = Counts {
                shown: tab.view.len(),
                selected: tab.selected_count(),
            };
            let busy = self.export_task.is_some();
            if let Some(target) = ui_output::export_window(ctx, &mut export_ui, counts, busy) {
                let results = self.results(export_ui.selected_only);
                export_ui.status = None;
                let settings = export_ui.clone();
                self.export_task = Some(Task::start(ctx, "Exporting", move || {
                    settings.export(&results, &target)
                }));
            }
            if let Some((dest, opts)) = ui_output::copy_window(ctx, &mut copy_ui, counts) {
                let results = self.results(copy_ui.selected_only);
                self.copy_job = Some(CopyJob::start(results, dest, opts));
            }
            self.export_ui = export_ui;
            self.copy_ui = copy_ui;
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
                    tab.forget_viewer();
                    tab.syntax_colouring = self.settings.syntax_colouring;
                    tab.tab_width = self.settings.tab_width;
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
                    let mut add: Vec<std::path::PathBuf> = Vec::new();
                    ui.horizontal(|ui| {
                        if ui.button("Add folders…").clicked() {
                            add = rfd::FileDialog::new().pick_folders().unwrap_or_default();
                        }
                        if ui.button("Add files…").clicked() {
                            add = rfd::FileDialog::new().pick_files().unwrap_or_default();
                        }
                    });
                    for p in add {
                        if !text.is_empty() && !text.ends_with('\n') {
                            text.push('\n');
                        }
                        text.push_str(&p.display().to_string());
                    }
                    if cfg!(windows) {
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .button("Phones and cameras (experimental)…")
                                .on_hover_text("Portable devices connected with MTP")
                                .clicked()
                            {
                                self.devices_asked += 1;
                            }
                            if self.devices_asked > 0 {
                                self.devices
                                    .ask(ctx, &self.devices_asked, |_| wedjat_mtp::devices());
                                if self.devices.busy() {
                                    ui.spinner();
                                }
                            }
                            match self.devices.value() {
                                Some(Ok(list)) if list.is_empty() => {
                                    ui.label(egui::RichText::new("No devices connected.").weak());
                                }
                                Some(Ok(list)) => {
                                    for d in list {
                                        if ui.button(format!("➕ {}", d.name)).clicked() {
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
                        apply = ui.add(theme::primary_button("Apply")).clicked();
                        cancel = ui.button("Cancel").clicked();
                        ui.separator();
                        let list = || rfd::FileDialog::new().add_filter("Location list", &["txt"]);
                        if ui.button("Load…").clicked()
                            && let Some(p) = list().pick_file()
                        {
                            match std::fs::read_to_string(&p) {
                                Ok(t) => text = t,
                                Err(e) => {
                                    self.notice = Some(format!("⚠ {}: {e}", p.display()));
                                }
                            }
                        }
                        if ui.button("Save…").clicked()
                            && let Some(p) = list().set_file_name("locations.txt").save_file()
                        {
                            let saved = wedjat_core::paths::write_atomic(&p, text.as_bytes());
                            self.notice = Some(match saved {
                                Ok(()) => format!("Saved {}", p.display()),
                                Err(e) => format!("⚠ {e}"),
                            });
                        }
                    });
                });
            if apply {
                let joined = text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| {
                        if l.contains('"') {
                            l.to_string()
                        } else {
                            wedjat_expr::locations::quote(l)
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
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.finish_handover(frame);
        #[cfg(target_os = "macos")]
        for path in crate::mac_open::files(ctx) {
            self.open_file(&path);
        }
        let mut running = false;
        if self.indexes.poll() {
            running = true;
        }
        if let Some(wish) = self.updates.poll(ctx, &mut self.settings) {
            self.follow_wish(ctx, wish);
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
            if let Some(outcome) = job.poll() {
                self.notice = Some(match outcome {
                    Ok(summary) => ui_output::describe(&summary),
                    Err(e) => format!("⚠ {e}"),
                });
                self.copy_job = None;
            }
        }
        running |= !self.tasks.is_empty() || self.export_task.is_some();
        let mut finished = Vec::new();
        self.tasks.retain(|t| match t.poll() {
            Some(outcome) => {
                finished.push(outcome);
                false
            }
            None => true,
        });
        for outcome in finished {
            self.finish(ctx, outcome);
        }
        if let Some(outcome) = self.export_task.as_ref().and_then(Task::poll) {
            self.export_task = None;
            self.export_ui.status = Some(match &outcome {
                Ok(done) => done.notice.clone(),
                Err(e) => format!("⚠ {e}"),
            });
            self.finish(ctx, outcome);
        }
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        let filters = self.settings.active_filters();
        crate::widgets::set_content_font(self.settings.content_font);
        for tab in &mut self.tabs {
            tab.syntax_colouring = self.settings.syntax_colouring;
            tab.tab_width = self.settings.tab_width;
            tab.global_filters.clone_from(&filters);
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
            tab.sync_viewer();
            tab.sync_pages();
            running |= tab.is_running()
                || tab.is_loading()
                || tab.pages.as_ref().is_some_and(crate::pages::Pages::is_busy);
        }
        running |= self.tabs[self.active].look_up(&self.settings.columns);
        if running {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        self.search_for_selection();
        if ctx.input_mut(|i| i.consume_shortcut(&SELECTED_TEXT))
            && let Ok(mut s) = self.selection.lock()
        {
            // Selected text is only handed out for copying; `Selection` takes it from there.
            s.wanted = true;
            ctx.input_mut(|i| i.events.push(egui::Event::Copy));
        }
        let bar = egui::Frame::new()
            .fill(ui.visuals().panel_fill)
            .inner_margin(egui::Margin::symmetric(12, 4));
        egui::Panel::top("menu")
            .frame(bar)
            .show(ui, |ui| self.menu_bar(ui));
        if self.updates.has_bar(&self.settings) {
            let wish = egui::Panel::top("updates")
                .frame(bar)
                .show(ui, |ui| self.updates.bar(ui, &mut self.settings))
                .inner;
            if let Some(wish) = wish {
                self.follow_wish(&ctx, wish);
            }
        }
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
                .default_size(330.0)
                .min_size(320.0)
                .show(ui, |ui| ui_criteria::options_drawer(self, ui));
        }
        let show_detail = !self.tabs[self.active].selection.is_empty();
        // Each place keeps its own size (a width beside, a height below), and the results keep
        // some room.
        let room = ui.available_rect_before_wrap().size();
        match self.pane {
            PanePlacement::Right if show_detail => {
                egui::Panel::right("detail-beside")
                    .resizable(true)
                    .default_size(440.0)
                    .min_size(260.0)
                    .max_size((room.x - 300.0).max(260.0))
                    .show(ui, |ui| ui_detail::show(self, ui));
            }
            PanePlacement::Below if show_detail => {
                egui::Panel::bottom("detail-below")
                    .resizable(true)
                    .default_size(300.0)
                    .min_size(140.0)
                    .max_size((room.y - 160.0).max(140.0))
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
