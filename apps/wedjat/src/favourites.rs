// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Favourite searches: named criteria with a description and tags, filtered as you type.

use crate::form::CriteriaForm;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Favourite {
    pub name: String,
    pub description: String,
    pub tags: Vec<String>,
    pub form: CriteriaForm,
}

impl Favourite {
    /// Whether every word of `filter` occurs in the name, description or tags, and the
    /// favourite carries `tag` (when given).
    pub fn matches(&self, filter: &str, tag: Option<&str>) -> bool {
        if let Some(t) = tag
            && !self.tags.iter().any(|x| x.eq_ignore_ascii_case(t))
        {
            return false;
        }
        let hay = format!(
            "{} {} {}",
            self.name.to_lowercase(),
            self.description.to_lowercase(),
            self.tags.join(" ").to_lowercase()
        );
        filter
            .split_whitespace()
            .all(|w| hay.contains(&w.to_lowercase()))
    }
}

/// Splits a comma-separated tag list, dropping blanks and duplicates.
pub fn parse_tags(text: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for t in text.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        if !tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            tags.push(t.to_string());
        }
    }
    tags
}

/// The favourite being added or edited.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    /// Index of the favourite being edited, or `None` for a new one.
    pub index: Option<usize>,
    pub name: String,
    pub description: String,
    pub tags: String,
    pub form: CriteriaForm,
}

/// State of the favourites window.
#[derive(Debug, Default)]
pub struct FavouritesUi {
    pub open: bool,
    pub filter: String,
    pub tag: Option<String>,
    pub draft: Option<Draft>,
}

/// What the user asked for in the favourites window.
pub enum FavAction {
    Load(CriteriaForm),
    Run(CriteriaForm),
}

/// Draws the favourites window and the add/edit dialog.
pub fn window(
    ctx: &egui::Context,
    state: &mut FavouritesUi,
    list: &mut Vec<Favourite>,
) -> Option<FavAction> {
    let mut action = None;
    if state.open {
        let mut open = true;
        let mut remove: Option<usize> = None;
        let mut edit: Option<usize> = None;
        egui::Window::new("Favourites")
            .open(&mut open)
            .default_width(520.0)
            .default_height(420.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.filter)
                            .hint_text("Filter by name, description or tag")
                            .desired_width(f32::INFINITY),
                    );
                });
                let mut tags: Vec<String> = list.iter().flat_map(|f| f.tags.clone()).collect();
                tags.sort_by_key(|t| t.to_lowercase());
                tags.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
                if !tags.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        if ui.selectable_label(state.tag.is_none(), "All").clicked() {
                            state.tag = None;
                        }
                        for t in &tags {
                            let on = state
                                .tag
                                .as_deref()
                                .is_some_and(|x| x.eq_ignore_ascii_case(t));
                            if ui.selectable_label(on, format!("# {t}")).clicked() {
                                state.tag = if on { None } else { Some(t.clone()) };
                            }
                        }
                    });
                }
                ui.separator();
                if list.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "No favourites yet. Use ★ next to the search bar to add one.",
                        )
                        .weak(),
                    );
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (i, fav) in list.iter().enumerate() {
                            if !fav.matches(&state.filter, state.tag.as_deref()) {
                                continue;
                            }
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(&fav.name).strong());
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button("🗑")
                                                .on_hover_text("Delete")
                                                .clicked()
                                            {
                                                remove = Some(i);
                                            }
                                            if ui.small_button("✏").on_hover_text("Edit").clicked()
                                            {
                                                edit = Some(i);
                                            }
                                            if ui
                                                .small_button("Load")
                                                .on_hover_text("Put into the search bar")
                                                .clicked()
                                            {
                                                action = Some(FavAction::Load(fav.form.clone()));
                                            }
                                            if ui.small_button("▶ Run").clicked() {
                                                action = Some(FavAction::Run(fav.form.clone()));
                                            }
                                        },
                                    );
                                });
                                if !fav.description.is_empty() {
                                    ui.label(&fav.description);
                                }
                                let mut summary = Vec::new();
                                if !fav.form.name.is_empty() {
                                    summary.push(format!("name: {}", fav.form.name));
                                }
                                if !fav.form.text.is_empty() {
                                    summary.push(format!("text: {}", fav.form.text));
                                }
                                summary.push(format!("in: {}", fav.form.locations));
                                ui.label(egui::RichText::new(summary.join("  ·  ")).small().weak());
                                if !fav.tags.is_empty() {
                                    ui.label(
                                        egui::RichText::new(
                                            fav.tags
                                                .iter()
                                                .map(|t| format!("#{t}"))
                                                .collect::<Vec<_>>()
                                                .join(" "),
                                        )
                                        .small(),
                                    );
                                }
                            });
                        }
                    });
            });
        if let Some(i) = remove {
            list.remove(i);
        }
        if let Some(i) = edit
            && let Some(f) = list.get(i)
        {
            state.draft = Some(Draft {
                index: Some(i),
                name: f.name.clone(),
                description: f.description.clone(),
                tags: f.tags.join(", "),
                form: f.form.clone(),
            });
        }
        state.open = open;
    }
    if let Some(mut draft) = state.draft.take() {
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        let title = if draft.index.is_some() {
            "Edit favourite"
        } else {
            "Add to favourites"
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                egui::Grid::new("fav_draft").num_columns(2).show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut draft.name);
                    ui.end_row();
                    ui.label("Description");
                    ui.text_edit_multiline(&mut draft.description);
                    ui.end_row();
                    ui.label("Tags");
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.tags).hint_text("comma-separated"),
                    );
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    save = ui
                        .add_enabled(!draft.name.trim().is_empty(), egui::Button::new("Save"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if save {
            let fav = Favourite {
                name: draft.name.trim().to_string(),
                description: draft.description.trim().to_string(),
                tags: parse_tags(&draft.tags),
                form: draft.form.clone(),
            };
            match draft.index {
                Some(i) if i < list.len() => list[i] = fav,
                _ => list.push(fav),
            }
        } else if open && !cancel {
            state.draft = Some(draft);
        }
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtering_and_tags() {
        let f = Favourite {
            name: "Invoices".into(),
            description: "Paid invoices from last year".into(),
            tags: parse_tags("finance, Finance, , work"),
            form: CriteriaForm::default(),
        };
        assert_eq!(f.tags, vec!["finance", "work"]);
        assert!(f.matches("paid inv", None));
        assert!(f.matches("", Some("WORK")));
        assert!(!f.matches("unpaid", None));
        assert!(!f.matches("", Some("home")));
    }
}
