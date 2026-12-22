// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Shows the pages of a PDF as they look, with the matches marked. The document is read and
//! drawn in the background.

use eframe::egui;
use egui::{Color32, Rect, RichText, ScrollArea, Sense, Ui, Vec2};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use wedjat_core::{ContainerOptions, FileHit, Highlighter};
use wedjat_pdf::{Document, Picture, Place};

/// A page as it was drawn.
struct Drawn {
    page: usize,
    /// Pixels per point.
    scale: f32,
    /// The page's size in points.
    size: (f32, f32),
    picture: Picture,
    marks: Vec<Place>,
}

enum Answer {
    Opened(usize),
    Failed(String),
    Drawn(Box<Drawn>),
    /// A page with matches, and how many.
    Found(usize, usize),
    /// Every page was searched.
    Searched,
}

pub struct Pages {
    pub path: PathBuf,
    ask: Sender<(usize, f32)>,
    answers: Receiver<Answer>,
    /// Number of pages; 0 until the document is open.
    count: usize,
    error: Option<String>,
    page: usize,
    /// 1 = the page is as wide as the pane.
    zoom: f32,
    asked: Option<(usize, f32)>,
    shown: Option<(Drawn, egui::TextureHandle)>,
    /// Pages with matches, and how many each has.
    found: Vec<(usize, usize)>,
    searched: bool,
    /// The user has chosen a page.
    chosen: bool,
}

fn marks(document: &Document, page: usize, highlighter: Option<&Highlighter>) -> Vec<Place> {
    let Some(highlighter) = highlighter else {
        return Vec::new();
    };
    let lines = document.lines(page);
    let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    highlighter
        .lines(&texts.join("\n"))
        .iter()
        .flat_map(|hit| {
            let line = lines.get((hit.number as usize).wrapping_sub(1));
            let place = move |&(from, to): &(usize, usize)| line?.place(from, to);
            hit.spans.iter().filter_map(place)
        })
        .collect()
}

/// Answers questions for drawn pages, and looks for matches in the meantime.
fn work(
    bytes: impl FnOnce() -> Result<Vec<u8>, String>,
    highlighter: Option<&Highlighter>,
    questions: &Receiver<(usize, f32)>,
    answers: &Sender<Answer>,
) -> Result<(), String> {
    let document = Document::open(bytes()?)?;
    let count = document.page_count();
    // An error in sending means that the page view was closed.
    if answers.send(Answer::Opened(count)).is_err() {
        return Ok(());
    }
    let mut next = if highlighter.is_some() { 0 } else { count };
    if next == count {
        let _ = answers.send(Answer::Searched);
    }
    loop {
        let question = if next < count {
            match questions.try_recv() {
                Ok(q) => Some(q),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        } else {
            match questions.recv() {
                Ok(q) => Some(q),
                Err(_) => return Ok(()),
            }
        };
        // Only the newest question counts.
        if let Some((page, scale)) = question.map(|q| questions.try_iter().last().unwrap_or(q)) {
            let size = document.page_size(page).unwrap_or((1.0, 1.0));
            let picture = document
                .render(page, scale)
                .ok_or("this page could not be drawn")?;
            let drawn = Drawn {
                page,
                scale,
                size,
                picture,
                marks: marks(&document, page, highlighter),
            };
            let _ = answers.send(Answer::Drawn(Box::new(drawn)));
            continue;
        }
        let n = marks(&document, next, highlighter).len();
        if n > 0 {
            let _ = answers.send(Answer::Found(next, n));
        }
        next += 1;
        if next == count {
            let _ = answers.send(Answer::Searched);
        }
    }
}

impl Pages {
    /// Whether a result has pages that can be shown.
    pub fn can_show(hit: &FileHit) -> bool {
        !hit.is_dir && hit.name.to_lowercase().ends_with(".pdf")
    }

    pub fn open(
        hit: &FileHit,
        highlighter: Option<Arc<Highlighter>>,
        containers: ContainerOptions,
    ) -> Self {
        let (ask, questions) = channel();
        let (tx, answers) = channel();
        let (path, source) = (hit.path.clone(), hit.source.clone());
        std::thread::spawn(move || {
            let bytes = || match &source {
                Some(s) => wedjat_core::read_virtual(s, &containers).map(|item| item.data),
                None => {
                    wedjat_core::policy::check(&path)?;
                    std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
                }
            };
            let run = || work(bytes, highlighter.as_deref(), &questions, &tx);
            let failed = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
                Ok(Ok(())) => return,
                Ok(Err(e)) => e,
                Err(_) => "the PDF reader failed on this file".into(),
            };
            let _ = tx.send(Answer::Failed(failed));
        });
        Pages {
            path: hit.path.clone(),
            ask,
            answers,
            count: 0,
            error: None,
            page: 0,
            zoom: 1.0,
            asked: None,
            shown: None,
            found: Vec::new(),
            searched: false,
            chosen: false,
        }
    }

    /// Whether something is being read, drawn or searched.
    pub fn is_busy(&self) -> bool {
        let waiting = self.count == 0 || self.asked.is_some() || !self.searched;
        self.error.is_none() && waiting
    }

    fn take_answers(&mut self, ctx: &egui::Context) {
        while let Ok(answer) = self.answers.try_recv() {
            match answer {
                Answer::Opened(0) => self.error = Some("this PDF has no pages".into()),
                Answer::Opened(count) => self.count = count,
                Answer::Failed(e) => self.error = Some(e),
                Answer::Drawn(drawn) => {
                    if self.asked == Some((drawn.page, drawn.scale)) {
                        self.asked = None;
                    }
                    let size = [drawn.picture.width, drawn.picture.height];
                    let image =
                        egui::ColorImage::from_rgba_premultiplied(size, &drawn.picture.rgba);
                    let texture = ctx.load_texture("page", image, egui::TextureOptions::LINEAR);
                    self.shown = Some((*drawn, texture));
                }
                Answer::Found(page, n) => {
                    // Start where the first match is.
                    if self.found.is_empty() && !self.chosen {
                        self.page = page;
                    }
                    self.found.push((page, n));
                }
                Answer::Searched => self.searched = true,
            }
        }
    }

    fn go_to(&mut self, page: usize) {
        self.page = page.min(self.count.saturating_sub(1));
        self.chosen = true;
    }

    fn controls(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let (page, last) = (self.page, self.count.saturating_sub(1));
            if ui
                .add_enabled(page > 0, egui::Button::new("◀"))
                .on_hover_text("Page before")
                .clicked()
            {
                self.go_to(page - 1);
            }
            let mut number = page + 1;
            if ui
                .add(egui::DragValue::new(&mut number).range(1..=self.count))
                .changed()
            {
                self.go_to(number.saturating_sub(1));
            }
            ui.label(format!("of {}", self.count));
            if ui
                .add_enabled(page < last, egui::Button::new("▶"))
                .on_hover_text("Next page")
                .clicked()
            {
                self.go_to(page + 1);
            }
            ui.separator();
            let next = self.found.iter().map(|f| f.0).find(|p| *p > page);
            let before = self.found.iter().map(|f| f.0).rev().find(|p| *p < page);
            if ui
                .add_enabled(before.is_some(), egui::Button::new("⏶ Match"))
                .on_hover_text("Page before with a match")
                .clicked()
            {
                self.go_to(before.unwrap_or(page));
            }
            if ui
                .add_enabled(next.is_some(), egui::Button::new("⏷ Match"))
                .on_hover_text("Next page with a match")
                .clicked()
            {
                self.go_to(next.unwrap_or(page));
            }
            ui.separator();
            if ui.button("−").on_hover_text("Smaller").clicked() {
                self.zoom = (self.zoom / 1.25).max(0.25);
            }
            if ui.button("➕").on_hover_text("Larger").clicked() {
                self.zoom = (self.zoom * 1.25).min(6.0);
            }
            if ui
                .button("Fit")
                .on_hover_text("As wide as the pane")
                .clicked()
            {
                self.zoom = 1.0;
            }
        });
        let matches: usize = self.found.iter().map(|f| f.1).sum();
        if matches > 0 || !self.searched {
            let more = if self.searched { "" } else { " so far" };
            ui.label(
                RichText::new(format!(
                    "{matches} match(es) on {} page(s){more}",
                    self.found.len()
                ))
                .small()
                .weak(),
            );
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        self.take_answers(ui.ctx());
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
            return;
        }
        if self.count == 0 {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Reading the document…").weak());
            });
            return;
        }
        self.controls(ui);
        let width = (ui.available_width() - 14.0).max(50.0) * self.zoom;
        ScrollArea::both()
            .id_salt(("pdf-page", self.page))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some((drawn, texture)) = &self.shown else {
                    ui.spinner();
                    return;
                };
                let points = width / drawn.size.0.max(1.0);
                let size = Vec2::new(width, drawn.size.1 * points);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                let fresh = drawn.page == self.page;
                let tint = if fresh {
                    Color32::WHITE
                } else {
                    Color32::from_white_alpha(90)
                };
                ui.painter().image(texture.id(), rect, whole, tint);
                if fresh {
                    for m in &drawn.marks {
                        let corner = |x: f32, y: f32| rect.min + Vec2::new(x, y) * points;
                        ui.painter().rect_filled(
                            Rect::from_min_max(corner(m.left, m.top), corner(m.right, m.bottom))
                                .expand(1.0),
                            2.0,
                            Color32::from_rgba_unmultiplied(255, 200, 0, 90),
                        );
                    }
                }
            });
        // Drawn for the screen's pixels, in steps, so that resizing doesn't draw all the time.
        let page_width = self
            .shown
            .as_ref()
            .map_or(600.0, |(d, _)| d.size.0.max(1.0));
        let scale = width * ui.ctx().pixels_per_point() / page_width;
        let scale = (scale * 8.0).ceil() / 8.0;
        let wanted = (self.page, scale.clamp(0.125, 12.0));
        let have = self.shown.as_ref().map(|(d, _)| (d.page, d.scale));
        if have != Some(wanted) && self.asked != Some(wanted) {
            self.asked = Some(wanted);
            let _ = self.ask.send(wanted);
        }
    }
}
