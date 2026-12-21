// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Guided helpers: a step-by-step search assistant, and a builder for regular expressions
//! with a live test area.

use crate::form::CriteriaForm;
use crate::widgets;
use egui::{RichText, Ui};
use wedjat_core::{ExprType, Preset};
use wedjat_match::{LineConfig, TextMatchOptions, TextMatcher};

/// When the file was last changed, as offered by the assistant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Changed {
    #[default]
    Any,
    Day,
    Week,
    Month,
    Year,
}

impl Changed {
    fn value(self) -> &'static str {
        match self {
            Changed::Any => "",
            Changed::Day => "now -24 hours",
            Changed::Week => "today -7 days",
            Changed::Month => "today -1 month",
            Changed::Year => "today -1 year",
        }
    }
}

/// State of the search assistant.
#[derive(Debug, Clone, Default)]
pub struct Assistant {
    pub open: bool,
    step: usize,
    name: String,
    kind: Option<Preset>,
    text: String,
    whole_words: bool,
    match_case: bool,
    locations: String,
    subfolders: bool,
    changed: Changed,
}

impl Assistant {
    /// Opens the assistant at its first step, starting from the given locations.
    pub fn start(&mut self, locations: &str) {
        *self = Assistant {
            open: true,
            locations: locations.to_string(),
            subfolders: true,
            ..Assistant::default()
        };
    }

    fn form(&self, base: &CriteriaForm) -> CriteriaForm {
        CriteriaForm {
            name: self.name.trim().to_string(),
            name_type: ExprType::Wildcard,
            preset: self.kind,
            text: self.text.trim().to_string(),
            text_type: if self.whole_words {
                ExprType::WholeWord
            } else {
                ExprType::Boolean
            },
            text_case: self.match_case,
            locations: self.locations.trim().to_string(),
            subfolders: self.subfolders,
            modified_after: self.changed.value().to_string(),
            ..base.clone()
        }
    }
}

const STEPS: usize = 4;

/// Draws the assistant. Returns the finished criteria when the user presses Search.
pub fn assistant_window(
    ctx: &egui::Context,
    a: &mut Assistant,
    base: &CriteriaForm,
) -> Option<CriteriaForm> {
    if !a.open {
        return None;
    }
    let mut open = true;
    let mut result = None;
    egui::Window::new("Search assistant")
        .collapsible(false)
        .resizable(false)
        .default_width(440.0)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label(RichText::new(format!("Step {} of {STEPS}", a.step + 1)).small().weak());
            ui.add_space(4.0);
            match a.step {
                0 => {
                    ui.heading("What is the file called?");
                    ui.label("Part of the name, or a pattern such as *.pdf. Leave empty for any name.");
                    ui.text_edit_singleline(&mut a.name);
                    ui.add_space(6.0);
                    ui.label("What kind of file is it?");
                    ui.horizontal_wrapped(|ui| {
                        ui.radio_value(&mut a.kind, None, "Anything");
                        ui.radio_value(&mut a.kind, Some(Preset::Documents), "Documents");
                        ui.radio_value(&mut a.kind, Some(Preset::Pictures), "Pictures");
                        ui.radio_value(&mut a.kind, Some(Preset::Music), "Music");
                        ui.radio_value(&mut a.kind, Some(Preset::Videos), "Videos");
                        ui.radio_value(&mut a.kind, Some(Preset::FoldersOnly), "Folders");
                    });
                }
                1 => {
                    ui.heading("What text is in it?");
                    ui.label("Words or a phrase. Use AND, OR and NOT to combine them. Leave empty to skip.");
                    ui.text_edit_singleline(&mut a.text);
                    ui.checkbox(&mut a.whole_words, "Whole words only");
                    ui.checkbox(&mut a.match_case, "Match upper and lower case exactly");
                }
                2 => {
                    ui.heading("Where should Wedjat look?");
                    ui.label("Folders separated by ;");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut a.locations).desired_width(300.0));
                        if ui.button("Browse…").clicked()
                            && let Some(dir) = rfd::FileDialog::new().pick_folder()
                        {
                            let d = dir.display().to_string();
                            if a.locations.trim().is_empty() {
                                a.locations = d;
                            } else {
                                a.locations = format!("{};{d}", a.locations.trim_end_matches(';'));
                            }
                        }
                    });
                    ui.checkbox(&mut a.subfolders, "Include subfolders");
                }
                _ => {
                    ui.heading("When was it last changed?");
                    ui.radio_value(&mut a.changed, Changed::Any, "Any time");
                    ui.radio_value(&mut a.changed, Changed::Day, "In the last 24 hours");
                    ui.radio_value(&mut a.changed, Changed::Week, "In the last week");
                    ui.radio_value(&mut a.changed, Changed::Month, "In the last month");
                    ui.radio_value(&mut a.changed, Changed::Year, "In the last year");
                    ui.add_space(6.0);
                    let f = a.form(base);
                    let mut summary = vec![];
                    summary.push(if f.name.is_empty() { "any name".to_string() } else { format!("named {}", f.name) });
                    if !f.text.is_empty() {
                        summary.push(format!("containing {}", f.text));
                    }
                    summary.push(format!("in {}", f.locations));
                    ui.label(RichText::new(summary.join(", ")).weak());
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(a.step > 0, egui::Button::new("◀ Back")).clicked() {
                    a.step -= 1;
                }
                if a.step + 1 < STEPS {
                    if ui.button("Next ▶").clicked() {
                        a.step += 1;
                    }
                } else if ui
                    .add_enabled(!a.locations.trim().is_empty(), crate::theme::primary_button("🔍  Search"))
                    .clicked()
                {
                    result = Some(a.form(base));
                }
            });
        });
    a.open = open && result.is_none();
    result
}

/// Where the built expression goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Target {
    #[default]
    Text,
    Name,
}

/// State of the regular-expression builder.
#[derive(Debug, Clone)]
pub struct RegexBuilder {
    pub open: bool,
    pub target: Target,
    pub pattern: String,
    pub sample: String,
    pub case_sensitive: bool,
}

impl Default for RegexBuilder {
    fn default() -> Self {
        RegexBuilder {
            open: false,
            target: Target::Text,
            pattern: String::new(),
            sample: "Order 2041 shipped on 2026-03-14 to anna@example.com\nCall 555-0142 or visit https://example.com/help\n".into(),
            case_sensitive: false,
        }
    }
}

/// A palette button: label, the text it inserts, and a tooltip.
type Piece = (&'static str, &'static str, &'static str);

const PIECES: &[(&str, &[Piece])] = &[
    (
        "Characters",
        &[
            ("any", ".", "Any character"),
            ("digit", r"\d", "A digit 0–9"),
            ("letter", "[A-Za-z]", "A letter"),
            ("word", r"\w", "A letter, digit or underscore"),
            ("space", r"\s", "A space, tab or line break"),
            ("not digit", r"\D", "Anything except a digit"),
        ],
    ),
    (
        "Positions",
        &[
            ("line start", "^", "Start of the line"),
            ("line end", "$", "End of the line"),
            ("word edge", r"\b", "Start or end of a word"),
        ],
    ),
    (
        "Repeats",
        &[
            (
                "0 or more",
                "*",
                "Repeat the previous item any number of times",
            ),
            ("1 or more", "+", "Repeat the previous item at least once"),
            ("optional", "?", "The previous item may be missing"),
            ("exactly n", "{3}", "Exactly 3 times (edit the number)"),
            ("n to m", "{2,4}", "Between 2 and 4 times"),
        ],
    ),
    (
        "Groups",
        &[
            ("group", "( )", "Group items together"),
            ("either", "|", "Either the left or the right side"),
            ("one of", "[abc]", "One of the listed characters"),
            ("none of", "[^abc]", "Any character except those listed"),
        ],
    ),
];

const RECIPES: &[(&str, &str)] = &[
    ("Email address", r"[\w.+-]+@[\w-]+(\.[\w-]+)+"),
    ("Web address", r"https?://[^\s]+"),
    ("Date (YYYY-MM-DD)", r"\b\d{4}-\d{2}-\d{2}\b"),
    ("IPv4 address", r"\b(\d{1,3}\.){3}\d{1,3}\b"),
    ("Whole number", r"\b\d+\b"),
    ("Hex number", r"\b0x[0-9A-Fa-f]+\b"),
];

/// Draws the builder. Returns the pattern and its target when the user presses Use.
pub fn regex_window(ctx: &egui::Context, b: &mut RegexBuilder) -> Option<(Target, String)> {
    if !b.open {
        return None;
    }
    let mut open = true;
    let mut result = None;
    egui::Window::new("Regular-expression builder")
        .default_width(560.0)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Use for");
                ui.radio_value(&mut b.target, Target::Text, "Text in file");
                ui.radio_value(&mut b.target, Target::Name, "File name");
                ui.checkbox(&mut b.case_sensitive, "Match case");
            });
            ui.add(
                egui::TextEdit::singleline(&mut b.pattern)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("pattern")
                    .desired_width(f32::INFINITY),
            );
            for (group, pieces) in PIECES {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(*group).small().strong().weak());
                    for (label, piece, tip) in *pieces {
                        if ui
                            .small_button(format!("{label}  {piece}"))
                            .on_hover_text(*tip)
                            .clicked()
                        {
                            insert_piece(&mut b.pattern, piece);
                        }
                    }
                });
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Recipes").small().strong().weak());
                for (label, pattern) in RECIPES {
                    if ui.small_button(*label).on_hover_text(*pattern).clicked() {
                        b.pattern = (*pattern).to_string();
                    }
                }
            });
            ui.separator();
            ui.label(RichText::new("Try it on some text").small().strong().weak());
            ui.add(
                egui::TextEdit::multiline(&mut b.sample)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            test_area(ui, b);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !b.pattern.is_empty(),
                        crate::theme::primary_button("Use pattern"),
                    )
                    .clicked()
                {
                    result = Some((b.target, b.pattern.clone()));
                }
                if ui.button("Clear").clicked() {
                    b.pattern.clear();
                }
            });
        });
    b.open = open && result.is_none();
    result
}

/// Inserts a palette piece at the end of the pattern; `( )` wraps the whole pattern.
fn insert_piece(pattern: &mut String, piece: &str) {
    if piece == "( )" {
        *pattern = format!("({pattern})");
    } else {
        pattern.push_str(piece);
    }
}

fn test_area(ui: &mut Ui, b: &RegexBuilder) {
    if b.pattern.is_empty() {
        return;
    }
    let opts = TextMatchOptions {
        case_sensitive: b.case_sensitive,
        ..TextMatchOptions::default()
    };
    match TextMatcher::new(&b.pattern, ExprType::Regex, &opts, None) {
        Err(e) => {
            ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
        }
        Ok(m) => {
            let cfg = LineConfig {
                max_lines: usize::MAX,
                ..LineConfig::default()
            };
            let found = m.find(&b.sample, &cfg);
            let lines = found.as_ref().map(|f| f.lines.as_slice()).unwrap_or(&[]);
            let hits: usize = lines.iter().map(|l| l.spans.len()).sum();
            ui.label(RichText::new(format!("{hits} match(es)")).small());
            for l in lines {
                let job = widgets::highlighted(
                    ui,
                    &l.text,
                    &l.spans
                        .iter()
                        .map(|&(s, e)| (s, e, u8::MAX))
                        .collect::<Vec<_>>(),
                    &[],
                    widgets::mono(),
                    &widgets::Paint::default(),
                );
                ui.label(job);
            }
        }
    }
}
