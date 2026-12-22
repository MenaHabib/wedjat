// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Console front end for Wedjat.

use wedjat_cli::args;

use args::{Action, Cli};
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use wedjat_core::{SearchEvent, Stats};
use wedjat_report::Exporter;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let action = match args::parse(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("wedjat-cli: {e}");
            return ExitCode::from(2);
        }
    };
    match action {
        Action::Help => {
            println!("{}\n\n{}", wedjat_core::banner(), args::HELP);
            ExitCode::SUCCESS
        }
        Action::Version => {
            println!("{}", wedjat_core::banner());
            ExitCode::SUCCESS
        }
        Action::ListFormats => {
            for f in wedjat_core::DocumentFormat::ALL {
                let note = if f.enabled_by_default() {
                    ""
                } else {
                    "  (off unless --html-text)"
                };
                println!("{:<14} {}{note}", f.id(), f.label());
            }
            println!();
            println!(
                "Archives:  {}",
                wedjat_core::ContainerKind::ARCHIVE_IDS.join(", ")
            );
            println!(
                "Mail:      {}",
                wedjat_core::ContainerKind::MAIL_IDS.join(", ")
            );
            ExitCode::SUCCESS
        }
        Action::ListOcr(configured) => match wedjat_ocr::find_tesseract(configured.as_deref()) {
            Some(exe) => {
                let version = wedjat_ocr::version(&exe).unwrap_or_default();
                println!("{} ({version})", exe.display());
                match wedjat_ocr::languages(&exe) {
                    Ok(langs) => println!("languages: {}", langs.join(" ")),
                    Err(e) => eprintln!("wedjat-cli: {e}"),
                }
                ExitCode::SUCCESS
            }
            None => {
                eprintln!(
                    "wedjat-cli: Tesseract was not found; install it, or give its path with --tesseract"
                );
                ExitCode::from(2)
            }
        },
        Action::ListXslt => {
            for (name, about, _) in wedjat_report::xslt::SAMPLES {
                println!("{name:<20} {about}");
            }
            ExitCode::SUCCESS
        }
        Action::XsltSample(name) => {
            match wedjat_report::xslt::SAMPLES
                .iter()
                .find(|(n, _, _)| *n == name)
            {
                Some((_, _, text)) => {
                    print!("{text}");
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("wedjat-cli: no example stylesheet named '{name}' (see --list-xslt)");
                    ExitCode::from(2)
                }
            }
        }
        Action::Search(cli) => match run(*cli) {
            Ok(stats) if stats.found_files > 0 => ExitCode::SUCCESS,
            Ok(_) => ExitCode::from(1),
            Err(e) => {
                eprintln!("wedjat-cli: {e}");
                ExitCode::from(2)
            }
        },
    }
}

fn run(cli: Cli) -> Result<Stats, String> {
    let writer: Box<dyn Write> = match &cli.output {
        Some(path) => {
            let file = OpenOptions::new()
                .create(true)
                .write(true)
                .append(cli.append)
                .truncate(!cli.append)
                .open(path)
                .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
            Box::new(BufWriter::new(file))
        }
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    let stylesheet = match &cli.xslt {
        Some(p) => Some(
            std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?,
        ),
        None => None,
    };
    let keep_hits = stylesheet.is_some() || cli.copy_to.is_some();
    let mut options = cli.options;
    if let Some(name) = &cli.index {
        let registry = wedjat_index::Registry::load(&wedjat_index::Registry::default_path())?;
        let entries = registry.resolve(name)?;
        let (candidates, problems) =
            wedjat_index::query::candidates_from(&entries, &cli.criteria, &options);
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        wedjat_index::query::options_for(&entries, &mut options);
        options.restrict_to = Some(candidates);
    }
    let search = wedjat_core::start(cli.criteria, options)?;
    let report = cli.export.report;
    // With a stylesheet, results are collected and transformed at the end.
    let (mut exporter, mut writer_for_xslt) = if stylesheet.is_none() {
        (Some(Exporter::new(writer, cli.export.clone())), None)
    } else {
        (None, Some(writer))
    };
    let io_err = |e: io::Error| format!("cannot write results: {e}");
    if let Some(e) = exporter.as_mut() {
        e.begin().map_err(io_err)?;
    }
    let mut hits = Vec::new();
    let mut messages = Vec::new();
    for event in search.events().iter() {
        match event {
            SearchEvent::Found(hit) => {
                if let Some(e) = exporter.as_mut() {
                    e.file(&hit).map_err(io_err)?;
                }
                if keep_hits {
                    hits.push(*hit);
                }
            }
            SearchEvent::Message(m) => {
                if let Some(e) = exporter.as_mut() {
                    e.message(&m).map_err(io_err)?;
                }
                if !cli.quiet && report != wedjat_report::Report::Errors {
                    match &m.path {
                        Some(p) => eprintln!("wedjat-cli: {}: {}", p.display(), m.text),
                        None => eprintln!("wedjat-cli: {}", m.text),
                    }
                }
                if keep_hits {
                    messages.push(m);
                }
            }
            SearchEvent::Finished(stats) => {
                if let Some(e) = exporter.as_mut() {
                    e.finish(&stats).map_err(io_err)?;
                }
                if let (Some(sheet), Some(w)) = (&stylesheet, writer_for_xslt.take()) {
                    wedjat_report::export_with_xslt(
                        w,
                        cli.export.clone(),
                        sheet,
                        &hits,
                        &messages,
                        &stats,
                    )?;
                }
                if let Some(dest) = &cli.copy_to {
                    let summary = wedjat_report::copy::copy_found(
                        &hits,
                        dest,
                        &cli.copy,
                        &AtomicBool::new(false),
                        &AtomicUsize::new(0),
                    );
                    eprintln!(
                        "wedjat-cli: copied {} file(s), skipped {}, {} failed{}",
                        summary.copied,
                        summary.skipped,
                        summary.failed.len(),
                        if summary.folders > 0 {
                            format!(" ({} folder(s) not copied)", summary.folders)
                        } else {
                            String::new()
                        }
                    );
                    for (path, e) in &summary.failed {
                        eprintln!("wedjat-cli: {}: {e}", path.display());
                    }
                }
                if cli.stats {
                    print_stats(&stats);
                }
                return Ok(stats);
            }
        }
    }
    Err("search ended unexpectedly".into())
}

fn print_stats(s: &Stats) {
    eprintln!(
        "found {} item(s) ({} bytes), {} hit(s); searched {} file(s) ({} bytes); checked {}; \
         excluded {} by name, {} by filters, {} by contents; {} error(s); {:.3} s",
        s.found_files,
        s.found_bytes,
        s.hits,
        s.searched_files,
        s.searched_bytes,
        s.checked_files,
        s.excluded_by_name,
        s.excluded_by_filters,
        s.excluded_by_content,
        s.errors,
        s.elapsed.as_secs_f64()
    );
}
