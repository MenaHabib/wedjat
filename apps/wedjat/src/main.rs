// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Wedjat desktop app.

// Do not open a console window next to the app on Windows release builds.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod alerts;
mod app;
mod assistant;
mod background;
mod columns;
mod favourites;
mod form;
mod format;
mod history;
mod icon;
#[cfg(target_os = "macos")]
mod mac_open;
mod native;
mod pages;
mod platform;
mod saved;
mod settings;
mod shell;
mod single;
mod syntax;
mod tab;
mod theme;
mod ui_criteria;
mod ui_date;
mod ui_detail;
mod ui_index;
mod ui_output;
mod ui_results;
mod updates;
mod viewer;
mod widgets;

/// Values given on the command line: `wedjat [--name EXPR] [--text EXPR] [--start] [LOCATION]...`.
#[derive(Debug, Default, Clone)]
pub struct Startup {
    pub name: Option<String>,
    pub text: Option<String>,
    pub locations: Vec<String>,
    pub start: bool,
    /// A saved search, tab or workspace to open.
    pub open: Option<std::path::PathBuf>,
    /// The installer could not renew Wedjat, and started it again.
    pub update_failed: bool,
}

/// Reads the start-up values; relative locations are taken relative to `cwd`. Each location is
/// one argument, and is quoted here where a list of locations needs it.
pub fn parse_startup(args: &[String], cwd: &std::path::Path) -> Startup {
    let mut s = Startup::default();
    let mut args = args.iter().cloned();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--name" | "-n" => s.name = args.next(),
            "--text" | "-t" => s.text = args.next(),
            "--start" => s.start = true,
            "--update-failed" => s.update_failed = true,
            "--open" => s.open = args.next().map(|p| cwd.join(p)),
            _ => {
                // Explorer gives a drive as "C:\", whose last quote then counts as escaped.
                let a = match a.strip_suffix('"') {
                    Some(drive) if cfg!(windows) => format!("{drive}\\"),
                    _ => a,
                };
                let quoted = wedjat_expr::locations::quote(&a);
                s.locations
                    .push(wedjat_expr::locations::make_absolute(&quoted, cwd));
            }
        }
    }
    s
}

fn native_options(renderer: eframe::Renderer) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Wedjat")
            .with_icon(icon::window())
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([760.0, 480.0]),
        renderer,
        persistence_path: wedjat_core::paths::app_settings_file(),
        ..Default::default()
    }
}

fn run(renderer: eframe::Renderer, startup: Startup) -> eframe::Result {
    eframe::run_native(
        "Wedjat",
        native_options(renderer),
        Box::new(move |cc| {
            #[cfg(windows)]
            icon::set_window_icons(cc);
            Ok(Box::new(app::WedjatApp::new(cc, startup)))
        }),
    )
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // Used by installers: add or remove the file manager menu entries and file types.
    for (flag, action) in [
        (
            "--install-shell",
            shell::install as fn() -> Result<String, String>,
        ),
        ("--uninstall-shell", shell::uninstall),
    ] {
        if args.iter().any(|a| a == flag) {
            match action() {
                Ok(m) => println!("{m}"),
                Err(e) => {
                    eprintln!("wedjat: {e}");
                    std::process::exit(1);
                }
            }
            return Ok(());
        }
    }
    // Used for building Linux packages (see packaging/linux).
    #[cfg(not(any(windows, target_os = "macos")))]
    if let Some(i) = args.iter().position(|a| a == "--write-package-files") {
        let Some(share) = args.get(i + 1) else {
            eprintln!("wedjat: --write-package-files needs a folder");
            std::process::exit(2);
        };
        if let Err(e) = shell::write_package(std::path::Path::new(share)) {
            eprintln!("wedjat: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if single::enabled() && single::hand_off(&args) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    mac_open::listen();
    let startup = parse_startup(&args, &std::env::current_dir().unwrap_or_default());
    // The GPU renderer is preferred; fall back to OpenGL where it cannot start (virtual
    // machines, remote desktops, old drivers).
    match run(eframe::Renderer::Wgpu, startup.clone()) {
        Err(e) => {
            eprintln!("wedjat: GPU renderer unavailable ({e}); using OpenGL");
            run(eframe::Renderer::Glow, startup)
        }
        ok => ok,
    }
}
