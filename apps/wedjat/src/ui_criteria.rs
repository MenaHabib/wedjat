// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The search bar (name, text, locations, Search) and the options drawer.

use crate::app::WedjatApp;
use crate::form::{
    self, METHODS, NAME_TYPES, PRESETS, TEXT_TYPES, date_preview, method_label, preset_label,
    type_label,
};
use crate::theme;
use egui::{ComboBox, Key, RichText, Ui};
use wedjat_core::{ExprType, FuzzySensitivity, LocationSyntax, RegexSyntax, Tri};

fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().strong().weak());
}

fn type_combo(ui: &mut Ui, id: &str, value: &mut ExprType, choices: &[ExprType]) {
    ComboBox::from_id_salt(id)
        .width(118.0)
        // All types without scrolling.
        .height(400.0)
        .selected_text(RichText::new(type_label(*value)).small())
        .show_ui(ui, |ui| {
            for t in choices {
                ui.selectable_value(value, *t, type_label(*t));
            }
        });
}

/// What was asked for in the field for the folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folders {
    /// Choose with the system's window. A single folder in the field is replaced.
    Choose,
    /// Add to those in the field.
    Add,
    /// Open the list.
    Edit,
}

/// Asks for folders with the system's window and puts them into `locations`.
fn choose_folders(locations: &mut String, add: bool) {
    use wedjat_expr::locations::{LocationEntry, parse, quote};
    let present = parse(locations);
    let mut dialog = rfd::FileDialog::new().set_title("Choose folders to search");
    if let Some(LocationEntry::Path(p)) = present.first()
        && std::path::Path::new(p).is_dir()
    {
        dialog = dialog.set_directory(p);
    }
    let Some(chosen) = dialog.pick_folders() else {
        return;
    };
    let chosen: Vec<String> = chosen
        .iter()
        .map(|p| quote(&p.display().to_string()))
        .collect();
    // Filters and further folders in the field are never thrown away.
    let replace = !add && matches!(present.as_slice(), [] | [LocationEntry::Path(_)]);
    let mut all: Vec<String> = if replace {
        Vec::new()
    } else {
        wedjat_expr::split::split_outside_quotes(locations, ';')
    };
    for c in chosen {
        if !all.contains(&c) {
            all.push(c);
        }
    }
    *locations = all.join(";");
}

/// A text field with a recent-values menu, filling `width`; for folders also with a "…" button.
/// Returns whether Enter was pressed, and what was asked for the folders.
fn input(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    recent: &[String],
    width: f32,
    folders: bool,
) -> (bool, Option<Folders>) {
    let mut enter = false;
    let mut asked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let buttons = if folders { 2.0 } else { 1.0 };
        // With the gap before it, and room for the widest symbol.
        let field = (width - buttons * 37.0).max(80.0);
        let resp = ui.add(
            crate::widgets::field(value)
                .hint_text(hint)
                .desired_width(field),
        );
        enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if folders && ui.button("…").on_hover_text("Choose folders").clicked() {
            asked = Some(Folders::Choose);
        }
        ui.add_enabled_ui(folders || !recent.is_empty(), |ui| {
            ui.menu_button("⏷", |ui| {
                ui.set_max_width(460.0);
                if folders {
                    for (label, what) in [
                        ("Add more folders…", Folders::Add),
                        ("Edit as a list…", Folders::Edit),
                    ] {
                        if ui.button(label).clicked() {
                            asked = Some(what);
                            ui.close();
                        }
                    }
                    if !recent.is_empty() {
                        ui.separator();
                    }
                }
                for item in recent {
                    if ui.button(item).clicked() {
                        *value = item.clone();
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text(if folders {
                "More choices and recent folders"
            } else {
                "Recent values"
            });
        });
    });
    (enter, asked)
}

/// The search bar across the top of the window.
pub fn search_bar(app: &mut WedjatApp, ui: &mut Ui) {
    let names = app.history.names.items().to_vec();
    let texts = app.history.texts.items().to_vec();
    let locations = app.history.locations.items().to_vec();
    let running = app.tabs[app.active].is_running();
    let mut start = false;
    let mut stop = false;
    let mut open_editor = false;

    ui.add_space(6.0);
    let avail = ui.available_width();
    let button_w = 128.0;
    let gap = 14.0;
    let fields = (avail - button_w - gap * 3.0).max(420.0);
    let (w_name, w_text, w_loc) = (fields * 0.27, fields * 0.38, fields * 0.35);
    {
        let f = &mut app.tabs[app.active].form;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| {
                ui.set_width(w_name);
                ui.horizontal(|ui| {
                    caption(ui, "FILE NAME");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.toggle_value(&mut f.name_case, RichText::new("Aa").small())
                            .on_hover_text("Match case");
                        type_combo(ui, "name_type", &mut f.name_type, &NAME_TYPES);
                    });
                });
                start |= input(ui, &mut f.name, "e.g. *.pdf;*.docx", &names, w_name, false).0;
            });
            ui.vertical(|ui| {
                ui.set_width(w_text);
                ui.horizontal(|ui| {
                    caption(ui, "TEXT IN FILE");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.toggle_value(&mut f.text_case, RichText::new("Aa").small())
                            .on_hover_text("Match case");
                        type_combo(ui, "text_type", &mut f.text_type, &TEXT_TYPES);
                    });
                });
                start |= input(
                    ui,
                    &mut f.text,
                    match f.text_type {
                        ExprType::HexBytes => "e.g. DE AD ?? EF",
                        ExprType::FileHash => "e.g. an MD5 or SHA-256 digest",
                        _ => "e.g. invoice AND paid",
                    },
                    &texts,
                    w_text,
                    false,
                )
                .0;
            });
            ui.vertical(|ui| {
                ui.set_width(w_loc);
                ui.horizontal(|ui| {
                    caption(ui, "IN FOLDERS");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.checkbox(&mut f.subfolders, RichText::new("Subfolders").small());
                    });
                });
                let (enter, asked) = input(
                    ui,
                    &mut f.locations,
                    "folders separated by ;",
                    &locations,
                    w_loc,
                    true,
                );
                start |= enter;
                match asked {
                    Some(Folders::Edit) => open_editor = true,
                    Some(what) => choose_folders(&mut f.locations, what == Folders::Add),
                    None => {}
                }
            });
            ui.vertical(|ui| {
                // The same two rows as in the other columns.
                ui.horizontal(|ui| caption(ui, " "));
                if running {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("■  Stop").strong())
                                .min_size(egui::vec2(button_w, theme::CONTROL)),
                        )
                        .on_hover_text("Esc")
                        .clicked()
                    {
                        stop = true;
                    }
                } else if ui
                    .add(
                        theme::primary_button("🔍  Search")
                            .min_size(egui::vec2(button_w, theme::CONTROL)),
                    )
                    .on_hover_text("F5")
                    .clicked()
                {
                    start = true;
                }
            });
        });
    }
    ui.horizontal(|ui| {
        let label = if app.full_mode {
            "⚙ Hide options"
        } else {
            "⚙ More options"
        };
        if ui.selectable_label(app.full_mode, label).clicked() {
            app.full_mode = !app.full_mode;
        }
        ui.separator();
        let (can_back, can_forward, has_results, has_selection, refined) = {
            let t = &app.tabs[app.active];
            (
                t.can_go_back(),
                t.can_go_forward(),
                !t.results.is_empty() && !t.is_running(),
                !t.selection.is_empty() && !t.is_running(),
                t.refined,
            )
        };
        if ui
            .add_enabled(can_back, egui::Button::new("◀").frame(false))
            .on_hover_text("Back to the previous search (Alt+Left)")
            .clicked()
        {
            app.tab().go_back();
        }
        if ui
            .add_enabled(can_forward, egui::Button::new("▶").frame(false))
            .on_hover_text("Forward (Alt+Right)")
            .clicked()
        {
            app.tab().go_forward();
        }
        ui.add_enabled_ui(has_results, |ui| {
            ui.menu_button("⤵ Search within", |ui| {
                if ui
                    .button("All results")
                    .on_hover_text("Run the criteria above on the current results only")
                    .clicked()
                {
                    app.refine(false);
                    ui.close();
                }
                if ui
                    .add_enabled(has_selection, egui::Button::new("Selected results"))
                    .clicked()
                {
                    app.refine(true);
                    ui.close();
                }
            });
        });
        if refined {
            ui.label(RichText::new("within earlier results").small().weak());
        }
        let choices = app.indexes.choices();
        if !choices.is_empty() {
            let f = &mut app.tabs[app.active].form;
            let label = if f.index.is_empty() {
                "⚡ No index".to_string()
            } else {
                format!("⚡ {}", f.index)
            };
            egui::ComboBox::from_id_salt("bar_index")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut f.index, String::new(), "No index");
                    for c in &choices {
                        ui.selectable_value(&mut f.index, c.clone(), c);
                    }
                })
                .response
                .on_hover_text("Find candidate files with an index (Tools ➡ Indexes…)");
        }
        ui.separator();
        if ui
            .add(egui::Button::new("★").frame(false))
            .on_hover_text("Add to favourites (Ctrl+D)")
            .clicked()
        {
            app.add_favourite();
        }
        if ui
            .add(egui::Button::new("☰").frame(false))
            .on_hover_text("Favourites")
            .clicked()
        {
            app.fav_ui.open = true;
        }
        if ui
            .add(egui::Button::new("✨").frame(false))
            .on_hover_text("Search assistant")
            .clicked()
        {
            let loc = app.tabs[app.active].form.locations.clone();
            app.assistant.start(&loc);
        }
        if ui
            .add(egui::Button::new(RichText::new(".*").monospace()).frame(false))
            .on_hover_text("Regular-expression builder")
            .clicked()
        {
            app.regex.open = true;
        }
        if let Some(err) = &app.tabs[app.active].error {
            ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {err}"));
        }
    });
    ui.add_space(4.0);

    if open_editor {
        app.locations_editor = Some(
            wedjat_expr::split::split_outside_quotes(&app.tabs[app.active].form.locations, ';')
                .join("\n"),
        );
    }
    if stop {
        app.tab().stop();
    }
    if start && !running {
        app.start_search();
    }
}

fn tri_combo(ui: &mut Ui, label: &str, value: &mut Tri) {
    ui.label(label);
    ComboBox::from_id_salt(label)
        .width(84.0)
        .selected_text(match value {
            Tri::Ignore => "Any",
            Tri::On => "Set",
            Tri::Off => "Not set",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(value, Tri::Ignore, "Any");
            ui.selectable_value(value, Tri::On, "Set");
            ui.selectable_value(value, Tri::Off, "Not set");
        });
    ui.end_row();
}

fn date_row(ui: &mut Ui, label: &str, value: &mut String) {
    crate::widgets::row_label(ui, label);
    ui.vertical(|ui| {
        crate::ui_date::date_field(ui, label, value, 150.0);
        match date_preview(value) {
            Some(Ok(v)) => {
                ui.label(RichText::new(format!("= {v}")).small().weak());
            }
            Some(Err(e)) => {
                ui.label(RichText::new(e).small().color(ui.visuals().error_fg_color));
            }
            None => {}
        }
    });
    ui.end_row();
}

fn section(ui: &mut Ui, title: &str, open: bool, add: impl FnOnce(&mut Ui)) {
    egui::CollapsingHeader::new(RichText::new(title).strong())
        .default_open(open)
        .show(ui, add);
    ui.add_space(2.0);
}

/// The options drawer on the left.
pub fn options_drawer(app: &mut WedjatApp, ui: &mut Ui) {
    let app_choices = app.indexes.choices();
    let probe = &mut app.ocr_probe;
    let script_check = &mut app.script_check;
    let f = &mut app.tabs[app.active].form;
    let drawer = egui::ScrollArea::vertical().auto_shrink([false, false]);
    drawer.show(ui, |ui| {
        // Nothing below the scroll bar.
        ui.set_max_width(ui.available_width() - 12.0);
        ui.add_space(6.0);
        ui.heading("Options");
        ui.add_space(4.0);
        section(ui, "Name", true, |ui| {
            egui::Grid::new("name_opts").num_columns(2).show(ui, |ui| {
                ui.label("Kind");
                ComboBox::from_id_salt("preset")
                    .selected_text(preset_label(f.preset))
                    .show_ui(ui, |ui| {
                        for p in PRESETS {
                            ui.selectable_value(&mut f.preset, p, preset_label(p));
                        }
                    });
                ui.end_row();
            });
            ui.checkbox(&mut f.name_invert, "Show names that do not match");
            ui.checkbox(&mut f.path_in_name, "Match against the full path");
        });
        section(ui, "Dates", false, |ui| {
            egui::Grid::new("dates").num_columns(2).show(ui, |ui| {
                date_row(ui, "Modified after", &mut f.modified_after);
                date_row(ui, "Modified before", &mut f.modified_before);
                date_row(ui, "Created after", &mut f.created_after);
                date_row(ui, "Created before", &mut f.created_before);
                date_row(ui, "Accessed after", &mut f.accessed_after);
                date_row(ui, "Accessed before", &mut f.accessed_before);
            });
        });
        section(ui, "Size", false, |ui| {
            egui::Grid::new("size").num_columns(2).show(ui, |ui| {
                ui.label("At least");
                ui.add(
                    crate::widgets::field(&mut f.size_min)
                        .hint_text("e.g. 10KB")
                        .desired_width(120.0),
                );
                ui.end_row();
                ui.label("At most");
                ui.add(
                    crate::widgets::field(&mut f.size_max)
                        .hint_text("e.g. 2MB")
                        .desired_width(120.0),
                );
                ui.end_row();
            });
            for (label, v) in [("At least", &f.size_min), ("At most", &f.size_max)] {
                if let Err(e) = form::parse_size_field(label, v) {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
            }
        });
        section(ui, "Attributes", false, |ui| {
            let a = &mut f.attributes;
            egui::Grid::new("attrs").num_columns(2).show(ui, |ui| {
                tri_combo(ui, "Hidden", &mut a.hidden);
                tri_combo(ui, "Read-only", &mut a.read_only);
                tri_combo(ui, "Folder", &mut a.folder);
                tri_combo(ui, "System", &mut a.system);
                tri_combo(ui, "Archive", &mut a.archive);
                tri_combo(ui, "Compressed", &mut a.compressed);
                tri_combo(ui, "Encrypted", &mut a.encrypted);
                tri_combo(ui, "Indexed", &mut a.indexed);
                tri_combo(ui, "Offline", &mut a.offline);
                tri_combo(ui, "Sparse", &mut a.sparse);
            });
        });
        section(ui, "Text matching", false, |ui| {
            ui.checkbox(&mut f.whole_file, "Boolean expressions span the whole file");
            ui.checkbox(&mut f.term_wildcards, "* and ? are wildcards in terms");
            ui.checkbox(&mut f.name_in_text, "Also match the file name");
            ui.checkbox(&mut f.accented_ranges, "[a-z] in regular expressions finds é, too")
                .on_hover_text("Ranges of letters include the accented forms of those letters");
            egui::Grid::new("text_opts").num_columns(2).show(ui, |ui| {
                ui.label("Regex syntax");
                ComboBox::from_id_salt("regex")
                    .selected_text(match f.regex_syntax {
                        RegexSyntax::Perl => "Perl-style",
                        RegexSyntax::Classic => "Classic",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut f.regex_syntax, RegexSyntax::Perl, "Perl-style");
                        ui.selectable_value(&mut f.regex_syntax, RegexSyntax::Classic, "Classic");
                    });
                ui.end_row();
                ui.label("NEAR distance");
                ui.add(
                    egui::DragValue::new(&mut f.near_distance)
                        .range(1..=100_000)
                        .suffix(" chars"),
                );
                ui.end_row();
                ui.label("FUZZY tolerance");
                ComboBox::from_id_salt("fuzzy")
                    .selected_text(match f.fuzzy {
                        FuzzySensitivity::Close => "Close",
                        FuzzySensitivity::Medium => "Medium",
                        FuzzySensitivity::Loose => "Loose",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut f.fuzzy, FuzzySensitivity::Close, "Close");
                        ui.selectable_value(&mut f.fuzzy, FuzzySensitivity::Medium, "Medium");
                        ui.selectable_value(&mut f.fuzzy, FuzzySensitivity::Loose, "Loose");
                    });
                ui.end_row();
                ui.label("Lines around matches");
                ui.add(egui::DragValue::new(&mut f.context_lines).range(0..=20));
                ui.end_row();
            });
        });
        section(ui, "Binary files", false, |ui| {
            ui.checkbox(&mut f.exclude_binary, "Skip binary files");
            ui.label(
                RichText::new(
                    "Otherwise, programs and other binary files are searched for text, including \
                     UTF-8 and UTF-16 text. To find exact bytes, set the type of the text to Hex bytes.",
                )
                .small()
                .weak(),
            );
        });
        section(ui, "Documents", false, |ui| {
            let d = &mut f.documents;
            ui.checkbox(&mut d.enabled, "Search inside documents (Office, PDF, …)");
            ui.add_enabled_ui(d.enabled, |ui| {
                ui.checkbox(
                    &mut d.raw_fallback,
                    "Also search raw data when the text has no match",
                );
                ui.checkbox(&mut d.html_text_only, "HTML: search only the visible text");
                ui.checkbox(&mut d.cache, "Keep converted text in a cache")
                    .on_hover_text("Faster repeat searches of the same documents");
                ui.checkbox(&mut d.isolate, "Convert in a separate process")
                    .on_hover_text("A damaged file cannot crash Wedjat; slightly slower");
                ui.label(RichText::new("Converter programs").small().strong().weak())
                    .on_hover_text("Programs that print a file's text; {file} is replaced by its path");
                let mut remove = None;
                for (i, c) in d.converters.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let mut exts = c.extensions.join(",");
                        if ui
                            .add(crate::widgets::field(&mut exts).hint_text("dwg,dxf").desired_width(70.0))
                            .changed()
                        {
                            c.extensions = exts
                                .split(',')
                                .map(|e| e.trim().trim_start_matches('.').to_string())
                                .filter(|e| !e.is_empty())
                                .collect();
                        }
                        ui.add(
                            crate::widgets::field(&mut c.command)
                                .hint_text("program {file}")
                                .desired_width(150.0),
                        );
                        if ui.button("✖").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                if let Some(i) = remove {
                    d.converters.remove(i);
                }
                if ui.button("➕ Add converter").clicked() {
                    d.converters.push(wedjat_core::Converter::default());
                }
                ui.label(RichText::new("Formats").small().strong().weak());
                for format in wedjat_core::DocumentFormat::ALL {
                    if format == wedjat_core::DocumentFormat::Html {
                        continue;
                    }
                    let id = format.id().to_string();
                    let mut on = !d.disabled_formats.contains(&id);
                    if ui.checkbox(&mut on, format.label()).changed() {
                        if on {
                            d.disabled_formats.retain(|x| x != &id);
                        } else {
                            d.disabled_formats.push(id);
                        }
                    }
                }
            });
        });
        section(ui, "Text recognition (OCR)", false, |ui| {
            let o = &mut f.documents.ocr;
            ui.checkbox(&mut o.enabled, "Recognise text in pictures and scanned PDFs")
                .on_hover_text("Uses the Tesseract program. Slow the first time; the text is cached.");
            let tesseract = probe.check(ui.ctx(), &o.tesseract);
            match &tesseract {
                Some(Ok((exe, version, _))) => {
                    ui.label(RichText::new(format!("{version} · {}", exe.display())).small().weak());
                }
                Some(Err(e)) => {
                    ui.colored_label(ui.visuals().warn_fg_color, RichText::new(e).small());
                }
                None => {}
            }
            ui.add_enabled_ui(o.enabled, |ui| {
                let langs = match &tesseract {
                    Some(Ok((_, _, l))) => l.clone(),
                    _ => Vec::new(),
                };
                if !langs.is_empty() {
                    ui.label(RichText::new("Languages").small().strong().weak());
                    ui.horizontal_wrapped(|ui| {
                        for l in &langs {
                            let mut on = o.languages.contains(l);
                            if ui.checkbox(&mut on, wedjat_ocr::language_name(l)).on_hover_text(l).changed() {
                                if on {
                                    o.languages.push(l.clone());
                                } else {
                                    o.languages.retain(|x| x != l);
                                }
                            }
                        }
                    });
                    if o.languages.is_empty() {
                        ui.label(RichText::new("None ticked: Tesseract's default (English).").small().weak());
                    }
                }
                ui.checkbox(&mut o.images, "Pictures");
                ui.checkbox(&mut o.pdfs, "PDF pages");
                ui.add_enabled(
                    o.pdfs,
                    egui::Checkbox::new(&mut o.skip_pdfs_with_text, "Only PDFs without text of their own"),
                );
                ui.checkbox(&mut o.cache, "Keep recognised text in a cache");
                ui.horizontal(|ui| {
                    ui.label("Tesseract");
                    let mut path = o.tesseract.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                    let resp = ui.add(
                        crate::widgets::field(&mut path)
                            .hint_text("found automatically")
                            .desired_width(150.0),
                    );
                    probe.typing = resp.has_focus();
                    if resp.changed() {
                        o.tesseract = (!path.trim().is_empty()).then(|| std::path::PathBuf::from(path.trim()));
                    }
                    if ui.button("…").clicked()
                        && let Some(p) = rfd::FileDialog::new().pick_file()
                    {
                        o.tesseract = Some(p);
                    }
                });
            });
        });
        section(ui, "Archives and email", false, |ui| {
            let c = &mut f.containers;
            ui.checkbox(
                &mut c.archives,
                "Search inside archives (ZIP, 7z, TAR, GZ, BZ2, XZ)",
            );
            ui.checkbox(
                &mut c.mail,
                "Search inside mail files (EML, MBOX, MSG, PST)",
            );
            ui.add_enabled_ui(c.archives || c.mail, |ui| {
                ui.label(RichText::new("Types").small().strong().weak());
                ui.horizontal_wrapped(|ui| {
                    let ids = wedjat_core::ContainerKind::ARCHIVE_IDS
                        .iter()
                        .map(|id| (*id, c.archives))
                        .chain(
                            wedjat_core::ContainerKind::MAIL_IDS
                                .iter()
                                .map(|id| (*id, c.mail)),
                        );
                    for (id, group_on) in ids.collect::<Vec<_>>() {
                        let mut on = !c.disabled.iter().any(|d| d == id);
                        let resp = ui.add_enabled(group_on, egui::Checkbox::new(&mut on, id));
                        if resp.changed() {
                            if on {
                                c.disabled.retain(|d| d != id);
                            } else {
                                c.disabled.push(id.to_string());
                            }
                        }
                    }
                });
                egui::Grid::new("container_opts")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Containers deep")
                            .on_hover_text("An archive inside an archive counts as 2");
                        ui.add(egui::DragValue::new(&mut c.max_depth).range(1..=10));
                        ui.end_row();
                        ui.label("Largest entry searched");
                        let mut mb = c.max_entry_bytes / (1024 * 1024);
                        if ui
                            .add(egui::DragValue::new(&mut mb).range(1..=8192).suffix(" MB"))
                            .changed()
                        {
                            c.max_entry_bytes = mb * 1024 * 1024;
                        }
                        ui.end_row();
                        ui.label("Largest archive opened");
                        let mut mb = c.max_container_bytes / (1024 * 1024);
                        if ui
                            .add(egui::DragValue::new(&mut mb).range(1..=65536).suffix(" MB"))
                            .changed()
                        {
                            c.max_container_bytes = mb * 1024 * 1024;
                        }
                        ui.end_row();
                    });
                ui.add_enabled_ui(c.mail, |ui| {
                    ui.checkbox(&mut c.attachments, "List attachments under their message");
                    ui.checkbox(
                        &mut c.prefix_attachment_names,
                        "Name attachments: subject - file",
                    )
                    .on_hover_text("Lets one file-name pattern match the subject and the file");
                    ui.checkbox(&mut c.body_items, "Add each message body as a .txt item");
                    ui.checkbox(&mut c.strip_html, "Search HTML bodies as plain text");
                });
            });
        });
        section(ui, "Script filter", false, |ui| {
            if wedjat_core::policy::policy().disable_scripts {
                ui.label(RichText::new("Scripts are turned off by your administrator.").weak());
                return;
            }
            ui.label(
                RichText::new("Lua: file_filter(path, name, param) and line_filter(number, text, param) return true to keep.")
                    .small()
                    .weak(),
            );
            ui.add(
                egui::TextEdit::multiline(&mut f.script_code)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY)
                    .hint_text("-- no script"),
            );
            ui.horizontal(|ui| {
                ui.label("param");
                ui.add(crate::widgets::field(&mut f.script_param).desired_width(120.0));
            });
            ui.horizontal(|ui| {
                if ui.small_button("Example").clicked() {
                    f.script_code = wedjat_script::EXAMPLE.to_string();
                }
                if ui.button("Load…").clicked()
                    && let Some(p) = rfd::FileDialog::new().add_filter("Lua script", &["lua"]).pick_file()
                {
                    match std::fs::read_to_string(&p) {
                        Ok(code) => f.script_code = code,
                        Err(e) => app.notice = Some(format!("⚠ {}: {e}", p.display())),
                    }
                }
                if ui.button("Save…").clicked()
                    && let Some(p) = rfd::FileDialog::new()
                        .add_filter("Lua script", &["lua"])
                        .set_file_name("filter.lua")
                        .save_file()
                    && let Err(e) = wedjat_core::paths::write_atomic(&p, f.script_code.as_bytes())
                {
                    app.notice = Some(format!("⚠ {e}"));
                }
                if ui.button("Clear").clicked() {
                    f.script_code.clear();
                }
            });
            if !f.script_code.trim().is_empty() {
                let script = (f.script_code.clone(), f.script_param.clone());
                script_check.ask(ui.ctx(), &script, |(code, param)| {
                    wedjat_script::Script::compile(&code, &param).map(|_| ())
                });
                if let Some(Err(e)) = script_check.value() {
                    ui.colored_label(ui.visuals().error_fg_color, RichText::new(e).small());
                }
            }
        });
        section(ui, "Index", false, |ui| {
            ui.label(
                RichText::new("Use an index to find candidate files quickly. Only files the index holds are found, as they were at its last update; the messages of the search tell what it leaves out.")
                    .small()
                    .weak(),
            );
            let choices = app_choices.clone();
            egui::ComboBox::from_id_salt("use_index")
                .selected_text(if f.index.is_empty() { "No index" } else { f.index.as_str() })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut f.index, String::new(), "No index");
                    for c in &choices {
                        ui.selectable_value(&mut f.index, c.clone(), c);
                    }
                });
            ui.add_enabled(
                !f.index.is_empty(),
                egui::Checkbox::new(
                    &mut f.index_check_all,
                    "Also search files without words in the index",
                ),
            )
            .on_hover_text("Binary files and files over the index's size limit; slower");
        });
        section(ui, "Folders and speed", false, |ui| {
            ui.checkbox(&mut f.follow_links, "Follow symbolic links");
            if cfg!(any(windows, target_os = "linux")) {
                ui.checkbox(&mut f.low_priority, "Give way to other programs")
                    .on_hover_text("Searches with lower priority, so that other work stays fast");
            }
            egui::Grid::new("speed_opts").num_columns(2).show(ui, |ui| {
                ui.label("Folder filters");
                ComboBox::from_id_salt("locsyntax")
                    .selected_text(match f.location_syntax {
                        LocationSyntax::Plain => "Plain text",
                        LocationSyntax::Regex => "Regex",
                        LocationSyntax::Boolean => "Boolean",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut f.location_syntax,
                            LocationSyntax::Plain,
                            "Plain text",
                        );
                        ui.selectable_value(&mut f.location_syntax, LocationSyntax::Regex, "Regex");
                        ui.selectable_value(
                            &mut f.location_syntax,
                            LocationSyntax::Boolean,
                            "Boolean",
                        );
                    });
                ui.end_row();
                ui.label("Scheduling");
                ComboBox::from_id_salt("method")
                    .selected_text(method_label(f.method))
                    .show_ui(ui, |ui| {
                        for m in METHODS {
                            ui.selectable_value(&mut f.method, m, method_label(m));
                        }
                    });
                ui.end_row();
                ui.label("Threads");
                ui.add(
                    egui::DragValue::new(&mut f.threads)
                        .range(0..=256)
                        .custom_formatter(|v, _| {
                            if v == 0.0 {
                                "auto".to_string()
                            } else {
                                format!("{v}")
                            }
                        }),
                );
                ui.end_row();
            });
        });
    });
}
