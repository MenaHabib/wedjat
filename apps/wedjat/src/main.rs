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

mod app;
mod assistant;
mod columns;
mod favourites;
mod form;
mod format;
mod history;
mod platform;
mod saved;
mod settings;
mod syntax;
mod tab;
mod theme;
mod ui_criteria;
mod ui_detail;
mod ui_index;
mod ui_output;
mod ui_results;
mod viewer;
mod widgets;

/// Values given on the command line: `wedjat [--name EXPR] [--text EXPR] [--start] [LOCATION]...`.
#[derive(Debug, Default, Clone)]
pub struct Startup {
    pub name: Option<String>,
    pub text: Option<String>,
    pub locations: Vec<String>,
    pub start: bool,
}

fn parse_startup() -> Startup {
    let mut s = Startup::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--name" | "-n" => s.name = args.next(),
            "--text" | "-t" => s.text = args.next(),
            "--start" => s.start = true,
            _ => s.locations.push(a),
        }
    }
    s
}

fn native_options(renderer: eframe::Renderer) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Wedjat")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([760.0, 480.0]),
        renderer,
        ..Default::default()
    }
}

fn run(renderer: eframe::Renderer, startup: Startup) -> eframe::Result {
    eframe::run_native(
        "Wedjat",
        native_options(renderer),
        Box::new(move |cc| Ok(Box::new(app::WedjatApp::new(cc, startup)))),
    )
}

fn main() -> eframe::Result {
    let startup = parse_startup();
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
