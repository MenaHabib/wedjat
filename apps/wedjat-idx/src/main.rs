// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! `wedjat-idx`: creates, updates and searches Wedjat indexes from the command line, for
//! scripts and for the operating system's task scheduler.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use wedjat_core::{ExprType, SearchCriteria, SearchEvent, SearchOptions};
use wedjat_index::{
    Group, IndexDef, IndexEntry, PathMap, Registry, UpdateMode, UpdateSummary, WedjatIndex,
};

const HELP: &str = "\
Usage: wedjat-idx COMMAND [ARGUMENTS]

Commands
  create NAME LOCATIONS     Create an index of LOCATIONS (same syntax as searches) and fill it
      --dir <DIR>           Where to keep the index (default: Wedjat's data folder)
      --names <PATTERNS>    Only files matching these names, e.g. *.pdf;*.docx
      --names-only          Index names, sizes and dates only, not the words in files
      --store-text          Keep a copy of each file's text in the index
      --max-size <SIZE>     Larger files are indexed by name only (default 100MB)
      --no-archives         Do not index the contents of archives
      --no-email            Do not index the contents of mail files
      --ocr                 Recognise text in pictures and scanned PDFs (needs Tesseract)
      --ocr-lang <LIST>     Tesseract languages, e.g. eng+deu
      --no-update           Create the index without filling it
  update NAME|GROUP         Read new and changed files
      --rebuild             Start from an empty index
  recreate NAME|GROUP       Same as update --rebuild
  list                      List indexes and groups
  info NAME                 Show an index's settings and state
  addref NAME DIR           Add an index kept elsewhere (searched, never updated from here)
      --map <FROM=TO>       Rewrite stored paths starting with FROM (repeatable)
  remove NAME               Forget an index or group (its files are kept)
  delete NAME               Delete an index's files and forget it
  group NAME INDEX...       Create or replace a group of indexes
  search NAME|GROUP TEXT    Search with an index; prints the matching files
      --name <PATTERNS>     File-name patterns
      --in <LOCATIONS>      Search only these locations (default: the index's)
      --type <T>            boolean (default), word, plain
  -l, --lines               Also print matching lines
      --quick               Ranked results straight from the index, without checking files
  watch NAME                Keep an index up to date until stopped (Ctrl+C)

Options
  -h, --help                Show this help
  -V, --version             Show the version
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("wedjat-idx: {e}");
            ExitCode::from(2)
        }
    }
}

struct Args {
    positional: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

const WITH_VALUE: &[&str] = &[
    "dir", "names", "max-size", "map", "name", "in", "type", "ocr-lang",
];

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        positional: Vec::new(),
        flags: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (long.to_string(), None),
            };
            let value = if WITH_VALUE.contains(&name.as_str()) {
                Some(match inline {
                    Some(v) => v,
                    None => it
                        .next()
                        .cloned()
                        .ok_or(format!("--{name} needs a value"))?,
                })
            } else {
                None
            };
            a.flags.push((name, value));
        } else if arg == "-l" {
            a.flags.push(("lines".into(), None));
        } else if arg == "-h" {
            a.flags.push(("help".into(), None));
        } else if arg == "-V" {
            a.flags.push(("version".into(), None));
        } else {
            a.positional.push(arg.clone());
        }
    }
    Ok(a)
}

impl Args {
    fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == name)
    }
    fn value(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .and_then(|(_, v)| v.as_deref())
    }
    fn values(&self, name: &str) -> Vec<&str> {
        self.flags
            .iter()
            .filter(|(n, _)| n == name)
            .filter_map(|(_, v)| v.as_deref())
            .collect()
    }
    fn arg(&self, i: usize, what: &str) -> Result<&str, String> {
        self.positional
            .get(i)
            .map(String::as_str)
            .ok_or(format!("missing {what} (see --help)"))
    }
}

fn run(raw: &[String]) -> Result<ExitCode, String> {
    let a = parse(raw)?;
    if a.has("help") || raw.is_empty() {
        println!("{}\n\n{HELP}", wedjat_core::banner());
        return Ok(ExitCode::SUCCESS);
    }
    if a.has("version") {
        println!("{}", wedjat_core::banner());
        return Ok(ExitCode::SUCCESS);
    }
    let reg_path = Registry::default_path();
    let mut reg = Registry::load(&reg_path)?;
    let command = a.arg(0, "command")?;
    match command {
        "create" => {
            let name = a.arg(1, "index name")?.to_string();
            let locations = a.arg(2, "locations")?.to_string();
            let dir = a
                .value("dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| Registry::default_index_dir(&name));
            let mut def = IndexDef {
                name: name.clone(),
                locations: absolute_locations(&locations),
                file_names: a.value("names").unwrap_or("").to_string(),
                content: !a.has("names-only"),
                store_text: a.has("store-text"),
                ..IndexDef::default()
            };
            if let Some(s) = a.value("max-size") {
                def.max_file_bytes = wedjat_expr_size(s)?;
            }
            def.containers.archives = !a.has("no-archives");
            def.containers.mail = !a.has("no-email");
            if a.has("ocr") || a.has("ocr-lang") {
                def.documents.ocr.enabled = true;
                def.documents.ocr.languages = a
                    .value("ocr-lang")
                    .unwrap_or("")
                    .split(['+', ','])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            reg.add(IndexEntry {
                name: name.clone(),
                dir: dir.clone(),
                ..IndexEntry::default()
            })?;
            let mut ix = WedjatIndex::create(&dir, def)?;
            reg.save(&reg_path)?;
            println!("created index '{name}' in {}", dir.display());
            if !a.has("no-update") {
                let s = update(&mut ix, UpdateMode::Incremental)?;
                print_summary(&name, &s);
            }
        }
        "update" | "recreate" => {
            let mode = if command == "recreate" || a.has("rebuild") {
                UpdateMode::Rebuild
            } else {
                UpdateMode::Incremental
            };
            for e in reg.resolve(a.arg(1, "index name")?)? {
                if e.reference {
                    println!(
                        "'{}' is a reference to an index kept elsewhere; skipped",
                        e.name
                    );
                    continue;
                }
                let mut ix = WedjatIndex::open(&e.dir)?;
                let s = update(&mut ix, mode)?;
                print_summary(&e.name, &s);
            }
        }
        "list" => {
            if reg.indexes.is_empty() {
                println!("no indexes (create one with: wedjat-idx create NAME LOCATIONS)");
            }
            for e in &reg.indexes {
                match WedjatIndex::open(&e.dir) {
                    Ok(ix) => {
                        let st = ix.status();
                        println!(
                            "{:<16} {:>9} items {:>10}  updated {}{}  {}",
                            e.name,
                            ix.item_count(),
                            human(ix.size_on_disk()),
                            st.last_update
                                .map(|t| wedjat_report::format_time(Some(t)))
                                .unwrap_or_else(|| "never".into()),
                            if e.reference { "  (reference)" } else { "" },
                            e.dir.display()
                        );
                    }
                    Err(err) => println!("{:<16} unavailable: {err}", e.name),
                }
            }
            for g in &reg.groups {
                println!("{:<16} group: {}", g.name, g.members.join(", "));
            }
        }
        "info" => {
            let e = reg
                .find(a.arg(1, "index name")?)
                .ok_or("no such index")?
                .clone();
            let ix = WedjatIndex::open(&e.dir)?;
            let st = ix.status();
            println!("name:        {}", e.name);
            println!("folder:      {}", e.dir.display());
            println!("locations:   {}", ix.def.locations);
            println!(
                "file names:  {}",
                if ix.def.file_names.is_empty() {
                    "all"
                } else {
                    &ix.def.file_names
                }
            );
            println!(
                "words:       {}",
                if ix.def.content { "yes" } else { "names only" }
            );
            println!(
                "stored text: {}",
                if ix.def.store_text { "yes" } else { "no" }
            );
            println!("items:       {}", ix.item_count());
            println!("size:        {}", human(ix.size_on_disk()));
            println!(
                "updated:     {} ({} ms, {} problem(s))",
                st.last_update
                    .map(|t| wedjat_report::format_time(Some(t)))
                    .unwrap_or_else(|| "never".into()),
                st.last_duration_ms,
                st.errors
            );
            if let Some(err) = st.last_error {
                println!("first problem: {err}");
            }
            if e.reference {
                println!("reference:   yes (updated elsewhere)");
                for m in &e.path_map {
                    println!("path map:    {} -> {}", m.from, m.to);
                }
            }
        }
        "addref" => {
            let name = a.arg(1, "index name")?.to_string();
            let dir = PathBuf::from(a.arg(2, "index folder")?);
            WedjatIndex::open(&dir)?;
            let path_map = a
                .values("map")
                .iter()
                .map(|m| {
                    m.split_once('=')
                        .map(|(f, t)| PathMap {
                            from: f.to_string(),
                            to: t.to_string(),
                        })
                        .ok_or(format!("--map needs FROM=TO, got '{m}'"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            reg.add(IndexEntry {
                name: name.clone(),
                dir,
                reference: true,
                path_map,
            })?;
            reg.save(&reg_path)?;
            println!("added reference '{name}'");
        }
        "remove" => {
            let name = a.arg(1, "index or group name")?;
            if reg.remove(name).is_some() {
                println!("forgot index '{name}' (its files were kept)");
            } else if let Some(pos) = reg
                .groups
                .iter()
                .position(|g| g.name.eq_ignore_ascii_case(name))
            {
                reg.groups.remove(pos);
                println!("removed group '{name}'");
            } else {
                return Err(format!("no index or group named '{name}'"));
            }
            reg.save(&reg_path)?;
        }
        "delete" => {
            let name = a.arg(1, "index name")?;
            let e = reg.find(name).ok_or("no such index")?.clone();
            if e.reference {
                return Err(format!(
                    "'{name}' is a reference to an index kept elsewhere; use remove to forget it"
                ));
            }
            wedjat_index::delete_index_files(&e.dir)?;
            reg.remove(name);
            reg.save(&reg_path)?;
            println!("deleted index '{name}'");
        }
        "group" => {
            let name = a.arg(1, "group name")?.to_string();
            let members: Vec<String> = a.positional[2..].to_vec();
            if members.is_empty() {
                return Err("a group needs at least one index".into());
            }
            for m in &members {
                reg.find(m).ok_or(format!("no index named '{m}'"))?;
            }
            if reg.find(&name).is_some() {
                return Err(format!("the name '{name}' is used by an index"));
            }
            reg.groups.retain(|g| !g.name.eq_ignore_ascii_case(&name));
            reg.groups.push(Group {
                name: name.clone(),
                members,
            });
            reg.save(&reg_path)?;
            println!("saved group '{name}'");
        }
        "search" => return search(&reg, &a),
        "watch" => {
            let e = reg
                .find(a.arg(1, "index name")?)
                .ok_or("no such index")?
                .clone();
            if e.reference {
                return Err("references are updated by the computer that keeps the index".into());
            }
            let mut ix = WedjatIndex::open(&e.dir)?;
            let s = update(&mut ix, UpdateMode::Incremental)?;
            print_summary(&e.name, &s);
            let (tx, rx) = std::sync::mpsc::channel::<Vec<PathBuf>>();
            let roots = wedjat_index::watch::roots_of(&ix)?;
            let _w = wedjat_index::watch::watch(
                &roots,
                move |paths| {
                    let _ = tx.send(paths);
                },
                |err| eprintln!("wedjat-idx: watcher: {err}"),
            )?;
            println!("watching {} folder(s); press Ctrl+C to stop", roots.len());
            for paths in rx {
                match ix.update_paths(&paths) {
                    Ok(s) => println!(
                        "{} change(s): {} updated, {} removed",
                        paths.len(),
                        s.updated,
                        s.removed
                    ),
                    Err(err) => eprintln!("wedjat-idx: {err}"),
                }
            }
        }
        other => return Err(format!("unknown command '{other}' (see --help)")),
    }
    Ok(ExitCode::SUCCESS)
}

fn search(reg: &Registry, a: &Args) -> Result<ExitCode, String> {
    let entries = reg.resolve(a.arg(1, "index name")?)?;
    let text = a.arg(2, "search text")?.to_string();
    if a.has("quick") {
        let mut any = false;
        for e in &entries {
            let ix = WedjatIndex::open(&e.dir)?;
            for h in ix.quick_search(&text, 50)? {
                any = true;
                println!("{}", PathMap::apply(&e.path_map, &h.path).display());
            }
        }
        return Ok(if any {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        });
    }
    let mut locations = Vec::new();
    for e in &entries {
        let ix = WedjatIndex::open(&e.dir)?;
        locations.push(ix.def.locations.clone());
    }
    let criteria = SearchCriteria {
        locations: a
            .value("in")
            .map(absolute_locations)
            .unwrap_or_else(|| locations.join(";")),
        file_name: a.value("name").unwrap_or("").to_string(),
        content: text,
        content_type: match a.value("type").unwrap_or("boolean") {
            "boolean" => ExprType::Boolean,
            "word" => ExprType::WholeWord,
            "plain" => ExprType::Plain,
            other => return Err(format!("unknown text type '{other}'")),
        },
        ..SearchCriteria::default()
    };
    let mut options = SearchOptions {
        context_lines: 0,
        ..SearchOptions::default()
    };
    let (candidates, problems) =
        wedjat_index::query::candidates_from(&entries, &criteria, &options);
    for p in problems {
        eprintln!("wedjat-idx: {p}");
    }
    wedjat_index::query::options_for(&entries, &mut options);
    options.restrict_to = Some(candidates);
    let search = wedjat_core::start(criteria, options)?;
    let lines = a.has("lines");
    let mut found = 0u64;
    for event in search.events().iter() {
        match event {
            SearchEvent::Found(hit) => {
                found += 1;
                println!("{}", hit.path.display());
                if lines {
                    for l in &hit.lines {
                        println!("{:>8}: {}", l.number, l.text);
                    }
                }
            }
            SearchEvent::Message(m) => {
                if m.level == wedjat_core::MessageLevel::Error {
                    eprintln!("wedjat-idx: {}", m.text);
                }
            }
            SearchEvent::Finished(_) => break,
        }
    }
    Ok(if found > 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn update(ix: &mut WedjatIndex, mode: UpdateMode) -> Result<UpdateSummary, String> {
    use std::io::IsTerminal;
    let cancel = AtomicBool::new(false);
    let live = std::io::stderr().is_terminal();
    ix.update(
        mode,
        &|p| {
            if live && p.phase == "reading" && p.total > 0 {
                eprint!("\rreading {} of {} file(s)…", p.done, p.total);
            }
        },
        &cancel,
    )
    .inspect(|_| {
        if live {
            eprint!("\r\x1b[K");
        }
    })
}

fn print_summary(name: &str, s: &UpdateSummary) {
    println!(
        "{name}: {} added, {} updated, {} removed, {} unchanged{} in {:.1} s",
        s.added,
        s.updated,
        s.removed,
        s.unchanged,
        if s.rebuilt { " (rebuilt)" } else { "" },
        s.elapsed.as_secs_f64()
    );
    if !s.errors.is_empty() {
        println!(
            "{} problem(s); first: {}: {}",
            s.errors.len(),
            s.errors[0].0.display(),
            s.errors[0].1
        );
    }
}

/// Makes plain relative locations absolute, so the index works from any folder.
fn absolute_locations(locations: &str) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    locations
        .split(';')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let is_plain = !l.contains(':') || std::path::Path::new(l).is_absolute();
            let special = l.starts_with(['!', '@', '<', '%', '$']);
            if is_plain && !special && std::path::Path::new(l).is_relative() {
                cwd.join(l).display().to_string()
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn wedjat_expr_size(s: &str) -> Result<u64, String> {
    wedjat_expr::size::parse_size(s)
}

fn human(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", b / 1024.0 / 1024.0 / 1024.0)
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.1} KB", b / 1024.0)
    }
}
