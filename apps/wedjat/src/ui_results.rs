// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The results table.

use crate::app::WedjatApp;
use crate::columns::Column;
use crate::platform;
use crate::tab::DetailTab;
use egui::{Align, Layout, RichText, Sense, TextEdit, Ui};
use egui_extras::{Column as TableColumn, TableBuilder};

enum Action {
    Click {
        pos: usize,
        toggle: bool,
        range: bool,
    },
    Open(usize),
    Reveal(usize),
    SaveCopy(usize),
    Edit(usize),
    CopyPaths,
    CopyNames,
    ShowInViewer(usize),
    Sort(Column),
    Filter(Column, String),
}

fn width(col: Column) -> f32 {
    match col {
        Column::Name => 240.0,
        Column::Folder => 260.0,
        Column::Size => 80.0,
        Column::Kind => 90.0,
        Column::Modified | Column::Created | Column::Accessed => 128.0,
        Column::Matches => 76.0,
    }
}

pub fn show(app: &mut WedjatApp, ui: &mut Ui) {
    let mut actions: Vec<Action> = Vec::new();
    {
        let tab = &mut app.tabs[app.active];
        ui.horizontal(|ui| {
            ui.toggle_value(&mut tab.show_filters, "Filter columns")
                .on_hover_text("Filter the results as you type, per column");
            if tab.view.len() != tab.results.len() || tab.filter_text.iter().any(|t| !t.is_empty())
            {
                ui.label(
                    RichText::new(format!("{} of {} shown", tab.view.len(), tab.results.len()))
                        .weak(),
                );
            }
        });
    }
    let tab = &app.tabs[app.active];
    if tab.results.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            ui.label(
                RichText::new("👁")
                    .size(56.0)
                    .color(crate::theme::accent().color()),
            );
            ui.add_space(6.0);
            let (title, hint) = if tab.is_running() {
                ("Searching…", "Results appear here as they are found.")
            } else if tab.stats.is_some() {
                (
                    "Nothing found",
                    "Try a broader name, other words, or another folder.",
                )
            } else {
                (
                    "Find files by name and by what is inside them",
                    "Type a name pattern, some text, or both — then press Search.",
                )
            };
            ui.label(RichText::new(title).heading());
            ui.label(RichText::new(hint).weak());
        });
        return;
    }

    let modifiers = ui.input(|i| i.modifiers);
    let header_height = if tab.show_filters { 48.0 } else { 22.0 };
    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 10.0;
    egui::ScrollArea::horizontal()
        .id_salt("results-h")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            table(ui, tab, header_height, row_height, modifiers, &mut actions)
        });
    apply(app, ui, actions);
}

fn table(
    ui: &mut Ui,
    tab: &crate::tab::SearchTab,
    header_height: f32,
    row_height: f32,
    modifiers: egui::Modifiers,
    actions: &mut Vec<Action>,
) {
    let mut builder = TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .min_scrolled_height(0.0);
    for col in Column::ALL {
        builder = builder.column(TableColumn::initial(width(col)).at_least(40.0).clip(true));
    }
    builder
        .header(header_height, |mut header| {
            for col in Column::ALL {
                header.col(|ui| {
                    ui.vertical(|ui| {
                        let arrow = match tab.sort {
                            Some((c, true)) if c == col => " ▲",
                            Some((c, false)) if c == col => " ▼",
                            _ => "",
                        };
                        let title = RichText::new(format!("{}{arrow}", col.title().to_uppercase()))
                            .small()
                            .strong()
                            .weak();
                        if ui.add(egui::Button::new(title).frame(false)).clicked() {
                            actions.push(Action::Sort(col));
                        }
                        if tab.show_filters {
                            let i = col.index();
                            let mut text = tab.filter_text[i].clone();
                            let mut edit = TextEdit::singleline(&mut text)
                                .hint_text("filter")
                                .desired_width(f32::INFINITY);
                            if tab.filter_errors[i].is_some() {
                                edit = edit.text_color(ui.visuals().error_fg_color);
                            }
                            let resp = ui.add(edit);
                            if let Some(e) = &tab.filter_errors[i] {
                                resp.clone().on_hover_text(e);
                            }
                            if resp.changed() {
                                actions.push(Action::Filter(col, text));
                            }
                        }
                    });
                });
            }
        })
        .body(|body| {
            body.rows(row_height, tab.view.len(), |mut row| {
                let pos = row.index();
                let idx = tab.view[pos];
                let hit = &tab.results[idx];
                row.set_selected(tab.selection.contains(&idx));
                for col in Column::ALL {
                    row.col(|ui| match col {
                        Column::Name => {
                            let icon = crate::theme::file_icon(&hit.name, hit.is_dir);
                            ui.add(
                                egui::Label::new(format!("{icon}  {}", hit.name))
                                    .selectable(false)
                                    .truncate(),
                            );
                        }
                        Column::Folder => {
                            let shown = tab.display_folder(hit);
                            ui.add(
                                egui::Label::new(RichText::new(shown).weak())
                                    .selectable(false)
                                    .truncate(),
                            )
                            .on_hover_text(hit.folder.display().to_string());
                        }
                        Column::Matches => {
                            if hit.hit_count > 0 {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    crate::theme::badge(ui, &hit.hit_count.to_string());
                                });
                            }
                        }
                        Column::Size => {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(col.text(hit)).weak())
                                        .selectable(false),
                                );
                            });
                        }
                        _ => {
                            ui.add(
                                egui::Label::new(RichText::new(col.text(hit)).weak())
                                    .selectable(false)
                                    .truncate(),
                            );
                        }
                    });
                }
                let resp = row.response();
                if resp.clicked() {
                    actions.push(Action::Click {
                        pos,
                        toggle: modifiers.command,
                        range: modifiers.shift,
                    });
                }
                if resp.double_clicked() {
                    actions.push(Action::Open(idx));
                }
                if resp.secondary_clicked() && !tab.selection.contains(&idx) {
                    actions.push(Action::Click {
                        pos,
                        toggle: false,
                        range: false,
                    });
                }
                resp.context_menu(|ui| {
                    if ui.button("Open").clicked() {
                        actions.push(Action::Open(idx));
                        ui.close();
                    }
                    if !hit.is_dir && ui.button("Open in editor").clicked() {
                        actions.push(Action::Edit(idx));
                        ui.close();
                    }
                    let reveal = if hit.source.is_some() {
                        "Show archive in folder"
                    } else {
                        "Show in folder"
                    };
                    if ui.button(reveal).clicked() {
                        actions.push(Action::Reveal(idx));
                        ui.close();
                    }
                    if hit.source.is_some()
                        && !hit.is_dir
                        && ui.button("Save a copy to Downloads").clicked()
                    {
                        actions.push(Action::SaveCopy(idx));
                        ui.close();
                    }
                    if !hit.is_dir && ui.button("View in Wedjat").clicked() {
                        actions.push(Action::ShowInViewer(pos));
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Copy path").clicked() {
                        actions.push(Action::CopyPaths);
                        ui.close();
                    }
                    if ui.button("Copy name").clicked() {
                        actions.push(Action::CopyNames);
                        ui.close();
                    }
                });
            });
        });
}

fn apply(app: &mut WedjatApp, ui: &Ui, actions: Vec<Action>) {
    let ctx = ui.ctx().clone();
    for action in actions {
        match action {
            Action::Click { pos, toggle, range } => app.tab().click_row(pos, toggle, range),
            Action::Open(idx) => {
                let tab = app.tab();
                let Some(hit) = tab.results.get(idx) else {
                    continue;
                };
                let result = match &hit.source {
                    Some(_) if hit.is_dir => Err("folders inside archives cannot be opened".into()),
                    Some(src) => wedjat_core::extract_virtual_temp(src, &tab.containers)
                        .and_then(|p| platform::open(&p)),
                    None => platform::open(&hit.path),
                };
                if let Err(e) = result {
                    app.notice = Some(e);
                }
            }
            Action::Reveal(idx) => {
                let Some(hit) = app.tab().results.get(idx) else {
                    continue;
                };
                let target = hit
                    .source
                    .as_ref()
                    .map_or(&hit.path, |s| &s.container)
                    .clone();
                if let Err(e) = platform::reveal(&target) {
                    app.notice = Some(e);
                }
            }
            Action::Edit(idx) => {
                let line = app
                    .tab()
                    .results
                    .get(idx)
                    .and_then(|h| h.lines.first())
                    .map_or(1, |l| l.number);
                app.edit_result(idx, line);
            }
            Action::SaveCopy(idx) => {
                let tab = app.tab();
                let Some(src) = tab.results.get(idx).and_then(|h| h.source.clone()) else {
                    continue;
                };
                let folder = dirs::download_dir()
                    .or_else(dirs::home_dir)
                    .unwrap_or_else(std::env::temp_dir);
                app.notice = Some(
                    match wedjat_core::save_virtual(&src, &tab.containers, &folder) {
                        Ok(p) => format!("Saved {}", p.display()),
                        Err(e) => e,
                    },
                );
            }
            Action::CopyPaths => app.copy_selected(&ctx, false),
            Action::CopyNames => app.copy_selected(&ctx, true),
            Action::ShowInViewer(pos) => {
                let tab = app.tab();
                tab.detail = DetailTab::Viewer;
                tab.click_row(pos, false, false);
            }
            Action::Sort(col) => app.tab().toggle_sort(col),
            Action::Filter(col, text) => app.tab().set_filter(col, text),
        }
    }
}
