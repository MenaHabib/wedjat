// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Console front end for Wedjat.

/// Prints a line. When nobody reads the output any more (`| head`), it is left out.
macro_rules! say {
    ($($text:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($text)*);
    }};
}

/// The same for the error stream.
macro_rules! warn {
    ($($text:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($text)*);
    }};
}

use wedjat_cli::args;

use args::{Action, Cli};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use wedjat_core::{SearchEvent, Stats};
use wedjat_report::Exporter;

fn main() -> ExitCode {
    let action = match wedjat_cli::arguments().and_then(|argv| args::parse(&argv)) {
        Ok(a) => a,
        Err(e) => {
            warn!("wedjat-cli: {e}");
            return ExitCode::from(2);
        }
    };
    match action {
        Action::Help => {
            say!("{}\n\n{}", wedjat_core::banner(), args::HELP);
            ExitCode::SUCCESS
        }
        Action::Version => {
            say!("{}", wedjat_core::banner());
            ExitCode::SUCCESS
        }
        Action::ListFormats => {
            for f in wedjat_core::DocumentFormat::ALL {
                let note = if f.enabled_by_default() {
                    ""
                } else {
                    "  (off unless --html-text)"
                };
                say!("{:<14} {}{note}", f.id(), f.label());
            }
            say!();
            say!(
                "Archives:  {}",
                wedjat_core::ContainerKind::ARCHIVE_IDS.join(", ")
            );
            say!(
                "Mail:      {}",
                wedjat_core::ContainerKind::MAIL_IDS.join(", ")
            );
            ExitCode::SUCCESS
        }
        Action::ListOcr(configured) => match wedjat_ocr::find_tesseract(configured.as_deref()) {
            Some(exe) => {
                let version = wedjat_ocr::version(&exe).unwrap_or_default();
                say!("{} ({version})", exe.display());
                match wedjat_ocr::languages(&exe) {
                    Ok(langs) => say!("languages: {}", langs.join(" ")),
                    Err(e) => warn!("wedjat-cli: {e}"),
                }
                ExitCode::SUCCESS
            }
            None => {
                warn!(
                    "wedjat-cli: Tesseract was not found; install it, or give its path with --tesseract"
                );
                ExitCode::from(2)
            }
        },
        Action::ListXslt => {
            for (name, about, _) in wedjat_report::xslt::SAMPLES {
                say!("{name:<20} {about}");
            }
            ExitCode::SUCCESS
        }
        Action::XsltSample(name) => {
            match wedjat_report::xslt::SAMPLES
                .iter()
                .find(|(n, _, _)| *n == name)
            {
                Some((_, _, text)) => {
                    say!("{}", text.trim_end());
                    ExitCode::SUCCESS
                }
                None => {
                    warn!("wedjat-cli: no example stylesheet named '{name}' (see --list-xslt)");
                    ExitCode::from(2)
                }
            }
        }
        Action::Search(cli) => match run(*cli) {
            Ok(stats) if stats.found_files > 0 => ExitCode::SUCCESS,
            Ok(_) => ExitCode::from(1),
            Err(e) => {
                if !e.is_empty() {
                    warn!("wedjat-cli: {e}");
                }
                ExitCode::from(2)
            }
        },
    }
}

/// Results on their way to a file. They are kept in a temporary file until the search ends:
/// the output file may be one of the files searched, and a failed search leaves it alone.
struct Spool {
    temp: PathBuf,
    target: PathBuf,
    append: bool,
}

impl Spool {
    /// Prepares writing to `target`. Pipes and devices are written to directly.
    fn open(target: &Path, append: bool) -> Result<(Box<dyn Write>, Option<Spool>), String> {
        let cannot = |e: io::Error| format!("cannot write {}: {e}", target.display());
        match std::fs::metadata(target) {
            Ok(m) if m.is_dir() => return Err(format!("{} is a folder", target.display())),
            Ok(m) if !m.is_file() => {
                let file = OpenOptions::new()
                    .write(true)
                    .open(target)
                    .map_err(cannot)?;
                return Ok((Box::new(BufWriter::new(file)), None));
            }
            Ok(_) => {
                // Find out now, not after a long search.
                OpenOptions::new()
                    .append(true)
                    .open(target)
                    .map_err(cannot)?;
            }
            Err(_) => {
                let folder = target
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                if !folder.is_dir() {
                    return Err(format!(
                        "cannot write {}: there is no folder {}",
                        target.display(),
                        folder.display()
                    ));
                }
            }
        }
        let temp = wedjat_core::paths::private_temp_dir()?.join("output");
        let file = File::create(&temp).map_err(|e| format!("{}: {e}", temp.display()))?;
        Ok((
            Box::new(BufWriter::new(file)),
            Some(Spool {
                temp,
                target: target.to_path_buf(),
                append,
            }),
        ))
    }

    /// Puts the finished results in the output file.
    fn deliver(&self) -> Result<(), String> {
        let copy = || -> io::Result<()> {
            let mut from = File::open(&self.temp)?;
            let mut to = OpenOptions::new()
                .create(true)
                .write(true)
                .append(self.append)
                .truncate(!self.append)
                .open(&self.target)?;
            io::copy(&mut from, &mut to)?;
            Ok(())
        };
        copy().map_err(|e| format!("cannot write {}: {e}", self.target.display()))
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.temp);
        if let Some(folder) = self.temp.parent() {
            // Only goes when it is empty.
            let _ = std::fs::remove_dir(folder);
        }
    }
}

fn run(cli: Cli) -> Result<Stats, String> {
    let (writer, spool) = match &cli.output {
        Some(path) => Spool::open(path, cli.append)?,
        None => (
            Box::new(BufWriter::new(io::stdout().lock())) as Box<dyn Write>,
            None,
        ),
    };
    let stylesheet = match &cli.xslt {
        Some(p) => Some(
            std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?,
        ),
        None => None,
    };
    let keep_hits = stylesheet.is_some() || cli.copy_to.is_some();
    let search = wedjat_cli::start(
        cli.criteria,
        cli.options,
        cli.index.as_deref(),
        cli.index_check_all,
    )?;
    let report = cli.export.report;
    // With a stylesheet, results are collected and transformed at the end.
    let (mut exporter, mut writer_for_xslt) = if stylesheet.is_none() {
        (Some(Exporter::new(writer, cli.export.clone())), None)
    } else {
        (None, Some(writer))
    };
    // Nobody reads the output any more: stop without a message.
    let io_err = |e: io::Error| match e.kind() {
        io::ErrorKind::BrokenPipe => String::new(),
        _ => format!("cannot write results: {e}"),
    };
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
                        Some(p) => warn!("wedjat-cli: {}: {}", p.display(), m.text),
                        None => warn!("wedjat-cli: {}", m.text),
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
                if let Some(s) = &spool {
                    s.deliver()?;
                }
                if let Some(dest) = &cli.copy_to {
                    let summary = wedjat_report::copy::copy_found(
                        &hits,
                        dest,
                        &cli.copy,
                        &AtomicBool::new(false),
                        &AtomicUsize::new(0),
                    );
                    warn!(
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
                        warn!("wedjat-cli: {}: {e}", path.display());
                    }
                    if !summary.failed.is_empty() {
                        return Err("not all files were copied".into());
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
    warn!(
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
