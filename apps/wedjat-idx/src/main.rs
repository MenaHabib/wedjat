// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! `wedjat-idx`: creates, updates and searches Wedjat indexes from the command line, for
//! scripts and for the operating system's task scheduler.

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

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use wedjat_core::{ExprType, MessageLevel, SearchCriteria, SearchEvent, SearchOptions};
use wedjat_index::watch::Change;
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
      --check-all           Also search files whose words are not in the index
      --quick               Ranked results straight from the index, without checking files
  watch NAME                Keep an index up to date until stopped (Ctrl+C)

Options
  -h, --help                Show this help
  -V, --version             Show the version
";

fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|a| {
            a.into_string()
                .map_err(|a| format!("this argument is not valid Unicode text: {}", a.display()))
        })
        .collect::<Result<Vec<String>, String>>();
    match args.and_then(|a| run(&a)) {
        Ok(code) => code,
        Err(e) => {
            warn!("wedjat-idx: {e}");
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

/// The commands with the most arguments each takes (itself included) and its options.
const COMMANDS: &[(&str, usize, &[&str])] = &[
    (
        "create",
        3,
        &[
            "dir",
            "names",
            "names-only",
            "store-text",
            "max-size",
            "no-archives",
            "no-email",
            "ocr",
            "ocr-lang",
            "no-update",
        ],
    ),
    ("update", 2, &["rebuild"]),
    ("recreate", 2, &[]),
    ("list", 1, &[]),
    ("info", 2, &[]),
    ("addref", 3, &["map"]),
    ("remove", 2, &[]),
    ("delete", 2, &[]),
    ("group", usize::MAX, &[]),
    (
        "search",
        3,
        &["name", "in", "type", "lines", "check-all", "quick"],
    ),
    ("watch", 2, &[]),
];

/// Refuses what would otherwise be ignored without a word.
fn check(a: &Args) -> Result<(), String> {
    let command = a.arg(0, "command")?;
    let Some((_, most, options)) = COMMANDS.iter().find(|(c, ..)| *c == command) else {
        return Err(format!("unknown command '{command}' (see --help)"));
    };
    if let Some((name, _)) = a.flags.iter().find(|(n, _)| !options.contains(&n.as_str())) {
        return Err(format!("'{command}' has no option --{name} (see --help)"));
    }
    if let Some(extra) = a.positional.get(*most) {
        let hint = if command == "create" {
            "; put several locations in one argument, separated by ';'"
        } else {
            ""
        };
        return Err(format!("unexpected argument '{extra}'{hint} (see --help)"));
    }
    Ok(())
}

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
        say!("{}\n\n{HELP}", wedjat_core::banner());
        return Ok(ExitCode::SUCCESS);
    }
    if a.has("version") {
        say!("{}", wedjat_core::banner());
        return Ok(ExitCode::SUCCESS);
    }
    check(&a)?;
    let reg_path = Registry::default_path();
    let reg = Registry::load(&reg_path)?;
    let command = a.arg(0, "command")?;
    match command {
        "create" => {
            let name = a.arg(1, "index name")?.to_string();
            let locations = a.arg(2, "locations")?.to_string();
            let dir = a
                .value("dir")
                .map(absolute)
                .transpose()?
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
            let (mut ix, _) = Registry::update(&reg_path, |r| {
                r.add(IndexEntry {
                    name: name.clone(),
                    dir: dir.clone(),
                    ..IndexEntry::default()
                })?;
                WedjatIndex::create(&dir, def)
            })?;
            say!("created index '{name}' in {}", dir.display());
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
                    say!(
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
                say!("no indexes (create one with: wedjat-idx create NAME LOCATIONS)");
            }
            for e in &reg.indexes {
                match WedjatIndex::open(&e.dir) {
                    Ok(ix) => {
                        let st = ix.status();
                        say!(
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
                        if let Some(p) = ix.problem() {
                            say!("{:<16} {p}", "");
                        } else if ix.needs_rebuild() || st.incomplete {
                            say!("{:<16} needs an update: wedjat-idx update {}", "", e.name);
                        }
                    }
                    Err(err) => say!("{:<16} unavailable: {err}", e.name),
                }
            }
            for g in &reg.groups {
                say!("{:<16} group: {}", g.name, g.members.join(", "));
            }
        }
        "info" => {
            let e = reg
                .find(a.arg(1, "index name")?)
                .ok_or("no such index")?
                .clone();
            let ix = WedjatIndex::open(&e.dir)?;
            let st = ix.status();
            say!("name:        {}", e.name);
            say!("folder:      {}", e.dir.display());
            say!("locations:   {}", ix.def.locations);
            say!(
                "file names:  {}",
                if ix.def.file_names.is_empty() {
                    "all"
                } else {
                    &ix.def.file_names
                }
            );
            say!(
                "words:       {}",
                if ix.def.content { "yes" } else { "names only" }
            );
            say!(
                "stored text: {}",
                if ix.def.store_text { "yes" } else { "no" }
            );
            say!("items:       {}", ix.item_count());
            say!("size:        {}", human(ix.size_on_disk()));
            say!(
                "updated:     {} ({} ms, {} problem(s))",
                st.last_update
                    .map(|t| wedjat_report::format_time(Some(t)))
                    .unwrap_or_else(|| "never".into()),
                st.last_duration_ms,
                st.errors
            );
            if let Some(err) = st.last_error {
                say!("first problem: {err}");
            }
            if let Some(p) = ix.problem() {
                say!("state:       {p}");
            } else if st.incomplete {
                say!("state:       the last update did not finish; run update again");
            } else if ix.needs_rebuild() {
                say!("state:       the settings were changed; run update");
            }
            if st.ocr_missing {
                say!("OCR:         Tesseract was not found; pictures were not read");
            }
            if e.reference {
                say!("reference:   yes (updated elsewhere)");
                for m in &e.path_map {
                    say!("path map:    {} -> {}", m.from, m.to);
                }
            }
        }
        "addref" => {
            let name = a.arg(1, "index name")?.to_string();
            let dir = absolute(a.arg(2, "index folder")?)?;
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
            Registry::update(&reg_path, |r| {
                r.add(IndexEntry {
                    name: name.clone(),
                    dir,
                    reference: true,
                    path_map,
                })
            })?;
            say!("added reference '{name}'");
        }
        "remove" => {
            let name = a.arg(1, "index or group name")?;
            let (what, _) = Registry::update(&reg_path, |r| {
                if r.remove(name).is_some() {
                    return Ok(format!("forgot index '{name}' (its files were kept)"));
                }
                let before = r.groups.len();
                r.groups.retain(|g| !g.name.eq_ignore_ascii_case(name));
                if r.groups.len() == before {
                    return Err(format!("no index or group named '{name}'"));
                }
                Ok(format!("removed group '{name}'"))
            })?;
            say!("{what}");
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
            Registry::update(&reg_path, |r| {
                r.remove(name);
                Ok(())
            })?;
            say!("deleted index '{name}'");
        }
        "group" => {
            let name = a.arg(1, "group name")?.to_string();
            let members: Vec<String> = a.positional[2..].to_vec();
            if members.is_empty() {
                return Err("a group needs at least one index".into());
            }
            Registry::update(&reg_path, |r| {
                for m in &members {
                    r.find(m).ok_or(format!("no index named '{m}'"))?;
                }
                if r.find(&name).is_some() {
                    return Err(format!("the name '{name}' is used by an index"));
                }
                r.groups.retain(|g| !g.name.eq_ignore_ascii_case(&name));
                r.groups.push(Group {
                    name: name.clone(),
                    members,
                });
                Ok(())
            })?;
            say!("saved group '{name}'");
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
            // Watch first, so that nothing changed during the update is missed.
            let (tx, rx) = std::sync::mpsc::channel::<Change>();
            let roots = wedjat_index::watch::roots_of(&ix)?;
            let _w = wedjat_index::watch::watch(
                &roots,
                vec![e.dir.clone()],
                move |change| {
                    let _ = tx.send(change);
                },
                |err| warn!("wedjat-idx: watcher: {err}"),
            )?;
            let s = update(&mut ix, UpdateMode::Incremental)?;
            print_summary(&e.name, &s);
            say!("watching {} folder(s); press Ctrl+C to stop", roots.len());
            for change in rx {
                match change {
                    Change::Paths(paths) => match ix.update_paths(&paths) {
                        Ok(s) if s.added + s.updated + s.removed == 0 => {}
                        Ok(s) => say!(
                            "{} added, {} updated, {} removed",
                            s.added,
                            s.updated,
                            s.removed
                        ),
                        Err(err) => warn!("wedjat-idx: {err}"),
                    },
                    Change::Everything => match update(&mut ix, UpdateMode::Incremental) {
                        Ok(s) => print_summary(&e.name, &s),
                        Err(err) => warn!("wedjat-idx: {err}"),
                    },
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
                say!("{}", PathMap::apply(&e.path_map, &h.path).display());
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
    let options = SearchOptions {
        context_lines: 0,
        ..SearchOptions::default()
    };
    let search = wedjat_index::start_search(entries, criteria, options, a.has("check-all"), None)?;
    let lines = a.has("lines");
    let mut found = 0u64;
    let mut failed = false;
    for event in search.events().iter() {
        match event {
            SearchEvent::Found(hit) => {
                found += 1;
                say!("{}", hit.path.display());
                if lines {
                    for l in &hit.lines {
                        say!("{:>8}: {}", hit.place(l), l.text);
                    }
                }
            }
            SearchEvent::Message(m) => {
                if m.level != MessageLevel::Info {
                    match &m.path {
                        Some(p) => warn!("wedjat-idx: {}: {}", p.display(), m.text),
                        None => warn!("wedjat-idx: {}", m.text),
                    }
                }
                failed |= m.level == MessageLevel::Error && m.path.is_none();
            }
            SearchEvent::Finished(_) => break,
        }
    }
    if failed && found == 0 {
        return Ok(ExitCode::from(2));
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
    say!(
        "{name}: {} added, {} updated, {} removed, {} unchanged{}{} in {:.1} s",
        s.added,
        s.updated,
        s.removed,
        s.unchanged,
        if s.rebuilt { " (rebuilt)" } else { "" },
        if s.cancelled { " (stopped)" } else { "" },
        s.elapsed.as_secs_f64()
    );
    if !s.errors.is_empty() {
        say!(
            "{} problem(s); first: {}: {}",
            s.errors.len(),
            s.errors[0].0.display(),
            s.errors[0].1
        );
    }
}

/// A folder given on the command line, independent of the folder it was given in.
fn absolute(dir: &str) -> Result<PathBuf, String> {
    std::path::absolute(dir).map_err(|e| format!("{dir}: {e}"))
}

/// Makes relative locations absolute, so the index works from any folder.
fn absolute_locations(locations: &str) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    wedjat_expr::locations::make_absolute(locations, &cwd)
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
