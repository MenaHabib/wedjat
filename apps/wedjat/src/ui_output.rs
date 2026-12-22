// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Getting results out: the Export dialog (clipboard or file, built-in formats or an XSLT
//! stylesheet), printing through the system browser, and copying found files. The work is
//! done in the background.

use crate::background::Done;
use crate::platform;
use egui::{ComboBox, RichText, Ui};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use wedjat_core::{FileHit, Message, Stats};
use wedjat_report::copy::{CopyOptions, CopySummary, Destination, Duplicates, Structure};
use wedjat_report::{ExportOptions, Field, Format, Layout, OutputEncoding, Report};

/// The results an export or copy works on (shared with the tab, not copied).
pub struct Results {
    pub hits: Vec<Arc<FileHit>>,
    pub messages: Vec<Message>,
    pub stats: Stats,
    pub containers: wedjat_core::ContainerOptions,
}

/// How many results there are to export or copy.
#[derive(Clone, Copy)]
pub struct Counts {
    pub shown: usize,
    pub selected: usize,
}

/// Where an export goes.
pub enum Target {
    Clipboard,
    File(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Builtin(Format),
    Xslt,
}

/// State of the Export dialog.
#[derive(Clone)]
pub struct ExportUi {
    pub open: bool,
    report: Report,
    kind: Kind,
    xslt: String,
    layout: Layout,
    encoding: OutputEncoding,
    columns: Vec<Field>,
    header: bool,
    surrounding: bool,
    pub selected_only: bool,
    pub status: Option<String>,
}

impl Default for ExportUi {
    fn default() -> Self {
        ExportUi {
            open: false,
            report: Report::Lines,
            kind: Kind::Builtin(Format::Html),
            xslt: String::new(),
            layout: Layout::Grouped,
            encoding: OutputEncoding::Utf8,
            columns: Field::DEFAULT.to_vec(),
            header: true,
            surrounding: false,
            selected_only: false,
            status: None,
        }
    }
}

fn format_label(f: Format) -> &'static str {
    match f {
        Format::Text => "Text",
        Format::Csv => "CSV (spreadsheets)",
        Format::Tsv => "Tab-separated, grouped",
        Format::TsvTable => "Tab-separated table",
        Format::Xml => "XML",
        Format::Html => "HTML",
    }
}

fn extension(f: Format) -> &'static str {
    match f {
        Format::Text => "txt",
        Format::Csv => "csv",
        Format::Tsv | Format::TsvTable => "tsv",
        Format::Xml => "xml",
        Format::Html => "html",
    }
}

fn report_label(r: Report) -> &'static str {
    match r {
        Report::Files => "Found files",
        Report::Lines => "Files with matching lines",
        Report::Terms => "Term statistics",
        Report::TermsByFile => "Term statistics per file",
        Report::Errors => "Errors and warnings",
    }
}

impl ExportUi {
    fn options(&self, format: Format) -> ExportOptions {
        ExportOptions {
            format,
            report: self.report,
            layout: self.layout,
            encoding: self.encoding,
            max_lines: None,
            surrounding: self.surrounding,
            columns: self.columns.clone(),
            header: self.header,
            auto_print: false,
        }
    }

    /// Exports the results with these settings.
    pub fn export(&self, r: &Results, target: &Target) -> Result<Done, String> {
        match target {
            Target::Clipboard => {
                let bytes = self.render(r, Some(OutputEncoding::Utf8))?;
                Ok(Done {
                    notice: "Copied to the clipboard".into(),
                    clipboard: Some(String::from_utf8_lossy(&bytes).into_owned()),
                })
            }
            Target::File(path) => {
                wedjat_core::paths::write_atomic(path, &self.render(r, None)?)?;
                Ok(Done::say(format!("Saved {}", path.display())))
            }
        }
    }

    fn render(&self, r: &Results, encoding: Option<OutputEncoding>) -> Result<Vec<u8>, String> {
        match self.kind {
            Kind::Builtin(format) => {
                let mut opts = self.options(format);
                if let Some(e) = encoding {
                    opts.encoding = e;
                }
                wedjat_report::export_all(Vec::new(), opts, &r.hits, &r.messages, &r.stats)
                    .map_err(|e| e.to_string())
            }
            Kind::Xslt => {
                let sheet = std::fs::read_to_string(self.xslt.trim())
                    .map_err(|e| format!("{}: {e}", self.xslt.trim()))?;
                let mut opts = self.options(Format::Xml);
                if let Some(e) = encoding {
                    opts.encoding = e;
                }
                wedjat_report::export_with_xslt(
                    Vec::new(),
                    opts,
                    &sheet,
                    &r.hits,
                    &r.messages,
                    &r.stats,
                )
            }
        }
    }
}

/// Prints the results: writes an HTML report that opens the print dialog (with preview) in the
/// system browser.
pub fn print(r: &Results, report: Report) -> Result<Done, String> {
    let opts = ExportOptions {
        format: Format::Html,
        report,
        auto_print: true,
        columns: Field::DEFAULT.to_vec(),
        ..ExportOptions::default()
    };
    let bytes = wedjat_report::export_all(Vec::new(), opts, &r.hits, &r.messages, &r.stats)
        .map_err(|e| e.to_string())?;
    let path = wedjat_core::paths::private_temp_dir()?.join("print.html");
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    platform::open(&path)?;
    Ok(Done::say(format!(
        "Opened the print view in your browser ({})",
        path.display()
    )))
}

/// Draws the Export dialog; returns where to export to when the user asks for it.
pub fn export_window(
    ctx: &egui::Context,
    ui_state: &mut ExportUi,
    counts: Counts,
    busy: bool,
) -> Option<Target> {
    if !ui_state.open {
        return None;
    }
    let mut open = true;
    let mut target = None;
    egui::Window::new("Export results")
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .show(ctx, |ui| {
            target = crate::widgets::scrolled(ui, |ui| export_body(ui, ui_state, counts, busy));
        });
    ui_state.open = open;
    target
}

fn export_body(ui: &mut Ui, s: &mut ExportUi, counts: Counts, busy: bool) -> Option<Target> {
    let mut target = None;
    egui::Grid::new("export_grid")
        .num_columns(2)
        .spacing([14.0, 8.0])
        .show(ui, |ui| {
            ui.label("Report");
            ComboBox::from_id_salt("export_report")
                .selected_text(report_label(s.report))
                .width(240.0)
                .show_ui(ui, |ui| {
                    for rep in [
                        Report::Files,
                        Report::Lines,
                        Report::Terms,
                        Report::TermsByFile,
                        Report::Errors,
                    ] {
                        ui.selectable_value(&mut s.report, rep, report_label(rep));
                    }
                });
            ui.end_row();
            ui.label("Format");
            let current = match s.kind {
                Kind::Builtin(f) => format_label(f),
                Kind::Xslt => "XSLT stylesheet…",
            };
            ComboBox::from_id_salt("export_format")
                .selected_text(current)
                .width(240.0)
                .show_ui(ui, |ui| {
                    for f in [
                        Format::Html,
                        Format::Csv,
                        Format::Text,
                        Format::TsvTable,
                        Format::Tsv,
                        Format::Xml,
                    ] {
                        ui.selectable_value(&mut s.kind, Kind::Builtin(f), format_label(f));
                    }
                    ui.selectable_value(&mut s.kind, Kind::Xslt, "XSLT stylesheet…");
                });
            ui.end_row();
            if s.kind == Kind::Xslt {
                ui.label("Stylesheet");
                ui.horizontal(|ui| {
                    ui.add(crate::widgets::field(&mut s.xslt).desired_width(200.0));
                    if ui.button("Browse…").clicked()
                        && let Some(p) = rfd::FileDialog::new()
                            .add_filter("XSLT stylesheet", &["xsl", "xslt"])
                            .pick_file()
                    {
                        s.xslt = p.display().to_string();
                    }
                    ui.menu_button("Examples", |ui| {
                        for (name, about, text) in wedjat_report::xslt::SAMPLES {
                            if ui.button(name).on_hover_text(about).clicked() {
                                if let Some(p) = rfd::FileDialog::new()
                                    .set_title("Save example stylesheet")
                                    .set_file_name(name)
                                    .save_file()
                                {
                                    match std::fs::write(&p, text) {
                                        Ok(()) => {
                                            s.xslt = p.display().to_string();
                                            s.status = Some(format!("Saved {}", p.display()));
                                        }
                                        Err(e) => s.status = Some(format!("⚠ {e}")),
                                    }
                                }
                                ui.close();
                            }
                        }
                    });
                });
                ui.end_row();
            }
            if s.kind == Kind::Builtin(Format::Text) {
                ui.label("Layout");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut s.layout, Layout::Grouped, "Grouped by file");
                    ui.radio_value(&mut s.layout, Layout::Rows, "One row per line");
                });
                ui.end_row();
            }
            ui.label("Encoding");
            ComboBox::from_id_salt("export_encoding")
                .selected_text(match s.encoding {
                    OutputEncoding::Utf8 => "UTF-8",
                    OutputEncoding::Utf8Bom => "UTF-8 with BOM",
                    OutputEncoding::Utf16Le => "UTF-16 LE",
                    OutputEncoding::Utf16Be => "UTF-16 BE",
                    OutputEncoding::Ascii => "ASCII",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.encoding, OutputEncoding::Utf8, "UTF-8");
                    ui.selectable_value(&mut s.encoding, OutputEncoding::Utf8Bom, "UTF-8 with BOM");
                    ui.selectable_value(&mut s.encoding, OutputEncoding::Utf16Le, "UTF-16 LE");
                    ui.selectable_value(&mut s.encoding, OutputEncoding::Utf16Be, "UTF-16 BE");
                    ui.selectable_value(&mut s.encoding, OutputEncoding::Ascii, "ASCII");
                });
            ui.end_row();
            crate::widgets::row_label(ui, "Columns");
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.set_max_width(320.0);
                    for f in Field::ALL {
                        let mut on = s.columns.contains(&f);
                        if ui.checkbox(&mut on, f.label()).changed() {
                            if on {
                                // Keep the order of Field::ALL.
                                s.columns.push(f);
                                s.columns
                                    .sort_by_key(|c| Field::ALL.iter().position(|x| x == c));
                            } else {
                                s.columns.retain(|c| *c != f);
                            }
                        }
                    }
                });
                ui.checkbox(&mut s.header, "Column headers");
            });
            ui.end_row();
            crate::widgets::row_label(ui, "Include");
            ui.vertical(|ui| {
                ui.checkbox(&mut s.surrounding, "Surrounding lines (text format)");
                ui.add_enabled(
                    counts.selected > 0,
                    egui::Checkbox::new(
                        &mut s.selected_only,
                        format!("Only the {} selected", counts.selected),
                    ),
                );
            });
            ui.end_row();
        });
    if counts.selected == 0 {
        s.selected_only = false;
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy, crate::theme::primary_button("💾 Save to file…"))
            .clicked()
        {
            let ext = match s.kind {
                Kind::Builtin(f) => extension(f),
                Kind::Xslt => "html",
            };
            if let Some(path) = rfd::FileDialog::new()
                .set_title("Export results")
                .set_file_name(format!("results.{ext}"))
                .save_file()
            {
                target = Some(Target::File(path));
            }
        }
        if ui
            .add_enabled(!busy, egui::Button::new("📋 Copy to clipboard"))
            .clicked()
        {
            target = Some(Target::Clipboard);
        }
        if busy {
            ui.spinner();
        }
    });
    if let Some(st) = &s.status {
        ui.label(RichText::new(st).small());
    }
    target
}

/// A copy running in the background.
pub struct CopyJob {
    handle: Option<JoinHandle<CopySummary>>,
    cancel: Arc<AtomicBool>,
    pub done: Arc<AtomicUsize>,
    pub total: usize,
}

impl CopyJob {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Copies in the background.
    pub fn start(r: Results, dest: Destination, mut opts: CopyOptions) -> Self {
        opts.containers = r.containers;
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicUsize::new(0));
        let total = r.hits.len();
        let (c, d) = (cancel.clone(), done.clone());
        let handle = std::thread::spawn(move || {
            wedjat_report::copy::copy_found(&r.hits, &dest, &opts, &c, &d)
        });
        CopyJob {
            handle: Some(handle),
            cancel,
            done,
            total,
        }
    }

    /// The outcome once the copy has finished.
    pub fn poll(&mut self) -> Option<Result<CopySummary, String>> {
        let handle = self.handle.take_if(|h| h.is_finished())?;
        Some(
            handle
                .join()
                .map_err(|_| "copying stopped unexpectedly".into()),
        )
    }
}

/// State of the Copy dialog.
#[derive(Default)]
pub struct CopyUi {
    pub open: bool,
    dest: String,
    zip: bool,
    opts: CopyOptions,
    pub selected_only: bool,
}

/// Describes a finished copy for the status bar.
pub fn describe(s: &CopySummary) -> String {
    let mut text = format!("Copied {} file(s)", s.copied);
    if s.skipped > 0 {
        text.push_str(&format!(", skipped {}", s.skipped));
    }
    if s.folders > 0 {
        text.push_str(&format!(", {} folder(s) not copied", s.folders));
    }
    if !s.failed.is_empty() {
        let (p, e) = &s.failed[0];
        text.push_str(&format!(
            ", {} failed (first: {}: {e})",
            s.failed.len(),
            p.display()
        ));
    }
    if s.cancelled {
        text.push_str(" — stopped");
    }
    text
}

/// Draws the Copy dialog; returns what to do when the user presses Copy.
pub fn copy_window(
    ctx: &egui::Context,
    s: &mut CopyUi,
    counts: Counts,
) -> Option<(Destination, CopyOptions)> {
    if !s.open {
        return None;
    }
    let mut open = true;
    let mut job = None;
    egui::Window::new("Copy found files")
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .show(ctx, |ui| {
            crate::widgets::scrolled(ui, |ui| {
                egui::Grid::new("copy_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        crate::widgets::row_label(ui, "Copy into");
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut s.zip, false, "A folder");
                                ui.radio_value(&mut s.zip, true, "A ZIP file");
                            });
                            ui.horizontal(|ui| {
                                ui.add(crate::widgets::field(&mut s.dest).desired_width(240.0));
                                if ui.button("Browse…").clicked() {
                                    let picked = if s.zip {
                                        rfd::FileDialog::new()
                                            .add_filter("ZIP file", &["zip"])
                                            .set_file_name("found.zip")
                                            .save_file()
                                    } else {
                                        rfd::FileDialog::new().pick_folder()
                                    };
                                    if let Some(p) = picked {
                                        s.dest = p.display().to_string();
                                    }
                                }
                            });
                        });
                        ui.end_row();
                        crate::widgets::row_label(ui, "Folders");
                        ui.vertical(|ui| {
                            ui.radio_value(
                                &mut s.opts.structure,
                                Structure::Flat,
                                "All files directly in the destination",
                            );
                            ui.radio_value(
                                &mut s.opts.structure,
                                Structure::FromCommonFolder,
                                "Keep folders below the folder they share",
                            );
                            ui.radio_value(
                                &mut s.opts.structure,
                                Structure::FullPath,
                                "Keep the whole folder path",
                            );
                        });
                        ui.end_row();
                        crate::widgets::row_label(ui, "Same name");
                        ui.vertical(|ui| {
                            ui.radio_value(
                                &mut s.opts.duplicates,
                                Duplicates::Number,
                                "Add a number",
                            );
                            ui.radio_value(
                                &mut s.opts.duplicates,
                                Duplicates::Overwrite,
                                "Replace (folders only)",
                            );
                            ui.radio_value(&mut s.opts.duplicates, Duplicates::Skip, "Skip");
                        });
                        ui.end_row();
                        crate::widgets::row_label(ui, "Options");
                        ui.vertical(|ui| {
                            ui.checkbox(&mut s.opts.keep_times, "Keep file times");
                            ui.checkbox(&mut s.opts.keep_read_only, "Keep the read-only flag");
                            if cfg!(windows) {
                                ui.checkbox(
                                    &mut s.opts.keep_attributes,
                                    "Keep the hidden, system and archive attributes",
                                );
                            }
                            ui.checkbox(
                                &mut s.opts.container_files,
                                "For items inside archives or mail, copy the archive or mail file",
                            );
                            ui.add_enabled(
                                counts.selected > 0,
                                egui::Checkbox::new(
                                    &mut s.selected_only,
                                    format!("Only the {} selected", counts.selected),
                                ),
                            );
                        });
                        ui.end_row();
                    });
                if counts.selected == 0 {
                    s.selected_only = false;
                }
                let items = if s.selected_only {
                    counts.selected
                } else {
                    counts.shown
                };
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let ready = !s.dest.trim().is_empty() && items > 0;
                    if ui
                        .add_enabled(
                            ready,
                            crate::theme::primary_button(&format!("Copy {items} item(s)")),
                        )
                        .clicked()
                    {
                        let mut path = PathBuf::from(s.dest.trim());
                        if s.zip
                            && path
                                .extension()
                                .is_none_or(|e| !e.eq_ignore_ascii_case("zip"))
                        {
                            path.set_extension("zip");
                        }
                        let dest = if s.zip {
                            Destination::Zip(path)
                        } else {
                            Destination::Folder(path)
                        };
                        job = Some((dest, s.opts.clone()));
                    }
                });
            })
        });
    s.open = open && job.is_none();
    job
}
