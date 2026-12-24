// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The results table.

use crate::app::{Handover, WedjatApp};
use crate::columns::Column;
use crate::platform;
use crate::tab::DetailTab;
use egui::{Align, Layout, RichText, Sense, Ui};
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
    HandOver(Handover),
    CopyFiles,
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
        Column::NameLength | Column::PathLength => 90.0,
        Column::Depth => 60.0,
        Column::Owner | Column::LastAuthor => 140.0,
        Column::ProductVersion | Column::FileVersion => 110.0,
    }
}

pub fn show(app: &mut WedjatApp, ui: &mut Ui) {
    let mut actions: Vec<Action> = Vec::new();
    {
        let tab = &mut app.tabs[app.active];
        ui.horizontal(|ui| {
            let filters = egui::Button::new("Filter columns").selected(tab.show_filters);
            if ui
                .add(filters)
                .on_hover_text("Filter the results as you type, per column")
                .clicked()
            {
                tab.show_filters = !tab.show_filters;
            }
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
            let ink = crate::theme::accent_ink(ui);
            crate::icon::eye(ui, 64.0, ink);
            ui.add_space(10.0);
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

    let mut columns = app.settings.columns.clone();
    let modifiers = ui.input(|i| i.modifiers);
    // The title, and with filters a field below it.
    let header_height = if tab.show_filters {
        2.0 * crate::theme::CONTROL + 6.0
    } else {
        22.0
    };
    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 10.0;
    egui::ScrollArea::horizontal()
        .id_salt("results-h")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut layout = Layouts {
                columns: &mut columns,
                header: header_height,
                row: row_height,
            };
            table(ui, tab, &mut layout, modifiers, &mut actions)
        });
    app.settings.columns = columns;
    apply(app, ui, actions);
}

/// The table's columns, and the heights of its rows.
struct Layouts<'a> {
    columns: &'a mut Vec<Column>,
    header: f32,
    row: f32,
}

fn table(
    ui: &mut Ui,
    tab: &crate::tab::SearchTab,
    layout: &mut Layouts<'_>,
    modifiers: egui::Modifiers,
    actions: &mut Vec<Action>,
) {
    let shown = layout.columns.clone();
    let mut builder = TableBuilder::new(ui)
        // Other columns have other widths.
        .id_salt(shown.iter().map(|c| c.index()).collect::<Vec<_>>())
        .striped(true)
        .resizable(true)
        .sense(if crate::native::DRAG {
            Sense::click_and_drag()
        } else {
            Sense::click()
        })
        .cell_layout(Layout::left_to_right(Align::Center))
        .min_scrolled_height(0.0);
    for &col in &shown {
        builder = builder.column(TableColumn::initial(width(col)).at_least(40.0).clip(true));
    }
    builder
        .header(layout.header, |mut header| {
            for &col in &shown {
                header.col(|ui| {
                    ui.vertical(|ui| {
                        let arrow = match tab.sort {
                            Some((c, true)) if c == col => " ⏶",
                            Some((c, false)) if c == col => " ⏷",
                            _ => "",
                        };
                        let title = RichText::new(format!("{}{arrow}", col.title().to_uppercase()))
                            .small()
                            .strong()
                            .weak();
                        let head = ui
                            .add(egui::Button::new(title).frame(false))
                            .on_hover_text("Click to sort, right-click to choose columns");
                        if head.clicked() {
                            actions.push(Action::Sort(col));
                        }
                        egui::Popup::context_menu(&head)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| crate::app::column_choice(ui, layout.columns));
                        if tab.show_filters {
                            let i = col.index();
                            let mut text = tab.filter_text[i].clone();
                            let mut edit = crate::widgets::field(&mut text)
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
            body.rows(layout.row, tab.view.len(), |mut row| {
                let pos = row.index();
                let idx = tab.view[pos];
                let hit = &tab.results[idx];
                row.set_selected(tab.selection.contains(&idx));
                for &col in &shown {
                    row.col(|ui| match col {
                        Column::Name => {
                            crate::theme::icon(ui, crate::theme::file_icon(&hit.name, hit.is_dir));
                            ui.add(
                                egui::Label::new(hit.name.as_str())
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
                                    egui::Label::new(
                                        RichText::new(col.text(hit, tab.details(idx))).weak(),
                                    )
                                    .selectable(false),
                                );
                            });
                        }
                        _ => {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(col.text(hit, tab.details(idx))).weak(),
                                )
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
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if !tab.selection.contains(&idx) {
                        actions.push(Action::Click {
                            pos,
                            toggle: false,
                            range: false,
                        });
                    }
                    actions.push(Action::HandOver(Handover::Drag));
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
                    if ui
                        .button("Copy")
                        .on_hover_text("Copies the files, for pasting in a file manager")
                        .clicked()
                    {
                        actions.push(Action::CopyFiles);
                        ui.close();
                    }
                    if ui.button("Copy path").clicked() {
                        actions.push(Action::CopyPaths);
                        ui.close();
                    }
                    if ui.button("Copy name").clicked() {
                        actions.push(Action::CopyNames);
                        ui.close();
                    }
                    if crate::native::MENU && hit.source.is_none() {
                        ui.separator();
                        if ui
                            .button("Explorer menu…")
                            .on_hover_text("Open with, Send to, Properties and more")
                            .clicked()
                        {
                            actions.push(Action::HandOver(Handover::Menu));
                            ui.close();
                        }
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
            Action::Open(idx) => app.open_result(idx),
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
                    .filter(|h| !h.has_places())
                    .and_then(|h| h.lines.first())
                    .map_or(1, |l| l.number);
                app.edit_result(idx, line);
            }
            Action::SaveCopy(idx) => app.save_result(idx),
            Action::CopyFiles => app.copy_files(),
            Action::HandOver(what) => app.hand_over(what),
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
