// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Streaming result exporters: text, CSV, tab-separated, XML and HTML, in a choice of output
//! encodings, with selectable columns; term statistics; custom formats through XSLT; and
//! copying found files to a folder or a ZIP. Results are written as they arrive, so exports of
//! any size use little memory.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::time::SystemTime;
use wedjat_core::{FileHit, LineHit, Message, MessageLevel, Stats};

pub mod copy;
pub mod xslt;

/// Output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    #[default]
    Text,
    /// Comma-separated table (spreadsheet friendly).
    Csv,
    /// Tab-separated, grouped by file.
    Tsv,
    /// Tab-separated table (one row per line or file).
    TsvTable,
    Xml,
    Html,
}

/// What is exported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Report {
    /// File information only.
    #[default]
    Files,
    /// File information and found lines.
    Lines,
    /// How often each matched term occurs, over all results.
    Terms,
    /// How often each matched term occurs, per result.
    TermsByFile,
    /// Errors and warnings raised during the search.
    Errors,
}

/// Layout of text exports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// Grouped by file.
    #[default]
    Grouped,
    /// One row per line: `path<TAB>line<TAB>text`.
    Rows,
}

/// Character encoding of the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputEncoding {
    /// 7-bit ASCII; other characters become `?`.
    Ascii,
    /// UTF-8 without byte-order mark.
    #[default]
    Utf8,
    /// UTF-8 with byte-order mark.
    Utf8Bom,
    /// UTF-16 little endian with byte-order mark.
    Utf16Le,
    /// UTF-16 big endian with byte-order mark.
    Utf16Be,
}

impl OutputEncoding {
    fn xml_name(self) -> &'static str {
        match self {
            OutputEncoding::Ascii => "US-ASCII",
            OutputEncoding::Utf8 | OutputEncoding::Utf8Bom => "UTF-8",
            OutputEncoding::Utf16Le | OutputEncoding::Utf16Be => "UTF-16",
        }
    }
}

/// A column of file information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Name,
    Folder,
    Path,
    Size,
    Modified,
    Created,
    Accessed,
    Hits,
    MatchedLines,
    Type,
    Encoding,
    Container,
}

impl Field {
    pub const ALL: [Field; 12] = [
        Field::Name,
        Field::Folder,
        Field::Path,
        Field::Size,
        Field::Modified,
        Field::Created,
        Field::Accessed,
        Field::Hits,
        Field::MatchedLines,
        Field::Type,
        Field::Encoding,
        Field::Container,
    ];

    /// The columns written unless others are chosen.
    pub const DEFAULT: [Field; 5] = [
        Field::Name,
        Field::Folder,
        Field::Size,
        Field::Modified,
        Field::Hits,
    ];

    /// Identifier used on the command line and as the XML attribute name.
    pub fn id(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::Folder => "folder",
            Field::Path => "path",
            Field::Size => "size",
            Field::Modified => "modified",
            Field::Created => "created",
            Field::Accessed => "accessed",
            Field::Hits => "hits",
            Field::MatchedLines => "matched-lines",
            Field::Type => "type",
            Field::Encoding => "encoding",
            Field::Container => "container",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Field::Name => "Name",
            Field::Folder => "Folder",
            Field::Path => "Path",
            Field::Size => "Size",
            Field::Modified => "Modified",
            Field::Created => "Created",
            Field::Accessed => "Accessed",
            Field::Hits => "Hits",
            Field::MatchedLines => "Matching lines",
            Field::Type => "Type",
            Field::Encoding => "Read as",
            Field::Container => "Container",
        }
    }

    pub fn from_id(id: &str) -> Option<Field> {
        Field::ALL
            .into_iter()
            .find(|f| f.id().eq_ignore_ascii_case(id.trim()))
    }

    /// The value of this column for `hit`.
    pub fn value(self, hit: &FileHit) -> String {
        match self {
            Field::Name => hit.name.clone(),
            Field::Folder => hit.folder.to_string_lossy().into_owned(),
            Field::Path => hit.path.to_string_lossy().into_owned(),
            Field::Size => hit.size.to_string(),
            Field::Modified => format_time(hit.modified),
            Field::Created => format_time(hit.created),
            Field::Accessed => format_time(hit.accessed),
            Field::Hits => hit.hit_count.to_string(),
            Field::MatchedLines => hit.matched_lines.to_string(),
            Field::Type => {
                if hit.is_dir {
                    "folder".into()
                } else {
                    std::path::Path::new(&hit.name)
                        .extension()
                        .map(|e| e.to_string_lossy().to_lowercase())
                        .unwrap_or_default()
                }
            }
            Field::Encoding => hit.encoding.as_deref().unwrap_or("").to_string(),
            Field::Container => hit
                .source
                .as_ref()
                .map(|s| s.container.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }
}

/// Export settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    pub format: Format,
    pub report: Report,
    pub layout: Layout,
    pub encoding: OutputEncoding,
    /// Maximum lines written per file (`None` = all that were collected).
    pub max_lines: Option<usize>,
    /// Write the surrounding lines captured with each hit.
    pub surrounding: bool,
    /// File columns written by the CSV, tab-separated, XML and HTML formats.
    pub columns: Vec<Field>,
    /// Write column headers.
    pub header: bool,
    /// HTML only: open the print dialog when the page is opened.
    pub auto_print: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        ExportOptions {
            format: Format::Text,
            report: Report::Files,
            layout: Layout::Grouped,
            encoding: OutputEncoding::Utf8,
            max_lines: None,
            surrounding: false,
            columns: Field::DEFAULT.to_vec(),
            header: true,
            auto_print: false,
        }
    }
}

struct Encoded<W: Write> {
    inner: W,
    encoding: OutputEncoding,
    started: bool,
}

impl<W: Write> Encoded<W> {
    fn write_str(&mut self, s: &str) -> io::Result<()> {
        if !self.started {
            self.started = true;
            match self.encoding {
                OutputEncoding::Utf8Bom => self.inner.write_all(&[0xEF, 0xBB, 0xBF])?,
                OutputEncoding::Utf16Le => self.inner.write_all(&[0xFF, 0xFE])?,
                OutputEncoding::Utf16Be => self.inner.write_all(&[0xFE, 0xFF])?,
                _ => {}
            }
        }
        match self.encoding {
            OutputEncoding::Utf8 | OutputEncoding::Utf8Bom => self.inner.write_all(s.as_bytes()),
            OutputEncoding::Ascii => {
                let bytes: Vec<u8> = s
                    .chars()
                    .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
                    .collect();
                self.inner.write_all(&bytes)
            }
            OutputEncoding::Utf16Le => {
                let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
                self.inner.write_all(&bytes)
            }
            OutputEncoding::Utf16Be => {
                let bytes: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
                self.inner.write_all(&bytes)
            }
        }
    }
}

/// Counts of one matched term.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TermCount {
    pub hits: u64,
    pub files: u64,
}

/// How often each matched text occurs in a result's collected lines (case-insensitive).
pub fn term_counts(hit: &FileHit) -> BTreeMap<String, u64> {
    let mut counts = BTreeMap::new();
    for line in &hit.lines {
        for &(s, e) in &line.spans {
            if let Some(t) = line.text.get(s..e) {
                *counts.entry(t.to_lowercase()).or_insert(0) += 1;
            }
        }
    }
    counts
}

/// Writes search results incrementally: call [`Exporter::begin`], then [`Exporter::file`] /
/// [`Exporter::message`] as events arrive, then [`Exporter::finish`].
pub struct Exporter<W: Write> {
    out: Encoded<W>,
    opts: ExportOptions,
    header_written: bool,
    terms: BTreeMap<String, TermCount>,
}

/// Formats a timestamp as local `YYYY-MM-DD HH:MM:SS`.
pub fn format_time(t: Option<SystemTime>) -> String {
    t.and_then(|t| jiff::Timestamp::try_from(t).ok())
        .map(|ts| {
            ts.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

/// Text that a spreadsheet would run as a formula gets a leading apostrophe, which marks it as
/// text: file names and contents may come from anybody.
fn as_text(s: &str) -> std::borrow::Cow<'_, str> {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) && s.parse::<f64>().is_err() {
        format!("'{s}").into()
    } else {
        s.into()
    }
}

fn csv_field(s: &str) -> String {
    let s = as_text(s);
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.into_owned()
    }
}

fn tab_field(s: &str) -> String {
    one_line(&as_text(s))
}

fn one_line(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

pub(crate) fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML 1.0 can't hold these, not even as references.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r')
                || matches!(c, '\u{fffe}' | '\u{ffff}') =>
            {
                out.push(char::REPLACEMENT_CHARACTER);
            }
            c => out.push(c),
        }
    }
    out
}

fn html_line(line: &LineHit) -> String {
    let mut out = String::new();
    let mut pos = 0;
    for &(s, e) in &line.spans {
        if s < pos
            || e > line.text.len()
            || !line.text.is_char_boundary(s)
            || !line.text.is_char_boundary(e)
        {
            continue;
        }
        out.push_str(&xml_escape(&line.text[pos..s]));
        out.push_str("<mark>");
        out.push_str(&xml_escape(&line.text[s..e]));
        out.push_str("</mark>");
        pos = e;
    }
    out.push_str(&xml_escape(&line.text[pos..]));
    out
}

const HTML_STYLE: &str = "body{font-family:sans-serif;margin:1.5em}table{border-collapse:collapse;margin-bottom:1em}\
td,th{border:1px solid #ccc;padding:2px 6px;text-align:left;vertical-align:top}th{background:#f2f2f2}\
td.n{text-align:right;color:#666}mark{background:#ffe066}pre{margin:0;white-space:pre-wrap}\
h3{margin:1.2em 0 .2em;font-size:1em;word-break:break-all}p.meta{margin:0 0 .4em;color:#555}\
@media print{body{margin:0}h3{break-after:avoid}tr{break-inside:avoid}}";

impl<W: Write> Exporter<W> {
    pub fn new(writer: W, opts: ExportOptions) -> Self {
        Exporter {
            out: Encoded {
                inner: writer,
                encoding: opts.encoding,
                started: false,
            },
            opts,
            header_written: false,
            terms: BTreeMap::new(),
        }
    }

    fn with_lines(&self) -> bool {
        self.opts.report == Report::Lines
    }

    fn lines<'h>(&self, hit: &'h FileHit) -> &'h [LineHit] {
        let n = self
            .opts
            .max_lines
            .unwrap_or(usize::MAX)
            .min(hit.lines.len());
        &hit.lines[..n]
    }

    fn columns(&self) -> &[Field] {
        if self.opts.columns.is_empty() {
            &Field::DEFAULT
        } else {
            &self.opts.columns
        }
    }

    fn header_row(&self, sep: &str, extra: &[&str]) -> String {
        if !self.opts.header {
            return String::new();
        }
        let mut cells: Vec<&str> = self.columns().iter().map(|c| c.label()).collect();
        cells.extend_from_slice(extra);
        format!("{}\n", cells.join(sep))
    }

    /// Writes the document header (called automatically by the other methods if needed).
    pub fn begin(&mut self) -> io::Result<()> {
        if self.header_written {
            return Ok(());
        }
        self.header_written = true;
        let content = self.with_lines();
        let report = self.opts.report;
        let header = match (self.opts.format, report) {
            (Format::Csv, Report::Errors) if self.opts.header => "Level,Path,Message\n".to_string(),
            (Format::TsvTable, Report::Errors) if self.opts.header => {
                "Level\tPath\tMessage\n".to_string()
            }
            (Format::Csv, Report::Terms) if self.opts.header => "Term,Hits,Files\n".into(),
            (Format::TsvTable, Report::Terms) if self.opts.header => "Term\tHits\tFiles\n".into(),
            (Format::Text, Report::Terms) if self.opts.header => {
                format!("{:>8}  {:>6}  Term\n", "Hits", "Files")
            }
            (Format::Csv, Report::TermsByFile) => self.header_row(",", &["Term", "Hits"]),
            (Format::TsvTable, Report::TermsByFile) => self.header_row("\t", &["Term", "Hits"]),
            (Format::Csv, Report::Files | Report::Lines) if content => {
                self.header_row(",", &["Line", "Text"])
            }
            (Format::Csv, Report::Files | Report::Lines) => self.header_row(",", &[]),
            (Format::TsvTable, Report::Files | Report::Lines) if content => {
                self.header_row("\t", &["Line", "Text"])
            }
            (Format::TsvTable, Report::Files | Report::Lines) => self.header_row("\t", &[]),
            (Format::Xml, _) => format!(
                "<?xml version=\"1.0\" encoding=\"{}\"?>\n<wedjat-results version=\"{}\" report=\"{}\">\n",
                self.opts.encoding.xml_name(),
                wedjat_core::VERSION,
                match report {
                    Report::Files => "files",
                    Report::Lines => "lines",
                    Report::Terms => "terms",
                    Report::TermsByFile => "terms-by-file",
                    Report::Errors => "errors",
                }
            ),
            (Format::Html, _) => {
                let mut h = format!(
                    "<!DOCTYPE html>\n<html><head><meta charset=\"{}\"><title>Wedjat results</title>\
                     <style>{HTML_STYLE}</style>{}</head><body>\n",
                    self.opts.encoding.xml_name(),
                    if self.opts.auto_print {
                        "<script>window.addEventListener('load',()=>window.print())</script>"
                    } else {
                        ""
                    }
                );
                if report == Report::Files {
                    h.push_str("<table>\n");
                    if self.opts.header {
                        h.push_str("<tr>");
                        for c in self.columns() {
                            h.push_str(&format!("<th>{}</th>", c.label()));
                        }
                        h.push_str("</tr>\n");
                    }
                } else if report == Report::Terms {
                    h.push_str("<table>\n");
                    if self.opts.header {
                        h.push_str("<tr><th>Term</th><th>Hits</th><th>Files</th></tr>\n");
                    }
                }
                h
            }
            _ => String::new(),
        };
        self.out.write_str(&header)
    }

    fn row(&self, hit: &FileHit, field: fn(&str) -> String, sep: &str) -> String {
        self.columns()
            .iter()
            .map(|c| field(&c.value(hit)))
            .collect::<Vec<_>>()
            .join(sep)
    }

    fn xml_attributes(&self, hit: &FileHit) -> String {
        let mut s = format!("path=\"{}\"", xml_escape(&hit.path.to_string_lossy()));
        for c in self.columns() {
            if *c == Field::Path {
                continue;
            }
            let v = c.value(hit);
            if *c == Field::Container && v.is_empty() {
                continue;
            }
            s.push_str(&format!(" {}=\"{}\"", c.id(), xml_escape(&v)));
        }
        if hit.is_dir {
            s.push_str(" folder-item=\"true\"");
        }
        s
    }

    fn html_meta(&self, hit: &FileHit) -> String {
        self.columns()
            .iter()
            .filter(|c| !matches!(c, Field::Name | Field::Folder | Field::Path))
            .map(|c| format!("{}: {}", c.label(), xml_escape(&c.value(hit))))
            .collect::<Vec<_>>()
            .join(" &middot; ")
    }

    /// Writes one result.
    pub fn file(&mut self, hit: &FileHit) -> io::Result<()> {
        match self.opts.report {
            Report::Errors => return Ok(()),
            Report::Terms => {
                for (term, n) in term_counts(hit) {
                    let c = self.terms.entry(term).or_default();
                    c.hits += n;
                    c.files += 1;
                }
                return Ok(());
            }
            Report::TermsByFile => return self.terms_of_file(hit),
            Report::Files | Report::Lines => {}
        }
        self.begin()?;
        let path = hit.path.to_string_lossy();
        let mut s = String::new();
        let content = self.with_lines();
        let lines = self.lines(hit);
        match self.opts.format {
            Format::Text if self.opts.layout == Layout::Rows && content && !lines.is_empty() => {
                for l in lines {
                    s.push_str(&format!(
                        "{path}\t{}\t{}\n",
                        hit.place(l),
                        one_line(&l.text)
                    ));
                }
            }
            Format::Text => {
                s.push_str(&path);
                s.push('\n');
                if content {
                    for l in lines {
                        if self.opts.surrounding {
                            let first = l.number.saturating_sub(l.before.len() as u64);
                            for (i, b) in l.before.iter().enumerate() {
                                s.push_str(&format!("{:>8}- {b}\n", first + i as u64));
                            }
                        }
                        s.push_str(&format!("{:>8}: {}\n", hit.place(l), l.text));
                        if self.opts.surrounding {
                            for (i, a) in l.after.iter().enumerate() {
                                s.push_str(&format!("{:>8}- {a}\n", l.number + 1 + i as u64));
                            }
                        }
                    }
                    if !lines.is_empty() {
                        s.push('\n');
                    }
                }
            }
            Format::Csv | Format::TsvTable => {
                let (field, sep): (fn(&str) -> String, &str) = if self.opts.format == Format::Csv {
                    (csv_field, ",")
                } else {
                    (tab_field, "\t")
                };
                let base = self.row(hit, field, sep);
                if content && !lines.is_empty() {
                    for l in lines {
                        s.push_str(&format!(
                            "{base}{sep}{}{sep}{}\n",
                            hit.place(l),
                            field(&l.text)
                        ));
                    }
                } else if content {
                    s.push_str(&format!("{base}{sep}{sep}\n"));
                } else {
                    s.push_str(&base);
                    s.push('\n');
                }
            }
            Format::Tsv => {
                s.push_str(&self.row(hit, tab_field, "\t"));
                s.push('\n');
                if content {
                    for l in lines {
                        s.push_str(&format!("\t{}\t{}\n", hit.place(l), tab_field(&l.text)));
                    }
                }
            }
            Format::Xml => {
                s.push_str(&format!("  <file {}", self.xml_attributes(hit)));
                if content && !lines.is_empty() {
                    s.push_str(">\n");
                    for l in lines {
                        s.push_str(&format!(
                            "    <line number=\"{}\">{}</line>\n",
                            hit.place(l),
                            xml_escape(&l.text)
                        ));
                    }
                    s.push_str("  </file>\n");
                } else {
                    s.push_str("/>\n");
                }
            }
            Format::Html if !content => {
                s.push_str("<tr>");
                for c in self.columns() {
                    let class = if matches!(c, Field::Size | Field::Hits | Field::MatchedLines) {
                        " class=\"n\""
                    } else {
                        ""
                    };
                    s.push_str(&format!("<td{class}>{}</td>", xml_escape(&c.value(hit))));
                }
                s.push_str("</tr>\n");
            }
            Format::Html => {
                s.push_str(&format!(
                    "<h3>{}</h3>\n<p class=\"meta\">{}</p>\n",
                    xml_escape(&path),
                    self.html_meta(hit)
                ));
                if !lines.is_empty() {
                    s.push_str("<table>\n");
                    for l in lines {
                        s.push_str(&format!(
                            "<tr><td class=\"n\">{}</td><td><pre>{}</pre></td></tr>\n",
                            hit.place(l),
                            html_line(l)
                        ));
                    }
                    s.push_str("</table>\n");
                }
            }
        }
        self.out.write_str(&s)
    }

    fn terms_of_file(&mut self, hit: &FileHit) -> io::Result<()> {
        let counts = term_counts(hit);
        if counts.is_empty() {
            return Ok(());
        }
        self.begin()?;
        for (term, n) in &counts {
            let c = self.terms.entry(term.clone()).or_default();
            c.hits += n;
            c.files += 1;
        }
        let path = hit.path.to_string_lossy();
        let mut s = String::new();
        match self.opts.format {
            Format::Text => {
                s.push_str(&format!("{path}\n"));
                for (term, n) in &counts {
                    s.push_str(&format!("{n:>8}  {term}\n"));
                }
                s.push('\n');
            }
            Format::Csv | Format::TsvTable => {
                let (field, sep): (fn(&str) -> String, &str) = if self.opts.format == Format::Csv {
                    (csv_field, ",")
                } else {
                    (tab_field, "\t")
                };
                let base = self.row(hit, field, sep);
                for (term, n) in &counts {
                    s.push_str(&format!("{base}{sep}{}{sep}{n}\n", field(term)));
                }
            }
            Format::Tsv => {
                s.push_str(&self.row(hit, tab_field, "\t"));
                s.push('\n');
                for (term, n) in &counts {
                    s.push_str(&format!("\t{}\t{n}\n", tab_field(term)));
                }
            }
            Format::Xml => {
                s.push_str(&format!("  <file {}>\n", self.xml_attributes(hit)));
                for (term, n) in &counts {
                    s.push_str(&format!(
                        "    <term text=\"{}\" hits=\"{n}\"/>\n",
                        xml_escape(term)
                    ));
                }
                s.push_str("  </file>\n");
            }
            Format::Html => {
                s.push_str(&format!("<h3>{}</h3>\n<table>\n", xml_escape(&path)));
                if self.opts.header {
                    s.push_str("<tr><th>Term</th><th>Hits</th></tr>\n");
                }
                for (term, n) in &counts {
                    s.push_str(&format!(
                        "<tr><td>{}</td><td class=\"n\">{n}</td></tr>\n",
                        xml_escape(term)
                    ));
                }
                s.push_str("</table>\n");
            }
        }
        self.out.write_str(&s)
    }

    /// Totals per term, most frequent first, for the term reports.
    pub fn term_totals(&self) -> Vec<(String, TermCount)> {
        let mut v: Vec<(String, TermCount)> =
            self.terms.iter().map(|(k, c)| (k.clone(), *c)).collect();
        v.sort_by(|a, b| b.1.hits.cmp(&a.1.hits).then_with(|| a.0.cmp(&b.0)));
        v
    }

    fn write_term_totals(&mut self) -> io::Result<()> {
        let totals = self.term_totals();
        let mut s = String::new();
        for (term, c) in &totals {
            match self.opts.format {
                Format::Text => s.push_str(&format!("{:>8}  {:>6}  {term}\n", c.hits, c.files)),
                Format::Csv => s.push_str(&format!("{},{},{}\n", csv_field(term), c.hits, c.files)),
                Format::Tsv | Format::TsvTable => {
                    s.push_str(&format!("{}\t{}\t{}\n", tab_field(term), c.hits, c.files));
                }
                Format::Xml => s.push_str(&format!(
                    "  <term text=\"{}\" hits=\"{}\" files=\"{}\"/>\n",
                    xml_escape(term),
                    c.hits,
                    c.files
                )),
                Format::Html => s.push_str(&format!(
                    "<tr><td>{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td></tr>\n",
                    xml_escape(term),
                    c.hits,
                    c.files
                )),
            }
        }
        if self.opts.format == Format::Html {
            s.push_str("</table>\n");
        }
        self.out.write_str(&s)
    }

    /// Writes a message (only for the errors report).
    pub fn message(&mut self, m: &Message) -> io::Result<()> {
        if self.opts.report != Report::Errors {
            return Ok(());
        }
        self.begin()?;
        let level = match m.level {
            MessageLevel::Info => "info",
            MessageLevel::Warning => "warning",
            MessageLevel::Error => "error",
        };
        let path = m
            .path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let s = match self.opts.format {
            Format::Csv => format!("{level},{},{}\n", csv_field(&path), csv_field(&m.text)),
            Format::Tsv | Format::TsvTable => {
                format!("{level}\t{}\t{}\n", tab_field(&path), tab_field(&m.text))
            }
            Format::Xml => format!(
                "  <message level=\"{level}\" path=\"{}\">{}</message>\n",
                xml_escape(&path),
                xml_escape(&m.text)
            ),
            Format::Html => format!(
                "<p><b>{level}</b> {} {}</p>\n",
                xml_escape(&path),
                xml_escape(&m.text)
            ),
            Format::Text if path.is_empty() => format!("{level}: {}\n", m.text),
            Format::Text => format!("{level}: {path}: {}\n", m.text),
        };
        self.out.write_str(&s)
    }

    /// Writes the footer and flushes.
    pub fn finish(&mut self, stats: &Stats) -> io::Result<()> {
        self.begin()?;
        if self.opts.report == Report::Terms {
            self.write_term_totals()?;
        }
        let table_open = self.opts.format == Format::Html && self.opts.report == Report::Files;
        let footer = match self.opts.format {
            Format::Xml => format!(
                "  <summary found=\"{}\" hits=\"{}\" searched=\"{}\" checked=\"{}\" errors=\"{}\" elapsed-ms=\"{}\"/>\n</wedjat-results>\n",
                stats.found_files,
                stats.hits,
                stats.searched_files,
                stats.checked_files,
                stats.errors,
                stats.elapsed.as_millis()
            ),
            Format::Html => format!(
                "{}<hr><p>{} item(s) found, {} hit(s), {} file(s) searched in {:.2} s.</p>\n</body></html>\n",
                if table_open { "</table>\n" } else { "" },
                stats.found_files,
                stats.hits,
                stats.searched_files,
                stats.elapsed.as_secs_f64()
            ),
            _ => String::new(),
        };
        self.out.write_str(&footer)?;
        self.out.inner.flush()
    }

    /// Returns the underlying writer.
    pub fn into_inner(self) -> W {
        self.out.inner
    }
}

/// Exports a complete set of results in one call (for saved results, the clipboard, printing).
pub fn export_all<W: Write, H: Borrow<FileHit>>(
    writer: W,
    opts: ExportOptions,
    hits: &[H],
    messages: &[Message],
    stats: &Stats,
) -> io::Result<W> {
    let mut e = Exporter::new(writer, opts);
    e.begin()?;
    for h in hits {
        e.file(h.borrow())?;
    }
    for m in messages {
        e.message(m)?;
    }
    e.finish(stats)?;
    Ok(e.into_inner())
}

/// Exports through an XSLT stylesheet: the results are written as XML, transformed, and the
/// result is written in the chosen encoding.
pub fn export_with_xslt<W: Write, H: Borrow<FileHit>>(
    writer: W,
    opts: ExportOptions,
    stylesheet: &str,
    hits: &[H],
    messages: &[Message],
    stats: &Stats,
) -> Result<W, String> {
    let xml_opts = ExportOptions {
        format: Format::Xml,
        encoding: OutputEncoding::Utf8,
        ..opts.clone()
    };
    let xml = export_all(Vec::new(), xml_opts, hits, messages, stats).map_err(|e| e.to_string())?;
    let xml = String::from_utf8(xml).map_err(|e| e.to_string())?;
    let out = xslt::transform(&xml, stylesheet)?;
    let mut enc = Encoded {
        inner: writer,
        encoding: opts.encoding,
        started: false,
    };
    enc.write_str(&out).map_err(|e| e.to_string())?;
    enc.inner.flush().map_err(|e| e.to_string())?;
    Ok(enc.inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn hit() -> FileHit {
        FileHit {
            path: PathBuf::from("/d/a,b.txt"),
            name: "a,b.txt".into(),
            folder: PathBuf::from("/d"),
            is_dir: false,
            size: 12,
            modified: None,
            created: None,
            accessed: None,
            depth: 1,
            hit_count: 1,
            matched_lines: 1,
            lines: vec![LineHit {
                number: 3,
                text: "a <river> \"x\"".into(),
                spans: vec![(3, 8)],
                before: vec!["two".into()],
                after: vec![],
            }],
            encoding: Some("UTF-8".into()),
            source: None,
        }
    }

    fn export(opts: ExportOptions) -> String {
        let mut e = Exporter::new(Vec::new(), opts);
        e.begin().unwrap();
        e.file(&hit()).unwrap();
        e.finish(&Stats::default()).unwrap();
        String::from_utf8(e.into_inner()).unwrap()
    }

    fn contents(format: Format) -> ExportOptions {
        ExportOptions {
            format,
            report: Report::Lines,
            ..ExportOptions::default()
        }
    }

    #[test]
    fn text_formats() {
        assert_eq!(export(ExportOptions::default()), "/d/a,b.txt\n");
        let with_ctx = ExportOptions {
            surrounding: true,
            ..contents(Format::Text)
        };
        assert_eq!(
            export(with_ctx),
            "/d/a,b.txt\n       2- two\n       3: a <river> \"x\"\n\n"
        );
        let tab = ExportOptions {
            layout: Layout::Rows,
            ..contents(Format::Text)
        };
        assert_eq!(export(tab), "/d/a,b.txt\t3\ta <river> \"x\"\n");
    }

    #[test]
    fn csv_quotes_fields() {
        let out = export(contents(Format::Csv));
        assert_eq!(
            out,
            "Name,Folder,Size,Modified,Hits,Line,Text\n\"a,b.txt\",/d,12,,1,3,\"a <river> \"\"x\"\"\"\n"
        );
    }

    #[test]
    fn xml_and_html_escape() {
        let xml = export(contents(Format::Xml));
        assert!(xml.contains("<line number=\"3\">a &lt;river&gt; &quot;x&quot;</line>"));
        assert!(xml.ends_with("</wedjat-results>\n"));
        let html = export(contents(Format::Html));
        assert!(html.contains("a &lt;<mark>river</mark>&gt; &quot;x&quot;"));
    }

    #[test]
    fn encodings() {
        let mut e = Exporter::new(
            Vec::new(),
            ExportOptions {
                encoding: OutputEncoding::Utf16Le,
                ..ExportOptions::default()
            },
        );
        e.file(&hit()).unwrap();
        let bytes = e.into_inner();
        assert_eq!(&bytes[..4], &[0xFF, 0xFE, b'/', 0]);
        let mut e = Exporter::new(
            Vec::new(),
            ExportOptions {
                encoding: OutputEncoding::Ascii,
                ..ExportOptions::default()
            },
        );
        let mut h = hit();
        h.path = PathBuf::from("/d/é.txt");
        e.file(&h).unwrap();
        assert_eq!(e.into_inner(), b"/d/?.txt\n");
    }

    #[test]
    fn columns_headers_and_terms() {
        let cols = ExportOptions {
            format: Format::Csv,
            columns: vec![Field::Path, Field::Type, Field::Hits],
            header: false,
            ..ExportOptions::default()
        };
        assert_eq!(export(cols), "\"/d/a,b.txt\",txt,1\n");
        let terms = ExportOptions {
            format: Format::Csv,
            report: Report::Terms,
            ..ExportOptions::default()
        };
        assert_eq!(export(terms), "Term,Hits,Files\nriver,1,1\n");
        let by_file = ExportOptions {
            format: Format::Text,
            report: Report::TermsByFile,
            ..ExportOptions::default()
        };
        assert_eq!(export(by_file), "/d/a,b.txt\n       1  river\n\n");
    }

    #[test]
    fn errors_report() {
        let mut e = Exporter::new(
            Vec::new(),
            ExportOptions {
                report: Report::Errors,
                ..ExportOptions::default()
            },
        );
        e.file(&hit()).unwrap();
        e.message(&Message {
            level: MessageLevel::Error,
            path: Some(PathBuf::from("/x")),
            text: "denied".into(),
        })
        .unwrap();
        assert_eq!(
            String::from_utf8(e.into_inner()).unwrap(),
            "error: /x: denied\n"
        );
    }

    #[test]
    fn hostile_text() {
        assert_eq!(csv_field("=1+1"), "'=1+1");
        assert_eq!(csv_field("@a,b"), "\"'@a,b\"");
        assert_eq!(tab_field("+cmd\tx"), "'+cmd x");
        assert_eq!(csv_field("-12.5"), "-12.5");
        assert_eq!(xml_escape("a\u{1}<b"), "a\u{fffd}&lt;b");
    }
}
