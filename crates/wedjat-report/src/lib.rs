// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Streaming result exporters: text, CSV, tab-separated, XML and HTML, in a choice of output
//! encodings. Results are written as they arrive, so exports of any size use little memory.

use std::io::{self, Write};
use std::time::SystemTime;
use wedjat_core::{FileHit, LineHit, Message, MessageLevel, Stats};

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

/// Export settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportOptions {
    pub format: Format,
    pub report: Report,
    pub layout: Layout,
    pub encoding: OutputEncoding,
    /// Maximum lines written per file (`None` = all that were collected).
    pub max_lines: Option<usize>,
    /// Write the surrounding lines captured with each hit.
    pub surrounding: bool,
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

/// Writes search results incrementally: call [`Exporter::begin`], then [`Exporter::file`] /
/// [`Exporter::message`] as events arrive, then [`Exporter::finish`].
pub struct Exporter<W: Write> {
    out: Encoded<W>,
    opts: ExportOptions,
    header_written: bool,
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

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn tab_field(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {
                out.push_str(&format!("&#x{:X};", c as u32));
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

    /// Writes the document header (called automatically by the other methods if needed).
    pub fn begin(&mut self) -> io::Result<()> {
        if self.header_written {
            return Ok(());
        }
        self.header_written = true;
        let content = self.with_lines();
        let header = match (self.opts.format, self.opts.report) {
            (Format::Csv, Report::Errors) => "Level,Path,Message\n".to_string(),
            (Format::TsvTable, Report::Errors) => "Level\tPath\tMessage\n".to_string(),
            (Format::Csv, _) if content => "Name,Folder,Size,Modified,Hits,Line,Text\n".into(),
            (Format::Csv, _) => "Name,Folder,Size,Modified,Hits\n".into(),
            (Format::TsvTable, _) if content => {
                "Name\tFolder\tSize\tModified\tHits\tLine\tText\n".into()
            }
            (Format::TsvTable, _) => "Name\tFolder\tSize\tModified\tHits\n".into(),
            (Format::Xml, _) => format!(
                "<?xml version=\"1.0\" encoding=\"{}\"?>\n<wedjat-results version=\"{}\">\n",
                self.opts.encoding.xml_name(),
                wedjat_core::VERSION
            ),
            (Format::Html, _) => format!(
                "<!DOCTYPE html>\n<html><head><meta charset=\"{}\"><title>Wedjat results</title>\
                 <style>body{{font-family:sans-serif}}table{{border-collapse:collapse}}\
                 td,th{{border:1px solid #ccc;padding:2px 6px;text-align:left}}\
                 td.n{{text-align:right;color:#666}}mark{{background:#ffe066}}\
                 pre{{margin:0;white-space:pre-wrap}}</style></head><body>\n",
                self.opts.encoding.xml_name()
            ),
            _ => String::new(),
        };
        self.out.write_str(&header)
    }

    /// Writes one result.
    pub fn file(&mut self, hit: &FileHit) -> io::Result<()> {
        if self.opts.report == Report::Errors {
            return Ok(());
        }
        self.begin()?;
        let path = hit.path.to_string_lossy();
        let folder = hit.folder.to_string_lossy();
        let modified = format_time(hit.modified);
        let mut s = String::new();
        let content = self.with_lines();
        let lines = self.lines(hit);
        match self.opts.format {
            Format::Text if self.opts.layout == Layout::Rows && content && !lines.is_empty() => {
                for l in lines {
                    s.push_str(&format!("{path}\t{}\t{}\n", l.number, tab_field(&l.text)));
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
                        s.push_str(&format!("{:>8}: {}\n", l.number, l.text));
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
                let (field, sep): (fn(&str) -> String, char) = if self.opts.format == Format::Csv {
                    (csv_field, ',')
                } else {
                    (tab_field, '\t')
                };
                let base = [
                    field(&hit.name),
                    field(&folder),
                    hit.size.to_string(),
                    field(&modified),
                    hit.hit_count.to_string(),
                ]
                .join(&sep.to_string());
                if content && !lines.is_empty() {
                    for l in lines {
                        s.push_str(&format!("{base}{sep}{}{sep}{}\n", l.number, field(&l.text)));
                    }
                } else if content {
                    s.push_str(&format!("{base}{sep}{sep}\n"));
                } else {
                    s.push_str(&base);
                    s.push('\n');
                }
            }
            Format::Tsv => {
                s.push_str(&format!(
                    "{}\t{}\t{}\t{}\t{}\n",
                    tab_field(&hit.name),
                    tab_field(&folder),
                    hit.size,
                    modified,
                    hit.hit_count
                ));
                if content {
                    for l in lines {
                        s.push_str(&format!("\t{}\t{}\n", l.number, tab_field(&l.text)));
                    }
                }
            }
            Format::Xml => {
                s.push_str(&format!(
                    "  <file path=\"{}\" name=\"{}\" folder=\"{}\" size=\"{}\" modified=\"{}\" hits=\"{}\"{}",
                    xml_escape(&path),
                    xml_escape(&hit.name),
                    xml_escape(&folder),
                    hit.size,
                    xml_escape(&modified),
                    hit.hit_count,
                    if hit.is_dir { " folder-item=\"true\"" } else { "" }
                ));
                if let Some(src) = &hit.source {
                    s.push_str(&format!(
                        " container=\"{}\"",
                        xml_escape(&src.container.to_string_lossy())
                    ));
                }
                if content && !lines.is_empty() {
                    s.push_str(">\n");
                    for l in lines {
                        s.push_str(&format!(
                            "    <line number=\"{}\">{}</line>\n",
                            l.number,
                            xml_escape(&l.text)
                        ));
                    }
                    s.push_str("  </file>\n");
                } else {
                    s.push_str("/>\n");
                }
            }
            Format::Html => {
                s.push_str(&format!(
                    "<h3>{}</h3>\n<p>{} bytes &middot; modified {} &middot; {} hit(s)</p>\n",
                    xml_escape(&path),
                    hit.size,
                    xml_escape(&modified),
                    hit.hit_count
                ));
                if content && !lines.is_empty() {
                    s.push_str("<table>\n");
                    for l in lines {
                        s.push_str(&format!(
                            "<tr><td class=\"n\">{}</td><td><pre>{}</pre></td></tr>\n",
                            l.number,
                            html_line(l)
                        ));
                    }
                    s.push_str("</table>\n");
                }
            }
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
                "<hr><p>{} item(s) found, {} hit(s), {} file(s) searched in {:.2} s.</p>\n</body></html>\n",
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
}
