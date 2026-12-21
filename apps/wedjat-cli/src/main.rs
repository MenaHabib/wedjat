// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Console front end for Wedjat.

mod args;

use args::{Action, Cli};
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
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
    let search = wedjat_core::start(cli.criteria, cli.options)?;
    let mut exporter = Exporter::new(writer, cli.export);
    let io_err = |e: io::Error| format!("cannot write results: {e}");
    exporter.begin().map_err(io_err)?;
    for event in search.events().iter() {
        match event {
            SearchEvent::Found(hit) => exporter.file(&hit).map_err(io_err)?,
            SearchEvent::Message(m) => {
                exporter.message(&m).map_err(io_err)?;
                if !cli.quiet && cli.export.report != wedjat_report::Report::Errors {
                    match &m.path {
                        Some(p) => eprintln!("wedjat-cli: {}: {}", p.display(), m.text),
                        None => eprintln!("wedjat-cli: {}", m.text),
                    }
                }
            }
            SearchEvent::Finished(stats) => {
                exporter.finish(&stats).map_err(io_err)?;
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
