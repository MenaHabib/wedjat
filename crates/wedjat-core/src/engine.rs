// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The search orchestrator: prepares criteria, walks the locations and searches contents on
//! background threads, and streams results as [`SearchEvent`]s.

use crate::documents::{Documents, raw_text};
use crate::model::*;
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::borrow::Cow;
use std::collections::HashSet;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Instant, SystemTime};
use wedjat_container::Kind as ContainerKind;
use wedjat_expr::boolean::{TermKind, from_term_list};
use wedjat_expr::normalize_quotes;
use wedjat_expr::wildcard::WildcardOptions;
use wedjat_match::encoding::{decode, is_binary};
use wedjat_match::{
    ExprType, HashMatcher, LineConfig, NameMatcher, TextMatch, TextMatchOptions, TextMatcher,
};
use wedjat_walk::{AttributeFilter, Attributes, Resolved, WalkEvent, WalkOptions, attributes_of};

#[derive(Default)]
struct Counters {
    found_files: AtomicU64,
    found_bytes: AtomicU64,
    hits: AtomicU64,
    checked_files: AtomicU64,
    checked_bytes: AtomicU64,
    searched_files: AtomicU64,
    searched_bytes: AtomicU64,
    pending: AtomicU64,
    excluded_by_name: AtomicU64,
    excluded_by_filters: AtomicU64,
    excluded_by_content: AtomicU64,
    errors: AtomicU64,
}

fn add(counter: &AtomicU64, n: u64) {
    counter.fetch_add(n, Ordering::Relaxed);
}

impl Counters {
    fn snapshot(&self, started: Instant, cancelled: bool) -> Stats {
        let get = |c: &AtomicU64| c.load(Ordering::Relaxed);
        Stats {
            found_files: get(&self.found_files),
            found_bytes: get(&self.found_bytes),
            hits: get(&self.hits),
            checked_files: get(&self.checked_files),
            checked_bytes: get(&self.checked_bytes),
            searched_files: get(&self.searched_files),
            searched_bytes: get(&self.searched_bytes),
            pending: get(&self.pending),
            excluded_by_name: get(&self.excluded_by_name),
            excluded_by_filters: get(&self.excluded_by_filters),
            excluded_by_content: get(&self.excluded_by_content),
            errors: get(&self.errors),
            elapsed: started.elapsed(),
            cancelled,
        }
    }
}

enum Content {
    None,
    Text(Box<TextMatcher>),
    Hash(HashMatcher),
}

#[derive(Clone, Copy)]
enum NamePrefix {
    None,
    Name,
    Path,
}

struct Prepared {
    name: NameMatcher,
    name_exclude: bool,
    include_path_in_name: bool,
    preset: Option<Preset>,
    content: Content,
    modified: (Option<SystemTime>, Option<SystemTime>),
    created: (Option<SystemTime>, Option<SystemTime>),
    accessed: (Option<SystemTime>, Option<SystemTime>),
    size_min: Option<u64>,
    size_max: Option<u64>,
    attributes: AttributeFilter,
    resolved: Resolved,
    walk: WalkOptions,
    line_cfg: LineConfig,
    exclude_binary: bool,
    utf8_exts: Vec<String>,
    prefix: NamePrefix,
    method: SearchMethod,
    threads: usize,
    docs: Documents,
    containers: Containers,
    /// Items to search instead of walking (refining within earlier results).
    restrict: Option<(Vec<PathBuf>, HashSet<PathBuf>)>,
    script: Option<PreparedScript>,
    /// Portable-device locations: (device name, folder names).
    devices: Vec<(String, Vec<String>)>,
}

/// A filter script, compiled once to check it and then once per worker thread.
struct PreparedScript {
    id: u64,
    code: String,
    param: String,
    files: bool,
    lines: bool,
    reported: AtomicBool,
}

thread_local! {
    static SCRIPT: std::cell::RefCell<Option<(u64, wedjat_script::Script)>> =
        const { std::cell::RefCell::new(None) };
}

static SCRIPT_IDS: AtomicU64 = AtomicU64::new(1);

/// Prepared archive and mail settings for one search.
struct Containers {
    kinds: HashSet<ContainerKind>,
    opts: wedjat_container::Options,
    max_depth: usize,
    max_container_bytes: u64,
}

impl Containers {
    fn new(o: &ContainerOptions) -> Self {
        let kinds = ContainerKind::ALL
            .into_iter()
            .filter(|k| if k.is_mail() { o.mail } else { o.archives })
            .filter(|k| !o.disabled.iter().any(|d| d.eq_ignore_ascii_case(k.id())))
            .collect();
        Containers {
            kinds,
            opts: wedjat_container::Options {
                attachments: o.attachments,
                prefix_attachment_names: o.prefix_attachment_names,
                body_items: o.body_items,
                strip_html: o.strip_html,
                max_entry_bytes: o.max_entry_bytes,
            },
            max_depth: o.max_depth,
            max_container_bytes: o.max_container_bytes,
        }
    }

    fn for_path(&self, path: &Path) -> Option<ContainerKind> {
        if self.max_depth == 0 || self.kinds.is_empty() {
            return None;
        }
        ContainerKind::for_path(path).filter(|k| self.kinds.contains(k))
    }

    fn for_name(&self, name: &str) -> Option<ContainerKind> {
        ContainerKind::for_name(name).filter(|k| self.kinds.contains(k) && *k != ContainerKind::Pst)
    }
}

impl Prepared {
    fn needs_content(&self) -> bool {
        !matches!(self.content, Content::None)
    }

    fn has_time_filters(&self) -> bool {
        [self.modified, self.created, self.accessed]
            .iter()
            .any(|(a, b)| a.is_some() || b.is_some())
    }

    fn needs_metadata(&self) -> bool {
        self.size_min.is_some()
            || self.size_max.is_some()
            || self.has_time_filters()
            || self.attributes.is_active()
    }
}

fn absolute(p: &str, cwd: &Path) -> PathBuf {
    let path = PathBuf::from(p);
    if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    }
}

fn prepare(criteria: &SearchCriteria, options: &SearchOptions) -> Result<Prepared, String> {
    let cwd = options
        .working_dir
        .clone()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let norm = |s: &str| {
        if options.normalize_quotes {
            normalize_quotes(s)
        } else {
            s.to_string()
        }
    };
    let read = |p: &str| -> Result<String, String> {
        let path = absolute(p.trim(), &cwd);
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    let loader = |p: &str| read(p);

    let base_text = base_text_options(options);
    let name_text = TextMatchOptions {
        case_sensitive: criteria.file_name_case_sensitive,
        ..base_text
    };
    let wildcard = WildcardOptions {
        case_sensitive: criteria.file_name_case_sensitive,
    };

    let file_name = norm(&criteria.file_name);
    let name = match file_name.trim_start().strip_prefix('@') {
        Some(list) if options.name_list_files => {
            let contents = read(list).map_err(|e| format!("cannot read file-name list {e}"))?;
            match criteria.file_name_type {
                ExprType::Wildcard => NameMatcher::from_wildcard_lines(&contents, wildcard)?,
                ty => {
                    let mut expr =
                        from_term_list(&contents).ok_or("the file-name list is empty")?;
                    if ty == ExprType::Regex {
                        expr.terms.iter_mut().for_each(|t| t.kind = TermKind::Regex);
                    }
                    NameMatcher::from_expr(expr, ty, &name_text)?
                }
            }
        }
        _ => NameMatcher::new(
            &file_name,
            criteria.file_name_type,
            wildcard,
            &name_text,
            Some(&loader),
        )
        .map_err(|e| format!("file name: {e}"))?,
    };

    let content = compile_content(criteria, options, &cwd, base_text)?;

    let now = jiff::ZonedDateTime::now();
    let resolve =
        |spec: &Option<wedjat_expr::date::DateSpec>| -> Result<Option<SystemTime>, String> {
            spec.as_ref()
                .map(|s| {
                    s.resolve(&now).and_then(|z| {
                        SystemTime::try_from(z.timestamp()).map_err(|e| e.to_string())
                    })
                })
                .transpose()
        };

    // Portable-device locations (`mtp:DEVICE/...`) are walked separately.
    let mut devices = Vec::new();
    let mut disk_locations = Vec::new();
    for part in wedjat_expr::split::split_outside_quotes(&criteria.locations, ';') {
        match wedjat_mtp::parse_location(part.trim().trim_matches('"')) {
            Some(d) => devices.push(d),
            None => disk_locations.push(part),
        }
    }
    let mut resolved = if devices.is_empty() || disk_locations.iter().any(|l| !l.trim().is_empty())
    {
        wedjat_walk::resolve(
            &disk_locations.join(";"),
            &options.global_filters,
            criteria.location_syntax,
            &cwd,
        )?
    } else {
        wedjat_walk::Resolved::default()
    };
    resolved.rules = crate::policy::path_rules().clone();

    let threads = if options.threads == 0 {
        std::thread::available_parallelism().map_or(4, |n| n.get())
    } else {
        options.threads
    };

    Ok(Prepared {
        name,
        name_exclude: criteria.file_name_exclude,
        include_path_in_name: options.include_path_in_name,
        preset: criteria.preset,
        content,
        modified: (
            resolve(&criteria.modified_after)?,
            resolve(&criteria.modified_before)?,
        ),
        created: (
            resolve(&criteria.created_after)?,
            resolve(&criteria.created_before)?,
        ),
        accessed: (
            resolve(&criteria.accessed_after)?,
            resolve(&criteria.accessed_before)?,
        ),
        size_min: criteria.size_min,
        size_max: criteria.size_max,
        attributes: criteria.attributes,
        resolved,
        walk: WalkOptions {
            subfolders: criteria.subfolders,
            follow_links: options.follow_links,
            threads,
        },
        line_cfg: LineConfig {
            cr_line_ends: options.cr_line_ends,
            max_lines: options.max_lines_per_file,
            context: options.context_lines,
            max_line_chars: options.max_line_chars,
            first_line_number: 1,
        },
        exclude_binary: options.exclude_binary,
        utf8_exts: options
            .utf8_default_extensions
            .iter()
            .map(|e| e.trim_start_matches('.').to_lowercase())
            .collect(),
        prefix: if options.include_path_in_content {
            NamePrefix::Path
        } else if options.include_name_in_content {
            NamePrefix::Name
        } else {
            NamePrefix::None
        },
        method: options.method,
        threads,
        docs: Documents::new(&options.documents),
        containers: Containers::new(&options.containers),
        script: match &options.script {
            Some(s) if !s.code.trim().is_empty() => {
                if crate::policy::policy().disable_scripts {
                    return Err("scripts are turned off by your administrator".into());
                }
                let compiled = wedjat_script::Script::compile(&s.code, &s.param)
                    .map_err(|e| format!("script: {e}"))?;
                Some(PreparedScript {
                    id: SCRIPT_IDS.fetch_add(1, Ordering::Relaxed),
                    code: s.code.clone(),
                    param: s.param.clone(),
                    files: compiled.has_file_filter(),
                    lines: compiled.has_line_filter(),
                    reported: AtomicBool::new(false),
                })
            }
            _ => None,
        },
        devices,
        restrict: options.restrict_to.as_ref().map(|list| {
            let list: Vec<PathBuf> = list
                .iter()
                .map(|p| absolute(&p.to_string_lossy(), &cwd))
                .collect();
            let set = list.iter().cloned().collect();
            (list, set)
        }),
    })
}

/// Compiles the content criterion (text expression, term list or digest list).
fn compile_content(
    criteria: &SearchCriteria,
    options: &SearchOptions,
    cwd: &Path,
    base_text: TextMatchOptions,
) -> Result<Content, String> {
    let norm = |s: &str| {
        if options.normalize_quotes {
            normalize_quotes(s)
        } else {
            s.to_string()
        }
    };
    let read = |p: &str| -> Result<String, String> {
        let path = absolute(p.trim(), cwd);
        std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    let loader = |p: &str| read(p);
    let content_opts = TextMatchOptions {
        case_sensitive: criteria.content_case_sensitive,
        whole_text: options.whole_file,
        ..base_text
    };
    let content_text = norm(&criteria.content);
    Ok(if content_text.trim().is_empty() {
        Content::None
    } else if criteria.content_type == ExprType::FileHash {
        let list = match content_text.trim().strip_prefix('@') {
            Some(p) => read(p).map_err(|e| format!("cannot read hash list {e}"))?,
            None => content_text.clone(),
        };
        Content::Hash(HashMatcher::new(&list, &options.hash_algorithms)?)
    } else if criteria.content_type == ExprType::Wildcard {
        return Err("wildcard expressions apply to file names only".into());
    } else {
        let matcher = match content_text.trim_start().strip_prefix('@') {
            Some(list) if options.content_list_files => {
                let contents = read(list).map_err(|e| format!("cannot read term list {e}"))?;
                let mut expr = from_term_list(&contents).ok_or("the term list is empty")?;
                let ty = match criteria.content_type {
                    ExprType::Regex | ExprType::MultiLineRegex => {
                        expr.terms.iter_mut().for_each(|t| t.kind = TermKind::Regex);
                        ExprType::Regex
                    }
                    other => other,
                };
                TextMatcher::from_expr(expr, ty, &content_opts)?
            }
            _ => TextMatcher::new(
                &content_text,
                criteria.content_type,
                &content_opts,
                Some(&loader),
            )
            .map_err(|e| format!("content: {e}"))?,
        };
        Content::Text(Box::new(matcher))
    })
}

fn base_text_options(options: &SearchOptions) -> TextMatchOptions {
    TextMatchOptions {
        case_sensitive: false,
        boolean_wildcards: options.boolean_wildcards,
        whole_text: false,
        regex_syntax: options.regex_syntax,
        near_distance: options.near_distance,
        fuzzy_sensitivity: options.fuzzy_sensitivity,
        multiline_max_lines: options.multiline_max_lines,
    }
}

/// Highlights every match of a search's content criterion in a whole text, for file viewers.
pub struct Highlighter {
    matcher: Option<Box<TextMatcher>>,
    cr_line_ends: bool,
}

impl Highlighter {
    /// Compiles the content criterion of `criteria`. Searches without a text expression (or
    /// with a digest list) highlight nothing.
    pub fn new(criteria: &SearchCriteria, options: &SearchOptions) -> Result<Self, String> {
        let cwd = options
            .working_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let content = compile_content(criteria, options, &cwd, base_text_options(options))?;
        Ok(Highlighter {
            matcher: match content {
                Content::Text(m) => Some(m),
                _ => None,
            },
            cr_line_ends: options.cr_line_ends,
        })
    }

    /// The index of the search term that produced `span` in `line` (for term colours).
    pub fn term_index(&self, line: &str, span: (usize, usize)) -> Option<usize> {
        self.matcher.as_ref()?.term_index(line, span)
    }

    /// All matching lines of `text` with their match spans (line numbers start at 1).
    pub fn lines(&self, text: &str) -> Vec<wedjat_match::LineHit> {
        let Some(m) = &self.matcher else {
            return Vec::new();
        };
        let cfg = LineConfig {
            cr_line_ends: self.cr_line_ends,
            max_lines: usize::MAX,
            context: 0,
            max_line_chars: None,
            first_line_number: 1,
        };
        m.find(text, &cfg).map(|r| r.lines).unwrap_or_default()
    }
}

/// A running (or finished) search.
pub struct Search {
    events: Receiver<SearchEvent>,
    cancel: Arc<AtomicBool>,
    counters: Arc<Counters>,
    started: Instant,
    thread: Option<JoinHandle<()>>,
}

impl Search {
    /// The event stream. [`SearchEvent::Finished`] is always the last event.
    pub fn events(&self) -> &Receiver<SearchEvent> {
        &self.events
    }

    /// Asks the search to stop as soon as possible. A `Finished` event still follows.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Current statistics.
    pub fn stats(&self) -> Stats {
        self.counters
            .snapshot(self.started, self.cancel.load(Ordering::Relaxed))
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.cancel();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Validates the criteria and starts searching on background threads.
pub fn start(criteria: SearchCriteria, options: SearchOptions) -> Result<Search, String> {
    let prepared = Arc::new(prepare(&criteria, &options)?);
    let (tx, rx) = unbounded();
    let cancel = Arc::new(AtomicBool::new(false));
    let counters = Arc::new(Counters::default());
    let started = Instant::now();
    let thread = {
        let cancel = Arc::clone(&cancel);
        let counters = Arc::clone(&counters);
        std::thread::Builder::new()
            .name("wedjat-search".into())
            .spawn(move || {
                let worker = Worker {
                    p: &prepared,
                    tx: &tx,
                    c: &counters,
                    cancel: &cancel,
                };
                worker.run();
                let stats = counters.snapshot(started, cancel.load(Ordering::Relaxed));
                let _ = tx.send(SearchEvent::Finished(stats));
            })
            .map_err(|e| format!("cannot start search thread: {e}"))?
    };
    Ok(Search {
        events: rx,
        cancel,
        counters,
        started,
        thread: Some(thread),
    })
}

/// Runs a search to completion and collects everything (convenient for tools and tests).
pub fn run_to_end(
    criteria: SearchCriteria,
    options: SearchOptions,
) -> Result<(Vec<FileHit>, Vec<Message>, Stats), String> {
    let search = start(criteria, options)?;
    let mut hits = Vec::new();
    let mut messages = Vec::new();
    for event in search.events().iter() {
        match event {
            SearchEvent::Found(hit) => hits.push(*hit),
            SearchEvent::Message(m) => messages.push(m),
            SearchEvent::Finished(stats) => return Ok((hits, messages, stats)),
        }
    }
    Err("search ended unexpectedly".into())
}

struct Job {
    path: PathBuf,
    name: String,
    depth: usize,
    is_dir: bool,
    meta: Option<Metadata>,
    /// Set for entries of archives and mail files.
    virt: Option<Box<Virtual>>,
}

/// An entry of a container, held in memory.
struct Virtual {
    source: VirtualSource,
    /// The entry's own file name inside the container (used to choose a reader).
    file_name: String,
    size: u64,
    modified: Option<SystemTime>,
    data: Vec<u8>,
    complete: bool,
    message: bool,
}

impl Job {
    fn size(&self) -> u64 {
        if self.is_dir {
            return 0;
        }
        match &self.virt {
            Some(v) => v.size,
            None => self.meta.as_ref().map_or(0, Metadata::len),
        }
    }

    fn modified(&self) -> Option<SystemTime> {
        match &self.virt {
            Some(v) => v.modified,
            None => self.meta.as_ref().and_then(|m| m.modified().ok()),
        }
    }
}

struct Worker<'a> {
    p: &'a Prepared,
    tx: &'a Sender<SearchEvent>,
    c: &'a Counters,
    cancel: &'a AtomicBool,
}

impl Worker<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn run(&self) {
        let p = self.p;
        if !p.needs_content() || p.method == SearchMethod::Inline {
            self.walk(&|job| {
                if p.needs_content() {
                    self.search_content(job);
                } else {
                    self.emit(job, None);
                }
            });
            return;
        }
        let (jtx, jrx) = unbounded::<Job>();
        std::thread::scope(|scope| {
            for _ in 0..p.threads {
                let jrx = jrx.clone();
                scope.spawn(move || {
                    for job in jrx.iter() {
                        self.c.pending.fetch_sub(1, Ordering::Relaxed);
                        if !self.cancelled() {
                            self.search_content(job);
                        }
                    }
                });
            }
            match p.method {
                SearchMethod::Sorted(order) => {
                    let collected = Mutex::new(Vec::new());
                    self.walk(&|job| {
                        add(&self.c.pending, 1);
                        if let Ok(mut v) = collected.lock() {
                            v.push(job);
                        }
                    });
                    let mut jobs = collected.into_inner().unwrap_or_default();
                    sort_jobs(&mut jobs, order);
                    for job in jobs {
                        let _ = jtx.send(job);
                    }
                }
                _ => {
                    self.walk(&|job| {
                        add(&self.c.pending, 1);
                        let _ = jtx.send(job);
                    });
                }
            }
            drop(jtx);
        });
    }

    fn walk(&self, dispatch: &(dyn Fn(Job) + Sync)) {
        if let Some((list, _)) = &self.p.restrict {
            self.walk_list(list, dispatch);
            return;
        }
        wedjat_walk::walk(
            &self.p.resolved,
            &self.p.walk,
            self.cancel,
            &|event| match event {
                WalkEvent::Error { path, message } => {
                    add(&self.c.errors, 1);
                    let _ = self.tx.send(SearchEvent::Message(Message {
                        level: MessageLevel::Error,
                        path,
                        text: message,
                    }));
                }
                WalkEvent::Entry(entry) => {
                    let name = entry
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| entry.path.to_string_lossy().into_owned());
                    let container = if entry.is_dir {
                        None
                    } else {
                        self.p.containers.for_path(&entry.path)
                    };
                    let disk_path = container.map(|_| entry.path.clone());
                    let depth = entry.depth;
                    let job = Job {
                        path: entry.path,
                        name,
                        depth,
                        is_dir: entry.is_dir,
                        meta: entry.metadata,
                        virt: None,
                    };
                    if let Some(job) = self.check(job) {
                        dispatch(job);
                    }
                    if let (Some(kind), Some(path)) = (container, disk_path) {
                        self.open_container(kind, &path, depth);
                    }
                }
            },
        );
        for (device, start) in &self.p.devices {
            if self.cancelled() {
                return;
            }
            self.walk_device(device, start);
        }
    }

    /// Searches a folder of a portable device (phone, camera).
    fn walk_device(&self, device: &str, start: &[String]) {
        let p = self.p;
        let max = p.containers.opts.max_entry_bytes;
        let want = |item: &wedjat_mtp::Item| {
            p.needs_content() && p.name.is_match(&item.name) != p.name_exclude
        };
        let root = PathBuf::from(format!("mtp:{device}"));
        let result = wedjat_mtp::walk(device, start, &want, max, &mut |item, data| {
            if self.cancelled() {
                return false;
            }
            let path = root.join(item.path.join("/"));
            if !p.resolved.rules.permits(&path) {
                return true;
            }
            let complete = data.is_some() || item.is_dir || !p.needs_content();
            let job = Job {
                path,
                name: item.name.clone(),
                depth: item.path.len(),
                is_dir: item.is_dir,
                meta: None,
                virt: Some(Box::new(Virtual {
                    source: VirtualSource {
                        container: root.clone(),
                        chain: vec![item.object_id.clone(), item.name.clone()],
                    },
                    file_name: item.name.clone(),
                    size: item.size,
                    modified: item.modified,
                    data: data.unwrap_or_default(),
                    complete,
                    message: false,
                })),
            };
            if let Some(job) = self.check(job) {
                if p.needs_content() {
                    self.search_content(job);
                } else {
                    self.emit(job, None);
                }
            }
            !self.cancelled()
        });
        if let Err(e) = result {
            self.report(MessageLevel::Error, &root, e);
        }
    }

    /// Visits a fixed list of items: files and folders on disk, and entries of containers
    /// (found by opening the container that holds them).
    fn walk_list(&self, list: &[PathBuf], dispatch: &(dyn Fn(Job) + Sync)) {
        let mut containers: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        for path in list {
            if self.cancelled() {
                return;
            }
            if !self.p.resolved.rules.permits(path) {
                continue;
            }
            if path.to_string_lossy().starts_with("mtp:") {
                if seen.insert(PathBuf::from("mtp:")) {
                    self.report(
                        MessageLevel::Warning,
                        path,
                        "items on portable devices cannot be searched again within results; \
                         search the device folder instead"
                            .into(),
                    );
                }
                continue;
            }
            match std::fs::metadata(path) {
                Ok(meta) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.to_string_lossy().into_owned());
                    let job = Job {
                        path: path.clone(),
                        name,
                        depth: 0,
                        is_dir: meta.is_dir(),
                        meta: Some(meta),
                        virt: None,
                    };
                    if let Some(job) = self.check(job) {
                        dispatch(job);
                    }
                }
                Err(e) => {
                    let container = path.ancestors().skip(1).find(|a| a.is_file());
                    match container {
                        Some(c) => {
                            if seen.insert(c.to_path_buf()) {
                                containers.push(c.to_path_buf());
                            }
                        }
                        None => self.report(MessageLevel::Error, path, format!("{e}")),
                    }
                }
            }
        }
        for c in containers {
            if self.cancelled() {
                return;
            }
            match ContainerKind::for_path(&c) {
                Some(kind) => self.open_container(kind, &c, 0),
                None => self.report(MessageLevel::Error, &c, "not a container".into()),
            }
        }
    }

    /// Applies the name, preset, size, date and attribute criteria.
    fn check(&self, mut job: Job) -> Option<Job> {
        let p = self.p;
        add(&self.c.checked_files, 1);
        add(&self.c.checked_bytes, job.size());
        if job.is_dir && p.needs_content() {
            return None;
        }
        let preset_ok = match p.preset {
            None => true,
            Some(Preset::FoldersOnly) => job.is_dir,
            Some(Preset::FilesOnly) => !job.is_dir,
            Some(preset) => !job.is_dir && has_extension(&job.name, preset.extensions()),
        };
        let name_ok = if p.name.matches_everything() && !p.name_exclude {
            true
        } else if p.include_path_in_name {
            p.name.is_match(&job.path.to_string_lossy()) != p.name_exclude
        } else {
            p.name.is_match(&job.name) != p.name_exclude
        };
        if !(preset_ok && name_ok) {
            add(&self.c.excluded_by_name, 1);
            return None;
        }
        if p.script.as_ref().is_some_and(|s| s.files) {
            let path = job.path.to_string_lossy();
            let keep = self
                .with_script(|s| s.accepts_file(&path, &job.name))
                .unwrap_or(Ok(true));
            let keep = match keep {
                Ok(k) => k,
                Err(e) => {
                    self.script_error(&job.path, e);
                    false
                }
            };
            if !keep {
                add(&self.c.excluded_by_name, 1);
                return None;
            }
        }
        if p.needs_metadata() {
            if job.meta.is_none() && job.virt.is_none() {
                job.meta = std::fs::metadata(&job.path).ok();
            }
            if !self.passes_filters(&job) {
                add(&self.c.excluded_by_filters, 1);
                return None;
            }
        }
        Some(job)
    }

    fn passes_filters(&self, job: &Job) -> bool {
        let p = self.p;
        if p.size_min.is_some() || p.size_max.is_some() {
            if job.is_dir {
                return false;
            }
            let len = job.size();
            if p.size_min.is_some_and(|m| len < m) || p.size_max.is_some_and(|m| len > m) {
                return false;
            }
        }
        let in_range_opt = |range: (Option<SystemTime>, Option<SystemTime>),
                            value: Option<SystemTime>| {
            if range.0.is_none() && range.1.is_none() {
                return true;
            }
            let Some(t) = value else { return false };
            range.0.is_none_or(|after| t >= after) && range.1.is_none_or(|before| t <= before)
        };
        if job.virt.is_some() {
            // Entries of containers have a modification time only.
            let attributes = Attributes {
                folder: job.is_dir,
                ..Attributes::default()
            };
            return in_range_opt(p.modified, job.modified())
                && in_range_opt(p.created, None)
                && in_range_opt(p.accessed, None)
                && (!p.attributes.is_active() || p.attributes.matches(&attributes));
        }
        let Some(meta) = job.meta.as_ref() else {
            return false;
        };
        let in_range = |range: (Option<SystemTime>, Option<SystemTime>),
                        value: std::io::Result<SystemTime>| {
            if range.0.is_none() && range.1.is_none() {
                return true;
            }
            let Ok(t) = value else { return false };
            range.0.is_none_or(|after| t >= after) && range.1.is_none_or(|before| t <= before)
        };
        if !in_range(p.modified, meta.modified())
            || !in_range(p.created, meta.created())
            || !in_range(p.accessed, meta.accessed())
        {
            return false;
        }
        !p.attributes.is_active() || p.attributes.matches(&attributes_of(meta, &job.name))
    }

    /// Searches the entries of a container file found by the walk.
    fn open_container(&self, kind: ContainerKind, path: &Path, depth: usize) {
        let c = &self.p.containers;
        let bytes = if kind == ContainerKind::Pst {
            // PST stores are read from disk page by page.
            Vec::new()
        } else {
            let len = std::fs::metadata(path).map_or(0, |m| m.len());
            if len > c.max_container_bytes {
                self.report(
                    MessageLevel::Warning,
                    path,
                    "not opened: the file is larger than the size limit for containers".into(),
                );
                return;
            }
            match std::fs::read(path) {
                Ok(b) => b,
                Err(e) => {
                    self.report(MessageLevel::Error, path, format!("cannot read file: {e}"));
                    return;
                }
            }
        };
        self.expand(kind, &bytes, Some(path), path, &[], path, depth, 1);
    }

    /// Checks and searches every entry of a container, then the entries of containers nested
    /// in it, up to the configured depth.
    #[allow(clippy::too_many_arguments)]
    fn expand(
        &self,
        kind: ContainerKind,
        bytes: &[u8],
        disk: Option<&Path>,
        outer: &Path,
        chain: &[String],
        base: &Path,
        depth: usize,
        level: usize,
    ) {
        let c = &self.p.containers;
        let result = wedjat_container::for_each(kind, bytes, disk, &c.opts, &mut |item| {
            if self.cancelled() {
                return false;
            }
            let mut path = base.to_path_buf();
            let mut segments = 0;
            for seg in item.inner.split('/') {
                if !(seg.is_empty() || seg == "." || seg == "..") {
                    path.push(seg);
                    segments += 1;
                }
            }
            let mut item_chain = chain.to_vec();
            item_chain.push(item.inner.clone());
            let file_name = item
                .inner
                .rsplit('/')
                .find(|s| !s.is_empty())
                .unwrap_or(&item.name)
                .to_string();
            let nested = if !item.is_dir && !item.message && item.complete && level < c.max_depth {
                c.for_name(&file_name)
            } else {
                None
            };
            if let Some(nested) = nested {
                self.expand(
                    nested,
                    &item.data,
                    None,
                    outer,
                    &item_chain,
                    &path,
                    depth + segments,
                    level + 1,
                );
            }
            let job = Job {
                path,
                name: item.name,
                depth: depth + segments,
                is_dir: item.is_dir,
                meta: None,
                virt: Some(Box::new(Virtual {
                    source: VirtualSource {
                        container: outer.to_path_buf(),
                        chain: item_chain,
                    },
                    file_name,
                    size: item.size,
                    modified: item.modified,
                    data: item.data,
                    complete: item.complete,
                    message: item.message,
                })),
            };
            let listed = self
                .p
                .restrict
                .as_ref()
                .is_none_or(|(_, set)| set.contains(&job.path));
            if !listed {
                return !self.cancelled();
            }
            if let Some(job) = self.check(job) {
                if self.p.needs_content() {
                    self.search_content(job);
                } else {
                    self.emit(job, None);
                }
            }
            !self.cancelled()
        });
        if let Err(e) = result {
            self.report(
                MessageLevel::Warning,
                base,
                format!("cannot open as {}: {e}", kind.id()),
            );
        }
    }

    fn report(&self, level: MessageLevel, path: &Path, text: String) {
        if level == MessageLevel::Error {
            add(&self.c.errors, 1);
        }
        let _ = self.tx.send(SearchEvent::Message(Message {
            level,
            path: Some(path.to_path_buf()),
            text,
        }));
    }

    /// Runs `f` with this thread's copy of the search's script.
    fn with_script<R>(&self, f: impl FnOnce(&wedjat_script::Script) -> R) -> Option<R> {
        let s = self.p.script.as_ref()?;
        SCRIPT.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.as_ref().map(|(id, _)| *id) != Some(s.id) {
                *slot = wedjat_script::Script::compile(&s.code, &s.param)
                    .ok()
                    .map(|sc| (s.id, sc));
            }
            slot.as_ref().map(|(_, sc)| f(sc))
        })
    }

    /// Reports the first script error of a search.
    fn script_error(&self, path: &Path, e: String) {
        if let Some(s) = &self.p.script
            && !s.reported.swap(true, Ordering::Relaxed)
        {
            self.report(MessageLevel::Error, path, format!("script: {e}"));
        }
    }

    /// Runs the text matcher, adding the file name or path as line 0 when configured, then
    /// the script's line filter.
    fn match_text(&self, matcher: &TextMatcher, job: &Job, text: &str) -> Option<TextMatch> {
        let p = self.p;
        let line_filter = p.script.as_ref().is_some_and(|s| s.lines);
        let mut cfg = p.line_cfg;
        if line_filter {
            // The filter decides which lines count, so collect them all first.
            cfg.max_lines = usize::MAX;
        }
        let found = match p.prefix {
            NamePrefix::None => matcher.find(text, &cfg),
            NamePrefix::Name | NamePrefix::Path => {
                let prefix = match p.prefix {
                    NamePrefix::Name => job.name.clone(),
                    _ => job.path.to_string_lossy().into_owned(),
                };
                cfg.first_line_number = 0;
                matcher.find(&format!("{prefix}\n{text}"), &cfg)
            }
        }?;
        if !line_filter {
            return Some(found);
        }
        let mut m = found;
        let mut error = None;
        m.lines.retain(|l| {
            match self
                .with_script(|s| s.accepts_line(l.number, &l.text))
                .unwrap_or(Ok(true))
            {
                Ok(keep) => keep,
                Err(e) => {
                    error.get_or_insert(e);
                    false
                }
            }
        });
        if let Some(e) = error {
            self.script_error(&job.path, e);
        }
        if m.lines.is_empty() {
            return None;
        }
        m.matched_lines = m.lines.len() as u64;
        m.hit_count = m.lines.iter().map(|l| l.spans.len() as u64).sum();
        m.lines.truncate(p.line_cfg.max_lines);
        Some(m)
    }

    fn read_bytes<'j>(&self, job: &'j Job) -> Option<Cow<'j, [u8]>> {
        if let Some(v) = &job.virt {
            return Some(Cow::Borrowed(&v.data));
        }
        match std::fs::read(&job.path) {
            Ok(b) => Some(Cow::Owned(b)),
            Err(e) => {
                self.report(
                    MessageLevel::Error,
                    &job.path,
                    format!("cannot read file: {e}"),
                );
                None
            }
        }
    }

    fn search_content(&self, job: Job) {
        let p = self.p;
        if let Some(v) = &job.virt
            && !v.complete
        {
            self.report(
                MessageLevel::Warning,
                &job.path,
                "not searched: the entry is larger than the size limit for container entries"
                    .into(),
            );
            add(&self.c.excluded_by_content, 1);
            return;
        }
        add(&self.c.searched_files, 1);
        add(&self.c.searched_bytes, job.size());
        let format = match &job.virt {
            Some(v) if v.message => None,
            Some(v) => p.docs.reader_for(Path::new(&v.file_name)),
            None => p.docs.reader_for(&job.path),
        };
        let found = match &p.content {
            Content::None => None,
            Content::Hash(h) => match self.read_bytes(&job) {
                Some(bytes) => h.find(&bytes).map(|m| (m, None)),
                None => return,
            },
            Content::Text(matcher) => match format {
                Some(format) => self.search_document(matcher, &job, format),
                None => {
                    let Some(bytes) = self.read_bytes(&job) else {
                        return;
                    };
                    if p.exclude_binary && is_binary(&bytes) {
                        None
                    } else {
                        let file_name = job.virt.as_ref().map_or(&job.name, |v| &v.file_name);
                        let force_utf8 = !p.utf8_exts.is_empty()
                            && Path::new(file_name).extension().is_some_and(|e| {
                                p.utf8_exts.contains(&e.to_string_lossy().to_lowercase())
                            });
                        let decoded = decode(&bytes, force_utf8);
                        self.match_text(matcher, &job, &decoded.text)
                            .map(|m| (m, Some(decoded.encoding)))
                    }
                }
            },
        };
        match found {
            Some((m, encoding)) => self.emit(job, Some((m, encoding))),
            None => add(&self.c.excluded_by_content, 1),
        }
    }

    /// Searches a document through its reader, falling back to the raw file when the reader
    /// fails or (if enabled) finds nothing.
    fn search_document(
        &self,
        matcher: &TextMatcher,
        job: &Job,
        format: crate::documents::Reader,
    ) -> Option<(TextMatch, Option<&'static str>)> {
        let p = self.p;
        if p.docs.warn_ocr_missing() {
            self.report(
                MessageLevel::Warning,
                &job.path,
                "text recognition is on, but the Tesseract program was not found; pictures and \
                 scanned PDFs are searched without it"
                    .into(),
            );
        }
        let converted = match &job.virt {
            Some(v) => p.docs.read_bytes(format, &v.data, Path::new(&v.file_name)),
            None => {
                if p.docs.warn_helper_missing() {
                    self.report(
                        MessageLevel::Warning,
                        &job.path,
                        "the reader helper (wedjat-reader) was not found next to the program; \
                         documents are converted in-process"
                            .into(),
                    );
                }
                p.docs.read(format, &job.path, job.meta.as_ref())
            }
        };
        let try_raw = match &converted {
            Ok(text) => {
                if let Some(m) = self.match_text(matcher, job, text) {
                    return Some((m, Some(format.id())));
                }
                p.docs.raw_fallback
            }
            Err(e) => {
                self.report(
                    MessageLevel::Warning,
                    &job.path,
                    format!("{e}; searched the raw file instead"),
                );
                true
            }
        };
        if !try_raw {
            return None;
        }
        let bytes = self.read_bytes(job)?;
        let raw = match format {
            crate::documents::Reader::Builtin(f) => raw_text(&bytes, f),
            crate::documents::Reader::External(_) => decode(&bytes, false).text.into_owned(),
        };
        self.match_text(matcher, job, &raw)
            .map(|m| (m, Some("raw")))
    }

    fn emit(&self, mut job: Job, content: Option<(TextMatch, Option<&'static str>)>) {
        if job.meta.is_none() && job.virt.is_none() {
            job.meta = std::fs::metadata(&job.path).ok();
        }
        let size = job.size();
        let modified = job.modified();
        let meta = job.meta;
        let (hit_count, matched_lines, lines, encoding) = match content {
            Some((m, enc)) => (m.hit_count, m.matched_lines, m.lines, enc),
            None => (0, 0, Vec::new(), None),
        };
        add(&self.c.found_files, 1);
        add(&self.c.found_bytes, size);
        add(&self.c.hits, hit_count);
        let folder = job.path.parent().map(Path::to_path_buf).unwrap_or_default();
        let hit = FileHit {
            name: job.name,
            folder,
            is_dir: job.is_dir,
            size,
            modified,
            created: meta.as_ref().and_then(|m| m.created().ok()),
            accessed: meta.as_ref().and_then(|m| m.accessed().ok()),
            depth: job.depth,
            hit_count,
            matched_lines,
            lines,
            encoding: encoding.map(std::borrow::Cow::Borrowed),
            path: job.path,
            source: job.virt.map(|v| v.source),
        };
        let _ = self.tx.send(SearchEvent::Found(Box::new(hit)));
    }
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| extensions.contains(&e.as_str()))
}

fn sort_jobs(jobs: &mut [Job], order: OrderBy) {
    match order {
        OrderBy::Default => jobs.sort_by(|a, b| a.path.cmp(&b.path)),
        OrderBy::Name => jobs.sort_by_cached_key(|j| j.name.to_lowercase()),
        OrderBy::Size => jobs.sort_by_key(Job::size),
        OrderBy::Modified => {
            jobs.sort_by_key(|j| j.meta.as_ref().and_then(|m| m.modified().ok()));
        }
        OrderBy::Depth => jobs.sort_by_key(|j| j.depth),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DateSpec;
    use wedjat_walk::Tri;

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        std::fs::create_dir_all(p.join("docs/old")).unwrap();
        std::fs::create_dir_all(p.join("src")).unwrap();
        std::fs::write(
            p.join("docs/report.txt"),
            "River of Delta\nferry\nRiver Ferry\n",
        )
        .unwrap();
        std::fs::write(p.join("docs/old/draft.txt"), "draft about the river\n").unwrap();
        std::fs::write(
            p.join("src/main.rs"),
            "fn main() {\n    println!(\"river\");\n}\n",
        )
        .unwrap();
        std::fs::write(p.join("src/blob.bin"), b"river\0\0\0binary").unwrap();
        dir
    }

    fn run(dir: &Path, f: impl FnOnce(&mut SearchCriteria, &mut SearchOptions)) -> Vec<FileHit> {
        let mut c = SearchCriteria {
            locations: dir.display().to_string(),
            ..SearchCriteria::default()
        };
        let mut o = SearchOptions::default();
        f(&mut c, &mut o);
        let (mut hits, _, _) = run_to_end(c, o).unwrap();
        hits.sort_by(|a, b| a.path.cmp(&b.path));
        hits
    }

    fn names(hits: &[FileHit]) -> Vec<&str> {
        hits.iter().map(|h| h.name.as_str()).collect()
    }

    #[test]
    fn refine_within_results_and_archives() {
        use std::io::Write;
        let t = tree();
        let zip_path = t.path().join("pack.zip");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        for (name, body) in [("a.txt", "river inside"), ("b.txt", "nothing here")] {
            w.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let all = run(t.path(), |c, _| c.content = "river".into());
        assert!(names(&all).contains(&"a.txt"));
        let keep: Vec<PathBuf> = all
            .iter()
            .filter(|h| h.name == "a.txt" || h.name == "report.txt")
            .map(|h| h.path.clone())
            .collect();
        let refined = run(t.path(), |c, o| {
            c.content = "river".into();
            o.restrict_to = Some(keep);
        });
        assert_eq!(names(&refined), vec!["report.txt", "a.txt"]);
        assert!(refined[1].source.is_some());
    }

    #[test]
    fn name_only_search_includes_folders() {
        let t = tree();
        let hits = run(t.path(), |c, _| c.file_name = "*.txt".into());
        assert_eq!(names(&hits), vec!["draft.txt", "report.txt"]);
        let hits = run(t.path(), |c, _| c.file_name = "old".into());
        assert_eq!(names(&hits), vec!["old"]);
        assert!(hits[0].is_dir);
    }

    #[test]
    fn exclude_and_presets() {
        let t = tree();
        let hits = run(t.path(), |c, _| {
            c.file_name = "*.txt".into();
            c.file_name_exclude = true;
            c.preset = Some(Preset::FilesOnly);
        });
        assert_eq!(names(&hits), vec!["blob.bin", "main.rs"]);
        let hits = run(t.path(), |c, _| c.preset = Some(Preset::FoldersOnly));
        assert_eq!(names(&hits), vec!["docs", "old", "src"]);
        let hits = run(t.path(), |c, _| c.preset = Some(Preset::Documents));
        assert_eq!(names(&hits), vec!["draft.txt", "report.txt"]);
    }

    #[test]
    fn content_search_reports_lines() {
        let t = tree();
        let hits = run(t.path(), |c, o| {
            c.content = "river AND ferry".into();
            o.context_lines = 0;
        });
        assert_eq!(names(&hits), vec!["report.txt"]);
        assert_eq!(hits[0].lines.len(), 1);
        assert_eq!(hits[0].lines[0].number, 3);
        assert_eq!(hits[0].hit_count, 2);
        let hits = run(t.path(), |c, o| {
            c.content = "river AND ferry".into();
            o.whole_file = true;
        });
        assert_eq!(names(&hits), vec!["report.txt"]);
        assert_eq!(hits[0].lines.len(), 3);
    }

    #[test]
    fn binary_files_and_methods() {
        let t = tree();
        let all = run(t.path(), |c, _| c.content = "river".into());
        assert_eq!(
            names(&all),
            vec!["draft.txt", "report.txt", "blob.bin", "main.rs"]
        );
        let text_only = run(t.path(), |c, o| {
            c.content = "river".into();
            o.exclude_binary = true;
        });
        assert_eq!(text_only.len(), 3);
        for method in [
            SearchMethod::Inline,
            SearchMethod::Sorted(OrderBy::Name),
            SearchMethod::Sorted(OrderBy::Size),
        ] {
            let hits = run(t.path(), |c, o| {
                c.content = "river".into();
                o.method = method;
                o.threads = 2;
            });
            assert_eq!(hits.len(), 4, "{method:?}");
        }
    }

    #[test]
    fn size_date_and_attribute_filters() {
        let t = tree();
        let hits = run(t.path(), |c, _| {
            c.file_name = "*.txt".into();
            c.size_min = Some(25);
        });
        assert_eq!(names(&hits), vec!["report.txt"]);
        let hits = run(t.path(), |c, _| {
            c.file_name = "*.txt".into();
            c.modified_after = Some(DateSpec::parse("today -1 day").unwrap());
        });
        assert_eq!(hits.len(), 2);
        let hits = run(t.path(), |c, _| {
            c.file_name = "*.txt".into();
            c.modified_before = Some(DateSpec::parse("2000-01-01").unwrap());
        });
        assert!(hits.is_empty());
        let hits = run(t.path(), |c, _| {
            c.attributes.folder = Tri::On;
        });
        assert_eq!(names(&hits), vec!["docs", "old", "src"]);
    }

    #[test]
    fn hash_and_name_in_content() {
        let t = tree();
        std::fs::write(t.path().join("abc.dat"), b"abc").unwrap();
        let hits = run(t.path(), |c, _| {
            c.content = "900150983cd24fb0d6963f7d28e17f72".into();
            c.content_type = ExprType::FileHash;
        });
        assert_eq!(names(&hits), vec!["abc.dat"]);
        let hits = run(t.path(), |c, o| {
            c.content = "main".into();
            c.content_type = ExprType::WholeWord;
            o.include_name_in_content = true;
        });
        assert_eq!(names(&hits), vec!["main.rs"]);
        assert_eq!(hits[0].lines[0].number, 0);
    }

    #[test]
    fn locations_filters_and_lists() {
        let t = tree();
        let hits = run(t.path(), |c, _| {
            c.locations = format!("{};skip:old", t.path().display());
            c.file_name = "*.txt".into();
        });
        assert_eq!(names(&hits), vec!["report.txt"]);
        std::fs::write(t.path().join("names.lst"), "*.rs\n*.bin\n").unwrap();
        let hits = run(t.path(), |c, o| {
            c.file_name = format!("@{}", t.path().join("names.lst").display());
            o.working_dir = Some(t.path().to_path_buf());
        });
        assert_eq!(names(&hits), vec!["blob.bin", "main.rs"]);
    }

    #[test]
    fn errors_are_reported_up_front_and_during_search() {
        let t = tree();
        let mut c = SearchCriteria {
            locations: t.path().display().to_string(),
            content: "(unbalanced".into(),
            ..SearchCriteria::default()
        };
        assert!(run_to_end(c.clone(), SearchOptions::default()).is_err());
        c.content = "x".into();
        c.locations = t.path().join("missing").display().to_string();
        let (hits, messages, stats) = run_to_end(c, SearchOptions::default()).unwrap();
        assert!(hits.is_empty());
        assert_eq!(messages.len(), 1);
        assert_eq!(stats.errors, 1);
    }

    #[test]
    fn stats_and_cancel() {
        let t = tree();
        let c = SearchCriteria {
            locations: t.path().display().to_string(),
            content: "river".into(),
            ..SearchCriteria::default()
        };
        let (_, _, stats) = run_to_end(c.clone(), SearchOptions::default()).unwrap();
        assert_eq!(stats.found_files, 4);
        assert_eq!(stats.searched_files, 4);
        assert_eq!(stats.pending, 0);
        assert!(stats.hits >= 5);
        let search = start(c, SearchOptions::default()).unwrap();
        search.cancel();
        let last = search.events().iter().last().unwrap();
        assert!(matches!(last, SearchEvent::Finished(s) if s.cancelled));
    }
}
