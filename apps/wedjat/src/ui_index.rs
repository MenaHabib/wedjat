// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Indexes in the desktop app: background updates (on demand, on a schedule, and when files
//! change), the Indexes window, and the as-you-type index search window.

use crate::format;
use crate::platform;
use egui::{RichText, Ui};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use wedjat_index::{
    Group, IndexDef, IndexEntry, IndexStatus, PathMap, QuickHit, Registry, UpdateMode,
    UpdateProgress, UpdateSummary, WedjatIndex,
};

/// What the manager shows about an index (read when it changes, not every frame).
#[derive(Clone)]
pub struct IndexInfo {
    pub items: u64,
    pub size: u64,
    pub status: IndexStatus,
    pub def: Option<IndexDef>,
    pub error: Option<String>,
}

enum JobKind {
    Full,
    Changes(usize),
}

struct Job {
    handle: JoinHandle<Result<UpdateSummary, String>>,
    progress: Arc<Mutex<UpdateProgress>>,
    cancel: Arc<AtomicBool>,
    kind: JobKind,
}

struct Watching {
    _watcher: wedjat_index::watch::Watcher,
    changes: Receiver<Vec<PathBuf>>,
    pending: Vec<PathBuf>,
}

/// Runs index updates in the background and keeps the list of indexes.
pub struct IndexService {
    pub registry: Registry,
    reg_path: PathBuf,
    pub info: HashMap<String, IndexInfo>,
    jobs: HashMap<String, Job>,
    watchers: HashMap<String, Watching>,
    last_run: HashMap<String, Instant>,
    /// Short reports of finished updates, newest last.
    pub log: Vec<String>,
}

impl IndexService {
    pub fn load() -> Self {
        let reg_path = Registry::default_path();
        let (registry, log) = match Registry::load(&reg_path) {
            Ok(r) => (r, Vec::new()),
            Err(e) => (Registry::default(), vec![format!("⚠ {e}")]),
        };
        let mut s = IndexService {
            registry,
            reg_path,
            info: HashMap::new(),
            jobs: HashMap::new(),
            watchers: HashMap::new(),
            last_run: HashMap::new(),
            log,
        };
        s.refresh_all();
        s
    }

    pub fn save(&mut self) {
        if let Err(e) = self.registry.save(&self.reg_path) {
            self.log.push(format!("⚠ {e}"));
        }
    }

    pub fn refresh(&mut self, name: &str) {
        let Some(e) = self.registry.find(name).cloned() else {
            self.info.remove(name);
            return;
        };
        let info = match WedjatIndex::open(&e.dir) {
            Ok(ix) => IndexInfo {
                items: ix.item_count(),
                size: ix.size_on_disk(),
                status: ix.status(),
                def: Some(ix.def.clone()),
                error: None,
            },
            Err(err) => IndexInfo {
                items: 0,
                size: 0,
                status: IndexStatus::default(),
                def: None,
                error: Some(err),
            },
        };
        self.info.insert(e.name.clone(), info);
    }

    pub fn refresh_all(&mut self) {
        let names: Vec<String> = self
            .registry
            .indexes
            .iter()
            .map(|i| i.name.clone())
            .collect();
        self.info.clear();
        for n in names {
            self.refresh(&n);
        }
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.jobs.contains_key(name)
    }

    pub fn progress(&self, name: &str) -> Option<UpdateProgress> {
        self.jobs
            .get(name)
            .and_then(|j| j.progress.lock().ok().map(|p| *p))
    }

    pub fn any_running(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub fn stop(&self, name: &str) {
        if let Some(j) = self.jobs.get(name) {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Starts a full (incremental or rebuilding) update of one index.
    pub fn start_update(&mut self, name: &str, mode: UpdateMode) {
        if self.jobs.contains_key(name) {
            return;
        }
        let Some(e) = self.registry.find(name).cloned() else {
            return;
        };
        if e.reference {
            self.log
                .push(format!("'{name}' is updated by the computer that keeps it"));
            return;
        }
        let progress = Arc::new(Mutex::new(UpdateProgress::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, c) = (progress.clone(), cancel.clone());
        let handle = std::thread::spawn(move || {
            let mut ix = WedjatIndex::open(&e.dir)?;
            ix.update(
                mode,
                &move |u| {
                    if let Ok(mut g) = p.lock() {
                        *g = u;
                    }
                },
                &c,
            )
        });
        self.last_run.insert(name.to_string(), Instant::now());
        self.jobs.insert(
            name.to_string(),
            Job {
                handle,
                progress,
                cancel,
                kind: JobKind::Full,
            },
        );
    }

    fn start_changes(&mut self, name: &str, paths: Vec<PathBuf>) {
        let Some(e) = self.registry.find(name).cloned() else {
            return;
        };
        let count = paths.len();
        let handle = std::thread::spawn(move || {
            let mut ix = WedjatIndex::open(&e.dir)?;
            ix.update_paths(&paths)
        });
        self.jobs.insert(
            name.to_string(),
            Job {
                handle,
                progress: Arc::new(Mutex::new(UpdateProgress::default())),
                cancel: Arc::new(AtomicBool::new(false)),
                kind: JobKind::Changes(count),
            },
        );
    }

    /// Called every frame: collects finished updates, runs scheduled ones and applies changes
    /// seen by the watchers. Returns true while something is running.
    pub fn poll(&mut self) -> bool {
        let finished: Vec<String> = self
            .jobs
            .iter()
            .filter(|(_, j)| j.handle.is_finished())
            .map(|(n, _)| n.clone())
            .collect();
        for name in finished {
            if let Some(job) = self.jobs.remove(&name) {
                let result = job
                    .handle
                    .join()
                    .unwrap_or_else(|_| Err("the update stopped unexpectedly".into()));
                let line = match (result, job.kind) {
                    (Ok(s), JobKind::Full) => format!(
                        "{name}: {} added, {} updated, {} removed{}{} in {:.1} s",
                        s.added,
                        s.updated,
                        s.removed,
                        if s.cancelled { " (stopped)" } else { "" },
                        if s.errors.is_empty() {
                            String::new()
                        } else {
                            format!(", {} problem(s)", s.errors.len())
                        },
                        s.elapsed.as_secs_f64()
                    ),
                    (Ok(s), JobKind::Changes(n)) => {
                        format!(
                            "{name}: {n} change(s) applied ({} updated, {} removed)",
                            s.updated, s.removed
                        )
                    }
                    (Err(e), _) => format!("⚠ {name}: {e}"),
                };
                self.log.push(line);
                if self.log.len() > 50 {
                    self.log.remove(0);
                }
                self.refresh(&name);
            }
        }
        // Schedules and watchers, for this computer's own indexes.
        let own: Vec<(String, IndexDef)> = self
            .registry
            .indexes
            .iter()
            .filter(|e| !e.reference)
            .filter_map(|e| {
                self.info
                    .get(&e.name)
                    .and_then(|i| i.def.clone())
                    .map(|d| (e.name.clone(), d))
            })
            .collect();
        for (name, def) in &own {
            if def.schedule_minutes > 0 && !self.jobs.contains_key(name) {
                let due = self
                    .last_run
                    .entry(name.clone())
                    .or_insert_with(Instant::now)
                    .elapsed()
                    >= Duration::from_secs(u64::from(def.schedule_minutes) * 60);
                if due {
                    self.start_update(name, UpdateMode::Incremental);
                }
            }
            if def.watch && !self.watchers.contains_key(name) {
                self.start_watching(name);
            }
            if !def.watch {
                self.watchers.remove(name);
            }
        }
        let watched: Vec<String> = self.watchers.keys().cloned().collect();
        for name in watched {
            let Some(w) = self.watchers.get_mut(&name) else {
                continue;
            };
            while let Ok(paths) = w.changes.try_recv() {
                w.pending.extend(paths);
            }
            if !w.pending.is_empty() && !self.jobs.contains_key(&name) {
                let mut paths = std::mem::take(&mut w.pending);
                paths.sort();
                paths.dedup();
                self.start_changes(&name, paths);
            }
        }
        // Forget watchers of indexes that were removed.
        let known: Vec<String> = own.iter().map(|(n, _)| n.clone()).collect();
        self.watchers.retain(|n, _| known.contains(n));
        self.any_running()
    }

    fn start_watching(&mut self, name: &str) {
        let Some(e) = self.registry.find(name).cloned() else {
            return;
        };
        let result = WedjatIndex::open(&e.dir).and_then(|ix| {
            let roots = wedjat_index::watch::roots_of(&ix)?;
            let (tx, rx) = channel();
            let w = wedjat_index::watch::watch(
                &roots,
                move |p| {
                    let _ = tx.send(p);
                },
                |_| {},
            )?;
            Ok((w, rx))
        });
        match result {
            Ok((w, rx)) => {
                self.watchers.insert(
                    name.to_string(),
                    Watching {
                        _watcher: w,
                        changes: rx,
                        pending: Vec::new(),
                    },
                );
            }
            Err(err) => {
                self.log
                    .push(format!("⚠ {name}: cannot watch for changes: {err}"));
                // Do not retry every frame: turn watching off for this session.
                if let Some(info) = self.info.get_mut(name)
                    && let Some(d) = info.def.as_mut()
                {
                    d.watch = false;
                }
            }
        }
    }

    /// Names of indexes and groups, for choosing one in a search.
    pub fn choices(&self) -> Vec<String> {
        self.registry
            .indexes
            .iter()
            .map(|i| i.name.clone())
            .chain(self.registry.groups.iter().map(|g| g.name.clone()))
            .collect()
    }

    /// Candidate files for a search, from an index or group.
    /// Candidate files for a search, from an index or group, and the document settings to
    /// check them with when they differ from the search's (an index that recognises text).
    pub fn candidates(
        &self,
        name: &str,
        criteria: &wedjat_core::SearchCriteria,
        options: &wedjat_core::SearchOptions,
    ) -> Result<(Vec<PathBuf>, Option<wedjat_core::DocumentOptions>), String> {
        let entries = self.registry.resolve(name)?;
        let (paths, problems) = wedjat_index::query::candidates_from(&entries, criteria, options);
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        let mut adjusted = options.clone();
        wedjat_index::query::options_for(&entries, &mut adjusted);
        let documents = (adjusted.documents != options.documents).then_some(adjusted.documents);
        Ok((paths, documents))
    }
}

/// The index being created or edited.
#[derive(Clone)]
struct Editor {
    original: Option<String>,
    name: String,
    dir: String,
    def: IndexDef,
    max_mb: u64,
}

#[derive(Clone, Default)]
struct RefEditor {
    name: String,
    dir: String,
    maps: String,
}

#[derive(Clone, Default)]
struct GroupEditor {
    original: Option<String>,
    name: String,
    members: Vec<String>,
}

/// State of the Indexes window.
#[derive(Default)]
pub struct ManagerUi {
    pub open: bool,
    editor: Option<Editor>,
    reference: Option<RefEditor>,
    group: Option<GroupEditor>,
    confirm_delete: Option<String>,
    error: Option<String>,
}

fn when(t: Option<std::time::SystemTime>) -> String {
    t.map(|t| wedjat_report::format_time(Some(t)))
        .unwrap_or_else(|| "never".into())
}

pub fn manager_window(ctx: &egui::Context, m: &mut ManagerUi, svc: &mut IndexService) {
    if !m.open {
        return;
    }
    let mut open = true;
    egui::Window::new("Indexes")
        .default_width(720.0)
        .default_height(440.0)
        .open(&mut open)
        .show(ctx, |ui| manager_body(ui, m, svc));
    m.open = open;
    editor_window(ctx, m, svc);
    reference_window(ctx, m, svc);
    group_window(ctx, m, svc);
}

fn manager_body(ui: &mut Ui, m: &mut ManagerUi, svc: &mut IndexService) {
    ui.horizontal(|ui| {
        if ui
            .add(crate::theme::primary_button("＋ New index"))
            .clicked()
        {
            m.editor = Some(Editor {
                original: None,
                name: String::new(),
                dir: String::new(),
                def: IndexDef::default(),
                max_mb: 100,
            });
        }
        if ui
            .button("Add reference…")
            .on_hover_text("Use an index kept on another computer or drive")
            .clicked()
        {
            m.reference = Some(RefEditor::default());
        }
        if ui.button("New group…").clicked() {
            m.group = Some(GroupEditor::default());
        }
        if ui.button("⟳ Refresh").clicked() {
            svc.refresh_all();
        }
    });
    if let Some(e) = &m.error {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    ui.separator();
    if svc.registry.indexes.is_empty() {
        ui.label(
            RichText::new(
                "No indexes yet. An index makes searches of the same folders much faster.",
            )
            .weak(),
        );
    }
    let entries = svc.registry.indexes.clone();
    egui::ScrollArea::vertical()
        .auto_shrink([false, true])
        .max_height(300.0)
        .show(ui, |ui| {
            egui::Grid::new("index_list")
                .num_columns(6)
                .striped(true)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    for h in ["Name", "Items", "Size", "Updated", "State", ""] {
                        ui.label(RichText::new(h).small().strong());
                    }
                    ui.end_row();
                    for e in &entries {
                        let info = svc.info.get(&e.name).cloned();
                        ui.label(RichText::new(&e.name).strong())
                            .on_hover_text(e.dir.display().to_string());
                        ui.label(
                            info.as_ref()
                                .map(|i| i.items.to_string())
                                .unwrap_or_default(),
                        );
                        ui.label(
                            info.as_ref()
                                .map(|i| format::size(i.size))
                                .unwrap_or_default(),
                        );
                        ui.label(
                            info.as_ref()
                                .map(|i| when(i.status.last_update))
                                .unwrap_or_default(),
                        );
                        if let Some(p) = svc.progress(&e.name) {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                let text = match p.phase {
                                    "reading" if p.total > 0 => {
                                        format!("reading {} / {}", p.done, p.total)
                                    }
                                    "" => "updating".into(),
                                    other => other.to_string(),
                                };
                                ui.label(text);
                            });
                        } else if let Some(err) = info.as_ref().and_then(|i| i.error.clone()) {
                            ui.colored_label(ui.visuals().error_fg_color, "unavailable")
                                .on_hover_text(err);
                        } else {
                            let mut tags = Vec::new();
                            if e.reference {
                                tags.push("reference".to_string());
                            }
                            if let Some(d) = info.as_ref().and_then(|i| i.def.as_ref()) {
                                if d.watch {
                                    tags.push("watching".into());
                                }
                                if d.schedule_minutes > 0 {
                                    tags.push(format!("every {} min", d.schedule_minutes));
                                }
                                if !d.content {
                                    tags.push("names only".into());
                                }
                            }
                            if info.as_ref().is_some_and(|i| i.status.errors > 0) {
                                tags.push(format!(
                                    "{} problem(s)",
                                    info.as_ref().map_or(0, |i| i.status.errors)
                                ));
                            }
                            let label = ui.label(if tags.is_empty() {
                                "ready".to_string()
                            } else {
                                tags.join(" · ")
                            });
                            if let Some(err) =
                                info.as_ref().and_then(|i| i.status.last_error.clone())
                            {
                                label.on_hover_text(err);
                            }
                        }
                        ui.horizontal(|ui| {
                            let running = svc.is_running(&e.name);
                            if running {
                                if ui.small_button("Stop").clicked() {
                                    svc.stop(&e.name);
                                }
                            } else if !e.reference {
                                if ui.small_button("Update").clicked() {
                                    svc.start_update(&e.name, UpdateMode::Incremental);
                                }
                                if ui.small_button("Rebuild").clicked() {
                                    svc.start_update(&e.name, UpdateMode::Rebuild);
                                }
                                if ui.small_button("Edit").clicked()
                                    && let Some(def) = info.as_ref().and_then(|i| i.def.clone())
                                {
                                    m.editor = Some(Editor {
                                        original: Some(e.name.clone()),
                                        name: e.name.clone(),
                                        dir: e.dir.display().to_string(),
                                        max_mb: def.max_file_bytes / (1024 * 1024),
                                        def,
                                    });
                                }
                            }
                            if !running {
                                if ui
                                    .small_button("Forget")
                                    .on_hover_text("Remove from the list; keep the index files")
                                    .clicked()
                                {
                                    svc.registry.remove(&e.name);
                                    svc.save();
                                    svc.info.remove(&e.name);
                                }
                                if !e.reference
                                    && ui
                                        .small_button("Delete")
                                        .on_hover_text("Delete the index files")
                                        .clicked()
                                {
                                    m.confirm_delete = Some(e.name.clone());
                                }
                            }
                        });
                        ui.end_row();
                    }
                });
        });
    if !svc.registry.groups.is_empty() {
        ui.separator();
        ui.label(RichText::new("Groups").small().strong());
        let groups = svc.registry.groups.clone();
        for g in groups {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&g.name).strong());
                ui.label(g.members.join(", "));
                if ui.small_button("Edit").clicked() {
                    m.group = Some(GroupEditor {
                        original: Some(g.name.clone()),
                        name: g.name.clone(),
                        members: g.members.clone(),
                    });
                }
                if ui.small_button("Remove").clicked() {
                    svc.registry.groups.retain(|x| x.name != g.name);
                    svc.save();
                }
            });
        }
    }
    if let Some(name) = m.confirm_delete.clone() {
        ui.separator();
        ui.horizontal(|ui| {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("Delete the index '{name}' and its files?"),
            );
            if ui.button("Delete").clicked() {
                if let Some(e) = svc.registry.find(&name).cloned() {
                    match wedjat_index::delete_index_files(&e.dir) {
                        Ok(()) => {
                            svc.registry.remove(&name);
                            svc.save();
                            svc.info.remove(&name);
                        }
                        Err(err) => m.error = Some(err),
                    }
                }
                m.confirm_delete = None;
            }
            if ui.button("Cancel").clicked() {
                m.confirm_delete = None;
            }
        });
    }
    if !svc.log.is_empty() {
        ui.separator();
        ui.label(RichText::new("Recent activity").small().strong());
        for line in svc.log.iter().rev().take(5) {
            ui.label(RichText::new(line).small());
        }
    }
}

fn editor_window(ctx: &egui::Context, m: &mut ManagerUi, svc: &mut IndexService) {
    let Some(mut ed) = m.editor.take() else {
        return;
    };
    let mut open = true;
    let mut save = false;
    let mut cancel = false;
    let title = if ed.original.is_some() {
        "Edit index"
    } else {
        "New index"
    };
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .show(ctx, |ui| {
            egui::Grid::new("index_editor").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Name");
                ui.add_enabled(ed.original.is_none(), egui::TextEdit::singleline(&mut ed.name));
                ui.end_row();
                ui.label("Folders");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut ed.def.locations).desired_width(260.0).hint_text("folders separated by ;"));
                    if ui.button("Add…").clicked()
                        && let Some(d) = rfd::FileDialog::new().pick_folder()
                    {
                        let d = d.display().to_string();
                        ed.def.locations = if ed.def.locations.trim().is_empty() {
                            d
                        } else {
                            format!("{};{d}", ed.def.locations.trim_end_matches(';'))
                        };
                    }
                });
                ui.end_row();
                ui.label("File names");
                ui.add(egui::TextEdit::singleline(&mut ed.def.file_names).desired_width(260.0).hint_text("all files, or e.g. *.pdf;*.docx"));
                ui.end_row();
                ui.label("Contents");
                ui.vertical(|ui| {
                    ui.checkbox(&mut ed.def.content, "Index the words in files");
                    ui.add_enabled(
                        ed.def.content,
                        egui::Checkbox::new(&mut ed.def.store_text, "Keep a copy of the text (larger; previews work when files are offline)"),
                    );
                    ui.checkbox(&mut ed.def.include_folders, "Include folders");
                    ui.checkbox(&mut ed.def.containers.archives, "Search inside archives");
                    ui.checkbox(&mut ed.def.containers.mail, "Search inside mail files");
                    ui.checkbox(&mut ed.def.documents.ocr.enabled, "Recognise text in pictures and scanned PDFs (slow)")
                        .on_hover_text("Uses the Tesseract program");
                    if ed.def.documents.ocr.enabled {
                        ui.horizontal(|ui| {
                            ui.label("OCR languages");
                            let mut langs = ed.def.documents.ocr.languages.join("+");
                            if ui
                                .add(egui::TextEdit::singleline(&mut langs).hint_text("e.g. eng+deu").desired_width(120.0))
                                .changed()
                            {
                                ed.def.documents.ocr.languages = langs
                                    .split(['+', ','])
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                                    .collect();
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Larger files by name only:");
                        ui.add(egui::DragValue::new(&mut ed.max_mb).range(1..=100_000).suffix(" MB"));
                    });
                });
                ui.end_row();
                ui.label("Keep up to date");
                ui.vertical(|ui| {
                    ui.checkbox(&mut ed.def.watch, "Watch for changes while Wedjat is open");
                    ui.horizontal(|ui| {
                        ui.label("Update every");
                        ui.add(egui::DragValue::new(&mut ed.def.schedule_minutes).range(0..=10_080));
                        ui.label("minutes (0 = off)");
                    });
                    ui.label(
                        RichText::new("When Wedjat is closed, schedule “wedjat-idx update NAME” with your system's task scheduler.")
                            .small()
                            .weak(),
                    );
                });
                ui.end_row();
                if ed.original.is_none() {
                    ui.label("Stored in");
                    ui.horizontal(|ui| {
                        let hint = Registry::default_index_dir(if ed.name.is_empty() { "NAME" } else { &ed.name })
                            .display()
                            .to_string();
                        ui.add(egui::TextEdit::singleline(&mut ed.dir).desired_width(260.0).hint_text(hint));
                        if ui.button("Browse…").clicked()
                            && let Some(d) = rfd::FileDialog::new().pick_folder()
                        {
                            ed.dir = d.display().to_string();
                        }
                    });
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                let ready = !ed.name.trim().is_empty() && !ed.def.locations.trim().is_empty();
                save = ui.add_enabled(ready, crate::theme::primary_button("Save")).clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
    if save {
        ed.def.name = ed.name.trim().to_string();
        ed.def.max_file_bytes = ed.max_mb * 1024 * 1024;
        let result = match &ed.original {
            Some(name) => svc
                .registry
                .find(name)
                .cloned()
                .ok_or_else(|| "the index is no longer listed".to_string())
                .and_then(|e| {
                    let mut ix = WedjatIndex::open(&e.dir)?;
                    ix.def = ed.def.clone();
                    ix.save_def()?;
                    Ok(e.name)
                }),
            None => {
                let dir = if ed.dir.trim().is_empty() {
                    Registry::default_index_dir(&ed.def.name)
                } else {
                    PathBuf::from(ed.dir.trim())
                };
                let entry = IndexEntry {
                    name: ed.def.name.clone(),
                    dir: dir.clone(),
                    ..IndexEntry::default()
                };
                svc.registry.add(entry).and_then(|()| {
                    WedjatIndex::create(&dir, ed.def.clone())?;
                    Ok(ed.def.name.clone())
                })
            }
        };
        match result {
            Ok(name) => {
                svc.save();
                svc.refresh(&name);
                svc.start_update(&name, UpdateMode::Incremental);
                m.error = None;
            }
            Err(e) => {
                if ed.original.is_none() {
                    svc.registry.remove(&ed.def.name);
                }
                m.error = Some(e);
                m.editor = Some(ed);
            }
        }
    } else if open && !cancel {
        m.editor = Some(ed);
    }
}

fn reference_window(ctx: &egui::Context, m: &mut ManagerUi, svc: &mut IndexService) {
    let Some(mut r) = m.reference.take() else {
        return;
    };
    let mut open = true;
    let mut save = false;
    let mut cancel = false;
    egui::Window::new("Add reference")
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label("An index kept elsewhere (e.g. on a network drive) and updated by another computer.");
            egui::Grid::new("ref_editor").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut r.name);
                ui.end_row();
                ui.label("Index folder");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut r.dir).desired_width(240.0));
                    if ui.button("Browse…").clicked()
                        && let Some(d) = rfd::FileDialog::new().pick_folder()
                    {
                        r.dir = d.display().to_string();
                    }
                });
                ui.end_row();
                ui.label("Path mapping");
                ui.add(
                    egui::TextEdit::multiline(&mut r.maps)
                        .desired_rows(3)
                        .hint_text("one per line:  \\\\server\\share => /mnt/share"),
                );
                ui.end_row();
            });
            ui.horizontal(|ui| {
                save = ui
                    .add_enabled(!r.name.trim().is_empty() && !r.dir.trim().is_empty(), crate::theme::primary_button("Add"))
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
    if save {
        let path_map: Vec<PathMap> = r
            .maps
            .lines()
            .filter_map(|l| l.split_once("=>"))
            .map(|(f, t)| PathMap {
                from: f.trim().to_string(),
                to: t.trim().to_string(),
            })
            .filter(|m| !m.from.is_empty())
            .collect();
        let dir = PathBuf::from(r.dir.trim());
        let result = WedjatIndex::open(&dir).and_then(|_| {
            svc.registry.add(IndexEntry {
                name: r.name.trim().to_string(),
                dir,
                reference: true,
                path_map,
            })
        });
        match result {
            Ok(()) => {
                svc.save();
                svc.refresh(r.name.trim());
                m.error = None;
            }
            Err(e) => {
                m.error = Some(e);
                m.reference = Some(r);
            }
        }
    } else if open && !cancel {
        m.reference = Some(r);
    }
}

fn group_window(ctx: &egui::Context, m: &mut ManagerUi, svc: &mut IndexService) {
    let Some(mut g) = m.group.take() else { return };
    let mut open = true;
    let mut save = false;
    let mut cancel = false;
    egui::Window::new(if g.original.is_some() {
        "Edit group"
    } else {
        "New group"
    })
    .collapsible(false)
    .resizable(false)
    .open(&mut open)
    .show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut g.name);
        });
        ui.label("Indexes searched together:");
        for e in &svc.registry.indexes {
            let mut on = g.members.contains(&e.name);
            if ui.checkbox(&mut on, &e.name).changed() {
                if on {
                    g.members.push(e.name.clone());
                } else {
                    g.members.retain(|n| n != &e.name);
                }
            }
        }
        ui.horizontal(|ui| {
            save = ui
                .add_enabled(
                    !g.name.trim().is_empty() && !g.members.is_empty(),
                    crate::theme::primary_button("Save"),
                )
                .clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if save {
        let name = g.name.trim().to_string();
        if svc.registry.find(&name).is_some() {
            m.error = Some(format!("the name '{name}' is used by an index"));
            m.group = Some(g);
            return;
        }
        if let Some(orig) = &g.original {
            svc.registry.groups.retain(|x| &x.name != orig);
        }
        svc.registry
            .groups
            .retain(|x| !x.name.eq_ignore_ascii_case(&name));
        svc.registry.groups.push(Group {
            name,
            members: g.members.clone(),
        });
        svc.save();
    } else if open && !cancel {
        m.group = Some(g);
    }
}

/// State of the index search window.
#[derive(Default)]
pub struct QuickUi {
    pub open: bool,
    pub index: String,
    text: String,
    searched: String,
    searched_index: String,
    hits: Vec<(String, QuickHit)>,
    error: Option<String>,
}

/// What the user asked for in the index search window.
pub enum QuickAction {
    /// Run a full search for the text with this index, in a new tab.
    FullSearch { text: String, index: String },
}

pub fn quick_window(
    ctx: &egui::Context,
    q: &mut QuickUi,
    svc: &IndexService,
) -> Option<QuickAction> {
    if !q.open {
        return None;
    }
    let mut action = None;
    let mut open = true;
    egui::Window::new("Index search")
        .default_width(620.0)
        .default_height(460.0)
        .open(&mut open)
        .show(ctx, |ui| {
            let choices = svc.choices();
            if q.index.is_empty() {
                q.index = choices.first().cloned().unwrap_or_default();
            }
            if choices.is_empty() {
                ui.label(RichText::new("Create an index first (Tools → Indexes…).").weak());
                return;
            }
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("quick_index")
                    .selected_text(&q.index)
                    .show_ui(ui, |ui| {
                        for c in &choices {
                            ui.selectable_value(&mut q.index, c.clone(), c);
                        }
                    });
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut q.text)
                        .hint_text("Type to search names and contents")
                        .desired_width(f32::INFINITY),
                );
                if q.searched.is_empty() && q.text.is_empty() {
                    resp.request_focus();
                }
            });
            if q.text != q.searched || q.index != q.searched_index {
                q.searched = q.text.clone();
                q.searched_index = q.index.clone();
                q.hits.clear();
                q.error = None;
                match svc.registry.resolve(&q.index) {
                    Ok(entries) => {
                        for e in entries {
                            match WedjatIndex::open(&e.dir)
                                .and_then(|ix| ix.quick_search(&q.text, 200))
                            {
                                Ok(hits) => q.hits.extend(hits.into_iter().map(|h| {
                                    let shown =
                                        PathMap::apply(&e.path_map, &h.path).display().to_string();
                                    (shown, h)
                                })),
                                Err(err) => q.error = Some(err),
                            }
                        }
                        q.hits.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
                    }
                    Err(err) => q.error = Some(err),
                }
            }
            if let Some(e) = &q.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} result(s), best first", q.hits.len()))
                        .small()
                        .weak(),
                );
                if !q.text.trim().is_empty()
                    && ui
                        .small_button("Full search in a new tab")
                        .on_hover_text("Exact results with matching lines (uses the same index)")
                        .clicked()
                {
                    action = Some(QuickAction::FullSearch {
                        text: q.text.clone(),
                        index: q.index.clone(),
                    });
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (shown, h) in &q.hits {
                        let path = PathBuf::from(shown);
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let resp = ui
                            .horizontal(|ui| {
                                ui.label(crate::theme::file_icon(&name, h.is_dir));
                                ui.label(RichText::new(&name).strong());
                                ui.label(
                                    RichText::new(
                                        path.parent()
                                            .map(|p| p.display().to_string())
                                            .unwrap_or_default(),
                                    )
                                    .small()
                                    .weak(),
                                );
                            })
                            .response
                            .interact(egui::Sense::click());
                        if let Some((frag, ranges)) = &h.snippet
                            && !frag.is_empty()
                        {
                            let mut job = egui::text::LayoutJob::default();
                            let mut pos = 0;
                            for r in ranges {
                                if r.start >= pos
                                    && r.end <= frag.len()
                                    && frag.is_char_boundary(r.start)
                                    && frag.is_char_boundary(r.end)
                                {
                                    job.append(
                                        &frag[pos..r.start],
                                        0.0,
                                        egui::TextFormat::simple(
                                            crate::widgets::mono(),
                                            ui.visuals().weak_text_color(),
                                        ),
                                    );
                                    job.append(
                                        &frag[r.start..r.end],
                                        0.0,
                                        egui::TextFormat {
                                            font_id: crate::widgets::mono(),
                                            color: egui::Color32::BLACK,
                                            background: crate::widgets::PRIMARY,
                                            ..Default::default()
                                        },
                                    );
                                    pos = r.end;
                                }
                            }
                            job.append(
                                &frag[pos..],
                                0.0,
                                egui::TextFormat::simple(
                                    crate::widgets::mono(),
                                    ui.visuals().weak_text_color(),
                                ),
                            );
                            ui.label(job);
                        }
                        if resp.double_clicked() {
                            let _ = platform::open(&path);
                        }
                        resp.context_menu(|ui| {
                            if ui.button("Open").clicked() {
                                let _ = platform::open(&path);
                                ui.close();
                            }
                            if ui.button("Show in folder").clicked() {
                                let _ = platform::reveal(&path);
                                ui.close();
                            }
                        });
                        ui.add_space(2.0);
                    }
                });
        });
    q.open = open;
    action
}
