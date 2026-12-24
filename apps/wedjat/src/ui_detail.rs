// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The detail pane: Overview, Matches and Viewer.

use crate::app::WedjatApp;
use crate::format;
use crate::settings::Look;
use crate::tab::{DetailTab, SearchTab};
use crate::widgets::{self, Paint, highlighted};
use egui::{RichText, ScrollArea, Sense, Ui};
use std::collections::HashMap;
use wedjat_core::MessageLevel;

/// Most files listed at once in the Matches tab.
const MAX_FILES_IN_MATCHES: usize = 200;

pub fn show(app: &mut WedjatApp, ui: &mut Ui) {
    let look = app.settings.look();
    let tab = app.tab();
    let before = tab.detail;
    let title = match tab.selection.len() {
        0 => String::new(),
        1 => tab.focused().map(|h| h.name.clone()).unwrap_or_default(),
        n => format!("{n} items selected"),
    };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).heading());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(egui::Button::new("✖").frame(false))
                .on_hover_text("Close (clears the selection)")
                .clicked()
            {
                tab.selection.clear();
            }
        });
    });
    ui.horizontal(|ui| {
        ui.selectable_value(&mut tab.detail, DetailTab::Matches, "Matches");
        ui.selectable_value(&mut tab.detail, DetailTab::Viewer, "Viewer");
        if tab.focused().is_some_and(crate::pages::Pages::can_show) {
            ui.selectable_value(&mut tab.detail, DetailTab::Pages, "Pages");
        } else if tab.detail == DetailTab::Pages {
            tab.detail = DetailTab::Matches;
        }
        ui.selectable_value(&mut tab.detail, DetailTab::Gallery, "Gallery");
        ui.selectable_value(&mut tab.detail, DetailTab::Overview, "Overview");
    });
    if tab.detail != before {
        tab.sync_viewer();
    }
    ui.separator();
    let action = match tab.detail {
        DetailTab::Overview => {
            overview(tab, ui);
            None
        }
        DetailTab::Matches => matches(tab, ui, look),
        DetailTab::Viewer => viewer(tab, ui, look),
        DetailTab::Pages => {
            if let Some(p) = &mut tab.pages {
                p.show(ui);
            }
            None
        }
        DetailTab::Gallery => {
            gallery(tab, ui);
            None
        }
    };
    match action {
        Some(DetailAction::NewSearch(text)) => app.new_search_for(text),
        Some(DetailAction::Edit(idx, line)) => app.edit_result(idx, line),
        None => {}
    }
}

fn overview(tab: &SearchTab, ui: &mut Ui) {
    let Some(s) = tab.current_stats() else {
        ui.label(RichText::new("No search has run in this tab yet.").weak());
        return;
    };
    let state = if tab.is_running() {
        "Running"
    } else if s.cancelled {
        "Stopped"
    } else {
        "Finished"
    };
    egui::Grid::new("overview")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            let mut row = |k: &str, v: String| {
                ui.label(k);
                ui.label(v);
                ui.end_row();
            };
            row(
                "Status",
                format!("{state} after {}", format::duration(s.elapsed)),
            );
            row(
                "Found",
                format!("{} item(s), {}", s.found_files, format::size(s.found_bytes)),
            );
            row("Matches", s.hits.to_string());
            row(
                "Contents searched",
                format!(
                    "{} file(s), {}",
                    s.searched_files,
                    format::size(s.searched_bytes)
                ),
            );
            row(
                "Checked",
                format!(
                    "{} item(s), {}",
                    s.checked_files,
                    format::size(s.checked_bytes)
                ),
            );
            row("Waiting", s.pending.to_string());
            row("Skipped by name", s.excluded_by_name.to_string());
            row(
                "Skipped by date/size/attributes",
                s.excluded_by_filters.to_string(),
            );
            row("Skipped by content", s.excluded_by_content.to_string());
            row("Errors", s.errors.to_string());
        });
    if !tab.messages.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new(format!("Messages ({})", tab.messages.len())).strong());
        ScrollArea::vertical().id_salt("messages").show(ui, |ui| {
            for m in &tab.messages {
                let color = match m.level {
                    MessageLevel::Error => ui.visuals().error_fg_color,
                    MessageLevel::Warning => ui.visuals().warn_fg_color,
                    MessageLevel::Info => ui.visuals().text_color(),
                };
                let text = match &m.path {
                    Some(p) => format!("{}: {}", p.display(), m.text),
                    None => m.text.clone(),
                };
                ui.colored_label(color, text);
            }
        });
    }
}

/// What the user asked for in the detail pane.
enum DetailAction {
    NewSearch(String),
    /// Open result `.0` in the editor at line `.1`.
    Edit(usize, u64),
}

fn matches(tab: &mut SearchTab, ui: &mut Ui, look: Look) -> Option<DetailAction> {
    if tab.form.text.trim().is_empty() {
        ui.label(
            RichText::new("This search has no text criterion, so there are no matching lines.")
                .weak(),
        );
        return None;
    }
    let selected: Vec<usize> = tab
        .view
        .iter()
        .copied()
        .filter(|i| tab.selection.contains(i))
        .collect();
    if selected.is_empty() {
        ui.label(RichText::new("Select one or more results to see their matching lines.").weak());
        return None;
    }
    let mut terms: HashMap<(usize, usize), Vec<u8>> = HashMap::new();
    if look.term_colours {
        for &idx in selected.iter().take(MAX_FILES_IN_MATCHES) {
            for pos in 0..tab.results[idx].lines.len() {
                terms.insert((idx, pos), tab.term_indices(idx, pos));
            }
        }
    }
    let paint = Paint::new(look, &[]);
    let mut toggle: Option<(usize, u64)> = None;
    let mut new_search: Option<DetailAction> = None;
    ScrollArea::both()
        .id_salt("matches")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for &idx in selected.iter().take(MAX_FILES_IN_MATCHES) {
                let hit = &tab.results[idx];
                if selected.len() > 1 {
                    ui.label(RichText::new(&hit.name).strong());
                }
                ui.label(
                    RichText::new(hit.folder.display().to_string())
                        .small()
                        .weak(),
                );
                if hit.lines.is_empty() {
                    ui.label(RichText::new("  (no lines to show)").weak());
                }
                for (pos, line) in hit.lines.iter().enumerate() {
                    let key = (idx, line.number);
                    let has_context = !line.before.is_empty() || !line.after.is_empty();
                    let open = tab.expanded.contains(&key);
                    if open {
                        let first = line.number.saturating_sub(line.before.len() as u64);
                        for (i, b) in line.before.iter().enumerate() {
                            context_line(ui, first + i as u64, b);
                        }
                    }
                    ui.horizontal(|ui| {
                        if has_context {
                            if ui
                                .small_button(if open { "−" } else { "+" })
                                .on_hover_text("Surrounding lines")
                                .clicked()
                            {
                                toggle = Some(key);
                            }
                        } else {
                            ui.add_space(18.0);
                        }
                        ui.label(
                            RichText::new(format!("{:>6}", hit.place(line)))
                                .font(widgets::mono())
                                .weak(),
                        );
                        // Drop the indentation so the matching text starts at the left edge.
                        let indent = line.text.len() - line.text.trim_start().len();
                        let term_of = terms.get(&(idx, pos));
                        let spans: Vec<(usize, usize, u8)> = line
                            .spans
                            .iter()
                            .enumerate()
                            .filter(|(_, (s, _))| *s >= indent)
                            .map(|(k, (s, e))| {
                                let t = term_of.and_then(|v| v.get(k)).copied().unwrap_or(u8::MAX);
                                (s - indent, e - indent, t)
                            })
                            .collect();
                        let job = highlighted(
                            ui,
                            &line.text[indent..],
                            &spans,
                            &[],
                            widgets::mono(),
                            &paint,
                        );
                        let resp = ui.add(egui::Label::new(job).wrap().sense(Sense::click()));
                        resp.context_menu(|ui| {
                            for &(s, e) in &line.spans {
                                if let Some(word) = line.text.get(s..e)
                                    && ui.button(format!("New search for “{word}”")).clicked()
                                {
                                    new_search = Some(DetailAction::NewSearch(word.to_string()));
                                    ui.close();
                                }
                            }
                            if ui.button("New search for this line").clicked() {
                                new_search =
                                    Some(DetailAction::NewSearch(line.text.trim().to_string()));
                                ui.close();
                            }
                            ui.separator();
                            if hit.has_places() {
                                if ui.button("Copy the place in the file").clicked() {
                                    ui.ctx().copy_text(hit.place(line));
                                    ui.close();
                                }
                            } else if ui
                                .button(format!("Open in editor at line {}", line.number))
                                .clicked()
                            {
                                new_search = Some(DetailAction::Edit(idx, line.number));
                                ui.close();
                            }
                        });
                    });
                    if open {
                        for (i, a) in line.after.iter().enumerate() {
                            context_line(ui, line.number + 1 + i as u64, a);
                        }
                    }
                }
                if hit.matched_lines as usize > hit.lines.len() {
                    ui.label(
                        RichText::new(format!(
                            "  … {} more matching line(s)",
                            hit.matched_lines as usize - hit.lines.len()
                        ))
                        .weak(),
                    );
                }
                ui.add_space(6.0);
            }
            if selected.len() > MAX_FILES_IN_MATCHES {
                ui.label(
                    RichText::new(format!(
                        "Showing the first {MAX_FILES_IN_MATCHES} of {} selected files.",
                        selected.len()
                    ))
                    .weak(),
                );
            }
        });
    if let Some(key) = toggle
        && !tab.expanded.remove(&key)
    {
        tab.expanded.insert(key);
    }
    new_search
}

fn context_line(ui: &mut Ui, number: u64, text: &str) {
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.label(
            RichText::new(format!("{number:>6}"))
                .font(widgets::mono())
                .weak(),
        );
        ui.label(RichText::new(text).font(widgets::mono()).weak());
    });
}

fn viewer(tab: &mut SearchTab, ui: &mut Ui, look: Look) -> Option<DetailAction> {
    let focused = tab.view.iter().copied().find(|i| tab.selection.contains(i));
    tab.sync_viewer();
    if tab.is_loading() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Reading the file…").weak());
        });
        return None;
    }
    let Some(v) = &mut tab.viewer else {
        ui.label(RichText::new("Select a file to view it here.").weak());
        return None;
    };
    let mut new_search = None;
    ui.label(RichText::new(v.path.display().to_string()).weak());
    ui.horizontal(|ui| {
        ui.add(
            crate::widgets::field(&mut v.query)
                .hint_text("Find in this file")
                .desired_width(160.0),
        );
        v.apply_query();
        if ui
            .button("◀")
            .on_hover_text("Previous highlight (Shift+F3)")
            .clicked()
        {
            v.previous_match();
        }
        if ui
            .button("▶")
            .on_hover_text("Next highlight (F3)")
            .clicked()
        {
            v.next_match();
        }
        ui.checkbox(&mut v.show_primary, "Search matches");
        ui.checkbox(&mut v.show_secondary, "Find");
        ui.checkbox(&mut v.wrap, "Wrap");
        if ui
            .add_enabled(!v.query.trim().is_empty(), egui::Button::new("New search"))
            .on_hover_text("Search all locations for the text in the find box, in a new tab")
            .clicked()
        {
            new_search = Some(DetailAction::NewSearch(v.query.trim().to_string()));
        }
        if let Some(idx) = focused
            && ui
                .button("Edit")
                .on_hover_text("Open in your editor at the current highlight")
                .clicked()
        {
            let marks = v.marked_lines();
            let line = v
                .current
                .and_then(|i| marks.get(i))
                .map_or(1, |l| *l as u64 + 1);
            new_search = Some(DetailAction::Edit(idx, line));
        }
    });
    let marks = v.marked_lines();
    if let Some(i) = v.current {
        ui.label(
            RichText::new(format!("Highlight {} of {}", i + 1, marks.len()))
                .small()
                .weak(),
        );
    }
    let content = match &v.content {
        Ok(c) => c,
        Err(e) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
            return new_search;
        }
    };
    let font = widgets::mono();
    let row_height = ui.fonts_mut(|f| f.row_height(&font));
    let spacing = ui.spacing().item_spacing.y;
    let total = content.lines.len();
    let gutter = total.to_string().len().max(3);
    let scroll_to = v.scroll_to.take();

    ui.label(
        RichText::new(format!("{} lines · {}", total, content.encoding))
            .small()
            .weak(),
    );

    // Text area on the left, overview bar (one tick per highlighted line) on the right.
    let bar_width = 10.0;
    let full = ui.available_rect_before_wrap();
    let text_rect = egui::Rect::from_min_max(
        full.min,
        egui::pos2(full.right() - bar_width - 6.0, full.bottom()),
    );
    let bar_rect =
        egui::Rect::from_min_max(egui::pos2(full.right() - bar_width, full.top()), full.max);
    let step = row_height + spacing;
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
        let mut area = ScrollArea::both()
            .id_salt("viewer")
            .auto_shrink([false, false]);
        if let Some(line) = scroll_to {
            area = area.vertical_scroll_offset(line.saturating_sub(3) as f32 * step);
        }
        let draw = |ui: &mut Ui, i: usize| {
            let line = &content.lines[i];
            let p: &[(usize, usize, u8)] = if v.show_primary {
                content.primary.get(&i).map_or(&[], Vec::as_slice)
            } else {
                &[]
            };
            let s: &[(usize, usize)] = if v.show_secondary {
                v.secondary.get(&i).map_or(&[], Vec::as_slice)
            } else {
                &[]
            };
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:>gutter$}", i + 1))
                        .font(font.clone())
                        .weak(),
                );
                let syntax = content.syntax.get(i).map_or(&[][..], Vec::as_slice);
                let job = highlighted(ui, line, p, s, font.clone(), &Paint::new(look, syntax));
                let label = egui::Label::new(job);
                ui.add(if v.wrap { label.wrap() } else { label.extend() });
            });
        };
        // Rows are exactly one text line high, so virtual scrolling stays accurate.
        ui.spacing_mut().interact_size.y = row_height;
        if v.wrap {
            area.show(ui, |ui| {
                ui.spacing_mut().interact_size.y = row_height;
                for i in 0..total {
                    draw(ui, i);
                }
            });
        } else {
            area.show_rows(ui, row_height, total, |ui, range| {
                ui.spacing_mut().interact_size.y = row_height;
                for i in range {
                    draw(ui, i);
                }
            });
        }
    });
    let resp = ui.interact(bar_rect, ui.scope_id().with("overview-bar"), Sense::click());
    let painter = ui.painter_at(bar_rect);
    painter.rect_filled(bar_rect, 2.0, ui.visuals().extreme_bg_color);
    if total > 0 {
        for &m in &marks {
            let y = bar_rect.top() + bar_rect.height() * (m as f32 / total as f32);
            let color = if content.primary.contains_key(&m) && v.show_primary {
                widgets::PRIMARY
            } else {
                widgets::SECONDARY
            };
            painter.line_segment(
                [
                    egui::pos2(bar_rect.left(), y),
                    egui::pos2(bar_rect.right(), y),
                ],
                (2.0, color),
            );
        }
    }
    if resp.clicked()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let frac = ((pos.y - bar_rect.top()) / bar_rect.height()).clamp(0.0, 1.0);
        v.scroll_to = Some(((frac * total as f32) as usize).min(total.saturating_sub(1)));
    }
    ui.allocate_rect(full, Sense::hover());
    new_search
}

/// Most images shown at once in the gallery.
const MAX_GALLERY: usize = 300;

fn is_image(name: &str) -> bool {
    let ext = std::path::Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "ico"
    )
}

fn gallery(tab: &mut SearchTab, ui: &mut Ui) {
    let images: Vec<(usize, usize)> = tab
        .view
        .iter()
        .enumerate()
        .filter(|(_, i)| {
            let hit = &tab.results[**i];
            hit.source.is_none() && is_image(&hit.name)
        })
        .map(|(pos, i)| (pos, *i))
        .take(MAX_GALLERY)
        .collect();
    if images.is_empty() {
        ui.label(RichText::new("No pictures among the results.").weak());
        return;
    }
    let mut clicked: Option<usize> = None;
    let size = egui::vec2(128.0, 128.0);
    ScrollArea::vertical()
        .id_salt("gallery")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for &(pos, idx) in &images {
                    let hit = &tab.results[idx];
                    let selected = tab.selection.contains(&idx);
                    let frame = egui::Frame::new()
                        .inner_margin(egui::Margin::same(4))
                        .corner_radius(egui::CornerRadius::same(6))
                        .fill(if selected {
                            ui.visuals().selection.bg_fill
                        } else {
                            ui.visuals().faint_bg_color
                        });
                    frame.show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(size.x);
                            let uri = format!("file://{}", hit.path.display());
                            let resp = ui
                                .add(
                                    egui::Image::new(uri)
                                        .fit_to_exact_size(size)
                                        .maintain_aspect_ratio(true)
                                        .sense(Sense::click()),
                                )
                                .on_hover_text(hit.path.display().to_string());
                            if resp.clicked() {
                                clicked = Some(pos);
                            }
                            ui.add(egui::Label::new(RichText::new(&hit.name).small()).truncate());
                        });
                    });
                }
            });
        });
    if let Some(pos) = clicked {
        tab.click_row(pos, false, false);
    }
}
