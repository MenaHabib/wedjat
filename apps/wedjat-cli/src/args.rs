// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Command-line parsing: `wedjat-cli [OPTIONS] [LOCATION]...`.
//!
//! Long options accept their value as the next argument or after `=` (`--name=*.txt`).

use std::path::PathBuf;
use wedjat_core::{
    AttributeFilter, DateSpec, ExprType, FuzzySensitivity, HashAlgorithm, LocationSyntax, OrderBy,
    Preset, RegexSyntax, SearchCriteria, SearchMethod, SearchOptions, Tri,
};
use wedjat_report::copy::{CopyOptions, Destination, Duplicates, Structure};
use wedjat_report::{ExportOptions, Field, Format, Layout, OutputEncoding, Report};

/// Everything the command line asked for.
#[derive(Debug)]
pub struct Cli {
    pub criteria: SearchCriteria,
    pub options: SearchOptions,
    pub export: ExportOptions,
    pub output: Option<PathBuf>,
    pub append: bool,
    pub quiet: bool,
    pub stats: bool,
    /// Custom format: an XSLT stylesheet applied to the XML export.
    pub xslt: Option<PathBuf>,
    /// Copy the found files here when the search ends.
    pub copy_to: Option<Destination>,
    pub copy: CopyOptions,
    /// Use this index or index group (see wedjat-idx) to find candidate files.
    pub index: Option<String>,
    /// Also search files whose words are not in the index.
    pub index_check_all: bool,
}

/// What to do.
#[derive(Debug)]
pub enum Action {
    Search(Box<Cli>),
    Help,
    Version,
    ListFormats,
    ListXslt,
    XsltSample(String),
    ListOcr(Option<PathBuf>),
}

pub const HELP: &str = "\
Usage: wedjat-cli [OPTIONS] [LOCATION]...

Searches files by name, content, date, size and attributes, and writes the results to the
console or a file. LOCATION defaults to the current folder. Each location may use the location
syntax: !path (exclude), folder:NAME (only below matching folders), skip:NAME (prune matching
folders), @file (read locations from a file), <Documents> and other standard folders, %VAR%
and ${VAR}.

What to find
  -n, --name <EXPR>            File-name expression (default type: wildcard, e.g. *.txt;*.md)
  -t, --text <EXPR>            Content expression (default type: boolean, e.g. invoice AND paid)
      --name-type <TYPE>       wildcard, regex, boolean, plain, boolean-regex, word, fuzzy
      --text-type <TYPE>       boolean, regex, multiline, plain, boolean-regex, word, fuzzy,
                               hash, hex (exact bytes, e.g. DE AD ?? EF; ?? is any byte)
      --location-syntax <S>    How folder filters are read: plain (default), regex, boolean
      --name-case              Match case in file names
      --text-case              Match case in contents
      --invert-name            Report items whose names do NOT match --name
      --whole-file             Evaluate Boolean content expressions across the whole file
      --no-recurse             Do not search subfolders
      --modified-after <DATE>  Also --modified-before, --created-after, --created-before,
                               --accessed-after, --accessed-before. DATE is fixed
                               (2026-12-21, 21 Dec 2026) or relative (today -2 days,
                               start of month, now -3 hours)
      --size-min <SIZE>        Also --size-max. SIZE like 500, 10KB, 2.5MB, 1GB
      --attr <LIST>            Required attributes, ! for absent: hidden,!readonly. Names:
                               archive, compressed, encrypted, indexed, folder, hidden,
                               offline, readonly, system, sparse
      --preset <P>             folders, files, documents, music, pictures, videos

How to match
      --regex <SYNTAX>         perl (default) or classic
      --accented-ranges        [a-z] in regular expressions also finds accented letters
      --near <N>               Default NEAR distance in characters (100)
      --fuzzy <LEVEL>          close, medium (default), loose
      --multiline-max <N>      Lines a multi-line regex match may span (10)
      --no-wildcards           Treat * and ? in Boolean terms literally
      --path-in-name           Match --name against the full path
      --name-in-text           Also match --text against the file name
      --path-in-text           Also match --text against the full path
      --hash <LIST>            Digests for --text-type hash: md5,sha1,sha256,sha512
      --utf8-ext <LIST>        Extensions read as UTF-8 when undetected, e.g. txt,log
      --exclude-binary         Skip files that look binary
      --cr-eol                 Also treat a lone CR as a line end
      --follow-links           Follow symbolic links
      --filter <LOCATIONS>     Extra location filters for every search (repeatable)
      --text-lists             Allow @file term lists in --text
      --no-name-lists          Do not read @file lists in --name
      --no-documents           Do not convert documents (Office, PDF, ...) to text
      --skip-formats <LIST>    Formats not to convert, e.g. pdf,exif (see --list-formats)
      --list-formats           List the document formats and exit
      --html-text              Search only the visible text of HTML pages
      --raw-fallback           Also search raw document data when the text has no match
      --text-cache             Cache converted document text for faster repeat searches
      --isolate-readers        Convert documents in a separate process (crash-safe)
      --reader-timeout <SECS>  Time limit per document with --isolate-readers (30)
      --converter <EXT=CMD>    Convert files of these types with a program that prints text,
                               e.g. dwg,dxf=dwg2txt {file} (repeatable)
      --script <FILE>          Lua script with file_filter(path, name, param) and/or
                               line_filter(number, text, param) functions
      --script-param <TEXT>    Value passed to the script's filters as param
      --ocr                    Recognise text in pictures and scanned PDFs (needs Tesseract)
      --ocr-lang <LIST>        Tesseract languages, e.g. eng+deu (see --list-ocr-langs)
      --tesseract <PATH>       The Tesseract program (found automatically otherwise)
      --ocr-pdf-all            Also recognise PDFs that have text of their own
      --no-ocr-pdf             Recognise pictures only, not PDF pages
      --no-ocr-cache           Do not keep recognised text in the cache
      --list-ocr-langs         Show the Tesseract program and its languages, and exit
      --no-archives            Do not search inside archives (zip, 7z, tar, gz, bz2, xz)
      --no-email               Do not search inside mail files (eml, mbox, msg, pst)
      --skip-containers <LIST> Container types not to open, e.g. 7z,pst
      --container-depth <N>    How many containers deep to look (3; 0 = none)
      --entry-max <SIZE>       Larger container entries are listed, not searched (256MB)
      --container-max <SIZE>   Larger archives are not opened (1GB)
      --no-attachments         Do not list mail attachments as items
      --attachment-prefix      Name attachments as: subject - file
      --body-items             Add each message body as a separate .txt item
      --keep-html              Search HTML message bodies with their markup
      --index <NAME>           Use an index or index group (see wedjat-idx) to find candidate
                               files. Only files the index knows are found, as they were at its
                               last update; what it leaves out is reported
      --index-check-all        Also search files whose words are not in the index (binary and
                               very large files)
      --threads <N>            Worker threads (default: one per CPU core)
      --low-priority           Give way to other programs (Windows and Linux)
      --method <M>             pipelined (default), inline, sorted[:name|size|modified|depth]

Output
  -o, --output <FILE>          Write results to FILE (default: the console)
      --append                 Append to FILE
  -l, --lines                  Show matching lines
  -C, --context <N>            Show N lines around each match (implies --lines)
      --max-lines <N>          Matching lines shown per file
      --max-line-chars <N>     Shorten long lines around the match (0 = never; default 5000)
  -f, --format <F>             text (default), csv, tsv, tsv-table, xml, html
      --report <R>             files, lines, terms, terms-by-file, errors
      --columns <LIST>         File columns for csv/tsv/xml/html, e.g. path,size,hits
                               (name, folder, path, size, modified, created, accessed,
                               hits, matched-lines, type, encoding, container)
      --no-header              Leave out column headers
      --xslt <FILE>            Write the XML export transformed by an XSLT stylesheet
      --list-xslt              Print the names of the example stylesheets and exit
      --xslt-sample <NAME>     Print an example stylesheet and exit
      --layout <L>             grouped (default) or rows (text format)
      --encoding <E>           utf8 (default), utf8-bom, utf16le, utf16be, ascii
      --stats                  Print statistics to the error stream

Copying found files
      --copy-to <PATH>         Copy found files to a folder, or into a ZIP if PATH ends in .zip
      --copy-structure <S>     flat (default), full (whole folder path) or common (below the
                               deepest shared folder)
      --copy-duplicates <D>    number (default), overwrite or skip
      --copy-containers        Copy the archive or mail file of entries found inside them
      --no-keep-times          Do not keep file times on copies
      --keep-read-only         Keep the read-only flag on copies
      --keep-attributes        Keep the hidden, system and archive attributes (Windows)
  -q, --quiet                  Do not print warnings
  -h, --help                   Show this help
  -V, --version                Show the version

Exit status: 0 = something found, 1 = nothing found, 2 = error.";

fn parse_date(value: &str) -> Result<DateSpec, String> {
    DateSpec::parse(value).map_err(|e| format!("invalid date '{value}': {e}"))
}

fn parse_num(value: &str, what: &str) -> Result<usize, String> {
    value
        .parse()
        .map_err(|_| format!("{what} must be a number, got '{value}'"))
}

fn name_type(v: &str) -> Result<ExprType, String> {
    Ok(match v {
        "wildcard" => ExprType::Wildcard,
        "regex" => ExprType::Regex,
        "boolean" => ExprType::Boolean,
        "plain" => ExprType::Plain,
        "boolean-regex" => ExprType::BooleanRegex,
        "word" => ExprType::WholeWord,
        "fuzzy" => ExprType::Fuzzy,
        _ => return Err(format!("unknown name type '{v}'")),
    })
}

fn text_type(v: &str) -> Result<ExprType, String> {
    Ok(match v {
        "boolean" => ExprType::Boolean,
        "regex" => ExprType::Regex,
        "multiline" => ExprType::MultiLineRegex,
        "plain" => ExprType::Plain,
        "boolean-regex" => ExprType::BooleanRegex,
        "word" => ExprType::WholeWord,
        "hash" => ExprType::FileHash,
        "hex" => ExprType::HexBytes,
        "fuzzy" => ExprType::Fuzzy,
        _ => return Err(format!("unknown text type '{v}'")),
    })
}

fn attributes(list: &str, filter: &mut AttributeFilter) -> Result<(), String> {
    for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (tri, name) = match item.strip_prefix('!') {
            Some(n) => (Tri::Off, n),
            None => (Tri::On, item),
        };
        let slot = match name {
            "archive" => &mut filter.archive,
            "compressed" => &mut filter.compressed,
            "encrypted" => &mut filter.encrypted,
            "indexed" => &mut filter.indexed,
            "folder" => &mut filter.folder,
            "hidden" => &mut filter.hidden,
            "offline" => &mut filter.offline,
            "readonly" => &mut filter.read_only,
            "system" => &mut filter.system,
            "sparse" => &mut filter.sparse,
            _ => return Err(format!("unknown attribute '{name}'")),
        };
        *slot = tri;
    }
    Ok(())
}

/// Parses the arguments (without the program name).
pub fn parse(args: &[String]) -> Result<Action, String> {
    let mut cli = Cli {
        criteria: SearchCriteria::default(),
        options: SearchOptions::default(),
        export: ExportOptions::default(),
        output: None,
        append: false,
        quiet: false,
        stats: false,
        xslt: None,
        copy_to: None,
        copy: CopyOptions::default(),
        index: None,
        index_check_all: false,
    };
    let mut locations: Vec<String> = Vec::new();
    let mut show_lines = false;
    let mut context: Option<usize> = None;
    let mut report_set = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if arg == "--" {
            locations.extend(args[i..].iter().cloned());
            break;
        }
        let (name, inline): (&str, Option<String>) = if let Some(long) = arg.strip_prefix("--") {
            match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            }
        } else if let Some(short) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
            let long = match short {
                "n" => "name",
                "t" => "text",
                "o" => "output",
                "l" => "lines",
                "C" => "context",
                "f" => "format",
                "q" => "quiet",
                "h" | "?" => "help",
                "V" => "version",
                _ => return Err(format!("unknown option '{arg}' (see --help)")),
            };
            (long, None)
        } else {
            locations.push(arg.clone());
            continue;
        };
        let mut value = || -> Result<String, String> {
            if let Some(v) = &inline {
                return Ok(v.clone());
            }
            let v = args
                .get(i)
                .cloned()
                .ok_or_else(|| format!("--{name} needs a value"))?;
            i += 1;
            Ok(v)
        };
        let c = &mut cli.criteria;
        let o = &mut cli.options;
        match name {
            "help" => return Ok(Action::Help),
            "version" => return Ok(Action::Version),
            "name" => c.file_name = value()?,
            "text" => c.content = value()?,
            "name-type" => c.file_name_type = name_type(&value()?)?,
            "text-type" => c.content_type = text_type(&value()?)?,
            "location-syntax" => {
                c.location_syntax = match value()?.as_str() {
                    "plain" => LocationSyntax::Plain,
                    "regex" => LocationSyntax::Regex,
                    "boolean" => LocationSyntax::Boolean,
                    other => return Err(format!("unknown location syntax '{other}'")),
                };
            }
            "name-case" => c.file_name_case_sensitive = true,
            "text-case" => c.content_case_sensitive = true,
            "invert-name" => c.file_name_exclude = true,
            "whole-file" => o.whole_file = true,
            "no-recurse" => c.subfolders = false,
            "modified-after" => c.modified_after = Some(parse_date(&value()?)?),
            "modified-before" => c.modified_before = Some(parse_date(&value()?)?),
            "created-after" => c.created_after = Some(parse_date(&value()?)?),
            "created-before" => c.created_before = Some(parse_date(&value()?)?),
            "accessed-after" => c.accessed_after = Some(parse_date(&value()?)?),
            "accessed-before" => c.accessed_before = Some(parse_date(&value()?)?),
            "size-min" => c.size_min = Some(wedjat_expr::size::parse_size(&value()?)?),
            "size-max" => c.size_max = Some(wedjat_expr::size::parse_size(&value()?)?),
            "attr" => attributes(&value()?, &mut c.attributes)?,
            "preset" => {
                c.preset = Some(match value()?.as_str() {
                    "folders" => Preset::FoldersOnly,
                    "files" => Preset::FilesOnly,
                    "documents" => Preset::Documents,
                    "music" => Preset::Music,
                    "pictures" => Preset::Pictures,
                    "videos" => Preset::Videos,
                    other => return Err(format!("unknown preset '{other}'")),
                });
            }
            "regex" => {
                o.regex_syntax = match value()?.as_str() {
                    "perl" => RegexSyntax::Perl,
                    "classic" => RegexSyntax::Classic,
                    other => return Err(format!("unknown regex syntax '{other}'")),
                };
            }
            "near" => o.near_distance = parse_num(&value()?, "--near")?,
            "fuzzy" => {
                o.fuzzy_sensitivity = match value()?.as_str() {
                    "close" => FuzzySensitivity::Close,
                    "medium" => FuzzySensitivity::Medium,
                    "loose" => FuzzySensitivity::Loose,
                    other => return Err(format!("unknown fuzzy level '{other}'")),
                };
            }
            "multiline-max" => o.multiline_max_lines = parse_num(&value()?, "--multiline-max")?,
            "no-wildcards" => o.boolean_wildcards = false,
            "path-in-name" => o.include_path_in_name = true,
            "name-in-text" => o.include_name_in_content = true,
            "path-in-text" => o.include_path_in_content = true,
            "hash" => {
                o.hash_algorithms = value()?
                    .split(',')
                    .map(|a| HashAlgorithm::parse(a).ok_or_else(|| format!("unknown hash '{a}'")))
                    .collect::<Result<_, _>>()?;
            }
            "utf8-ext" => {
                o.utf8_default_extensions =
                    value()?.split(',').map(|s| s.trim().to_string()).collect();
            }
            "exclude-binary" => o.exclude_binary = true,
            "cr-eol" => o.cr_line_ends = true,
            "accented-ranges" => o.accented_ranges = true,
            "low-priority" => o.low_priority = true,
            "follow-links" => o.follow_links = true,
            "filter" => o.global_filters.push(value()?),
            "text-lists" => o.content_list_files = true,
            "no-name-lists" => o.name_list_files = false,
            "no-documents" => o.documents.enabled = false,
            "skip-formats" => {
                for id in value()?.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if wedjat_core::DocumentFormat::from_id(id).is_none() {
                        return Err(format!("unknown format '{id}' (see --list-formats)"));
                    }
                    o.documents.disabled_formats.push(id.to_string());
                }
            }
            "list-formats" => return Ok(Action::ListFormats),
            "html-text" => o.documents.html_text_only = true,
            "raw-fallback" => o.documents.raw_fallback = true,
            "text-cache" => o.documents.cache = true,
            "isolate-readers" => o.documents.isolate = true,
            "reader-timeout" => {
                o.documents.timeout_secs = parse_num(&value()?, "--reader-timeout")? as u64;
            }
            "script" => {
                let path = value()?;
                let code = std::fs::read_to_string(&path)
                    .map_err(|e| format!("cannot read script {path}: {e}"))?;
                o.script
                    .get_or_insert_with(wedjat_core::ScriptOptions::default)
                    .code = code;
            }
            "script-param" => {
                o.script
                    .get_or_insert_with(wedjat_core::ScriptOptions::default)
                    .param = value()?;
            }
            "converter" => {
                let v = value()?;
                let (exts, command) = v
                    .split_once('=')
                    .ok_or_else(|| format!("--converter needs EXTENSIONS=COMMAND, got '{v}'"))?;
                o.documents.converters.push(wedjat_core::Converter {
                    extensions: exts
                        .split(',')
                        .map(|e| e.trim().trim_start_matches('.').to_string())
                        .filter(|e| !e.is_empty())
                        .collect(),
                    command: command.trim().to_string(),
                    timeout_secs: 0,
                });
            }
            "ocr" => o.documents.ocr.enabled = true,
            "ocr-lang" => {
                o.documents.ocr.enabled = true;
                o.documents.ocr.languages = value()?
                    .split(['+', ','])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            "tesseract" => o.documents.ocr.tesseract = Some(PathBuf::from(value()?)),
            "ocr-pdf-all" => o.documents.ocr.skip_pdfs_with_text = false,
            "no-ocr-pdf" => o.documents.ocr.pdfs = false,
            "no-ocr-cache" => o.documents.ocr.cache = false,
            "list-ocr-langs" => return Ok(Action::ListOcr(o.documents.ocr.tesseract.clone())),
            "no-archives" => o.containers.archives = false,
            "no-email" => o.containers.mail = false,
            "skip-containers" => {
                for id in value()?.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let known = wedjat_core::ContainerKind::ARCHIVE_IDS
                        .iter()
                        .chain(wedjat_core::ContainerKind::MAIL_IDS.iter())
                        .any(|k| k.eq_ignore_ascii_case(id));
                    if !known {
                        return Err(format!(
                            "unknown container type '{id}' (see --list-formats)"
                        ));
                    }
                    o.containers.disabled.push(id.to_ascii_lowercase());
                }
            }
            "container-depth" => {
                o.containers.max_depth = parse_num(&value()?, "--container-depth")?;
            }
            "entry-max" => o.containers.max_entry_bytes = wedjat_expr::size::parse_size(&value()?)?,
            "container-max" => {
                o.containers.max_container_bytes = wedjat_expr::size::parse_size(&value()?)?;
            }
            "no-attachments" => o.containers.attachments = false,
            "attachment-prefix" => o.containers.prefix_attachment_names = true,
            "body-items" => o.containers.body_items = true,
            "keep-html" => o.containers.strip_html = false,
            "threads" => o.threads = parse_num(&value()?, "--threads")?,
            "method" => {
                let v = value()?;
                o.method = match v.split_once(':') {
                    None if v == "pipelined" => SearchMethod::Pipelined,
                    None if v == "inline" => SearchMethod::Inline,
                    None if v == "sorted" => SearchMethod::Sorted(OrderBy::Default),
                    Some(("sorted", by)) => SearchMethod::Sorted(match by {
                        "name" => OrderBy::Name,
                        "size" => OrderBy::Size,
                        "modified" => OrderBy::Modified,
                        "depth" => OrderBy::Depth,
                        other => return Err(format!("unknown sort order '{other}'")),
                    }),
                    _ => return Err(format!("unknown search method '{v}'")),
                };
            }
            "output" => cli.output = Some(PathBuf::from(value()?)),
            "append" => cli.append = true,
            "lines" => show_lines = true,
            "context" => context = Some(parse_num(&value()?, "--context")?),
            "max-lines" => {
                let n = parse_num(&value()?, "--max-lines")?;
                cli.export.max_lines = Some(n);
                o.max_lines_per_file = n;
            }
            "max-line-chars" => {
                let n = parse_num(&value()?, "--max-line-chars")?;
                o.max_line_chars = (n > 0).then_some(n);
            }
            "format" => {
                cli.export.format = match value()?.as_str() {
                    "text" => Format::Text,
                    "csv" => Format::Csv,
                    "tsv" => Format::Tsv,
                    "tsv-table" => Format::TsvTable,
                    "xml" => Format::Xml,
                    "html" => Format::Html,
                    other => return Err(format!("unknown format '{other}'")),
                };
            }
            "report" => {
                report_set = true;
                cli.export.report = match value()?.as_str() {
                    "files" => Report::Files,
                    "lines" => Report::Lines,
                    "terms" => Report::Terms,
                    "terms-by-file" => Report::TermsByFile,
                    "errors" => Report::Errors,
                    other => return Err(format!("unknown report '{other}'")),
                };
            }
            "layout" => {
                cli.export.layout = match value()?.as_str() {
                    "grouped" => Layout::Grouped,
                    "rows" => Layout::Rows,
                    other => return Err(format!("unknown layout '{other}'")),
                };
            }
            "encoding" => {
                cli.export.encoding = match value()?.as_str() {
                    "utf8" => OutputEncoding::Utf8,
                    "utf8-bom" => OutputEncoding::Utf8Bom,
                    "utf16le" => OutputEncoding::Utf16Le,
                    "utf16be" => OutputEncoding::Utf16Be,
                    "ascii" => OutputEncoding::Ascii,
                    other => return Err(format!("unknown encoding '{other}'")),
                };
            }
            "columns" => {
                cli.export.columns = value()?
                    .split(',')
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| {
                        Field::from_id(s).ok_or_else(|| format!("unknown column '{}'", s.trim()))
                    })
                    .collect::<Result<_, _>>()?;
            }
            "no-header" => cli.export.header = false,
            "xslt" => cli.xslt = Some(PathBuf::from(value()?)),
            "list-xslt" => return Ok(Action::ListXslt),
            "xslt-sample" => return Ok(Action::XsltSample(value()?)),
            "copy-to" => cli.copy_to = Some(Destination::from_path(PathBuf::from(value()?))),
            "copy-structure" => {
                cli.copy.structure = match value()?.as_str() {
                    "flat" => Structure::Flat,
                    "full" => Structure::FullPath,
                    "common" => Structure::FromCommonFolder,
                    other => return Err(format!("unknown copy structure '{other}'")),
                };
            }
            "copy-duplicates" => {
                cli.copy.duplicates = match value()?.as_str() {
                    "number" => Duplicates::Number,
                    "overwrite" => Duplicates::Overwrite,
                    "skip" => Duplicates::Skip,
                    other => return Err(format!("unknown duplicate handling '{other}'")),
                };
            }
            "copy-containers" => cli.copy.container_files = true,
            "no-keep-times" => cli.copy.keep_times = false,
            "keep-read-only" => cli.copy.keep_read_only = true,
            "keep-attributes" => cli.copy.keep_attributes = true,
            "index" => cli.index = Some(value()?),
            "index-check-all" => cli.index_check_all = true,
            "stats" => cli.stats = true,
            "quiet" => cli.quiet = true,
            _ => return Err(format!("unknown option '{arg}' (see --help)")),
        }
    }
    if !locations.is_empty() {
        cli.criteria.locations = locations
            .iter()
            .map(|l| {
                if l.contains(';') {
                    format!("\"{l}\"")
                } else {
                    l.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(";");
    }
    if let Some(n) = context {
        show_lines = true;
        cli.export.surrounding = n > 0;
        cli.options.context_lines = n;
    } else {
        cli.options.context_lines = 0;
    }
    if show_lines && !report_set {
        cli.export.report = Report::Lines;
    }
    cli.copy.containers = cli.options.containers.clone();
    let needs_lines = matches!(
        cli.export.report,
        Report::Lines | Report::Terms | Report::TermsByFile
    );
    if !needs_lines {
        // No lines are written, so do not spend time collecting them.
        cli.options.max_lines_per_file = cli.options.max_lines_per_file.min(1);
    }
    Ok(Action::Search(Box::new(cli)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli(args: &[&str]) -> Cli {
        let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        match parse(&v).unwrap() {
            Action::Search(c) => *c,
            other => panic!("expected search, got {other:?}"),
        }
    }

    fn err(args: &[&str]) -> String {
        let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse(&v).unwrap_err()
    }

    #[test]
    fn criteria_and_locations() {
        let c = cli(&[
            "-n",
            "*.log",
            "--text=a AND b",
            "--text-case",
            "--no-recurse",
            "--invert-name",
            "/srv",
            "!/srv/tmp",
            "a;b",
        ]);
        assert_eq!(c.criteria.locations, "/srv;!/srv/tmp;\"a;b\"");
        assert_eq!(c.criteria.file_name, "*.log");
        assert_eq!(c.criteria.content, "a AND b");
        assert!(c.criteria.content_case_sensitive);
        assert!(!c.criteria.subfolders);
        assert!(c.criteria.file_name_exclude);
        assert_eq!(cli(&[]).criteria.locations, ".");
    }

    #[test]
    fn types_and_syntax() {
        let c = cli(&[
            "--text-type",
            "multiline",
            "--name-type",
            "regex",
            "--location-syntax",
            "regex",
            "--regex",
            "classic",
        ]);
        assert_eq!(c.criteria.content_type, ExprType::MultiLineRegex);
        assert_eq!(c.criteria.file_name_type, ExprType::Regex);
        assert_eq!(c.criteria.location_syntax, LocationSyntax::Regex);
        assert_eq!(c.options.regex_syntax, RegexSyntax::Classic);
    }

    #[test]
    fn attributes_list() {
        let c = cli(&["--attr", "hidden,!readonly,system"]);
        assert_eq!(c.criteria.attributes.hidden, Tri::On);
        assert_eq!(c.criteria.attributes.read_only, Tri::Off);
        assert_eq!(c.criteria.attributes.system, Tri::On);
        assert!(err(&["--attr", "shiny"]).contains("unknown attribute"));
    }

    #[test]
    fn output_options() {
        let c = cli(&[
            "-o",
            "out.csv",
            "--append",
            "-f",
            "csv",
            "-l",
            "--max-lines",
            "5",
            "--encoding",
            "utf8-bom",
        ]);
        assert_eq!(c.output, Some(PathBuf::from("out.csv")));
        assert!(c.append);
        assert_eq!(c.export.format, Format::Csv);
        assert_eq!(c.export.report, Report::Lines);
        assert_eq!(c.export.max_lines, Some(5));
        assert_eq!(c.export.encoding, OutputEncoding::Utf8Bom);
        let c = cli(&["--report", "errors", "--layout", "rows", "-f", "tsv-table"]);
        assert_eq!(c.export.report, Report::Errors);
        assert_eq!(c.export.layout, Layout::Rows);
        assert_eq!(c.export.format, Format::TsvTable);
        let c = cli(&["-C", "2"]);
        assert_eq!(c.export.report, Report::Lines);
        assert!(c.export.surrounding);
        assert_eq!(c.options.context_lines, 2);
    }

    #[test]
    fn dates_and_engine_options() {
        let c = cli(&[
            "--modified-after",
            "today -2 days",
            "--modified-before",
            "now",
            "--size-min",
            "1KB",
            "--method",
            "sorted:size",
            "--preset",
            "pictures",
            "--hash",
            "sha256,md5",
            "--filter",
            "skip:.git",
        ]);
        assert!(c.criteria.modified_after.is_some());
        assert_eq!(c.criteria.size_min, Some(1024));
        assert_eq!(c.options.method, SearchMethod::Sorted(OrderBy::Size));
        assert_eq!(c.criteria.preset, Some(Preset::Pictures));
        assert_eq!(c.options.hash_algorithms.len(), 2);
        assert_eq!(c.options.global_filters, vec!["skip:.git"]);
    }

    #[test]
    fn document_options() {
        let c = cli(&[
            "--skip-formats",
            "pdf,exif",
            "--raw-fallback",
            "--text-cache",
            "--isolate-readers",
        ]);
        assert_eq!(c.options.documents.disabled_formats, vec!["pdf", "exif"]);
        assert!(
            c.options.documents.raw_fallback
                && c.options.documents.cache
                && c.options.documents.isolate
        );
        assert!(!cli(&["--no-documents"]).options.documents.enabled);
        assert!(err(&["--skip-formats", "nope"]).contains("unknown format"));
        let c = cli(&[
            "--no-email",
            "--skip-containers",
            "7z",
            "--container-depth",
            "1",
        ]);
        assert!(!c.options.containers.mail);
        assert_eq!(c.options.containers.disabled, vec!["7z".to_string()]);
        assert_eq!(c.options.containers.max_depth, 1);
        assert_eq!(
            cli(&["--entry-max", "1KB"])
                .options
                .containers
                .max_entry_bytes,
            1024
        );
        assert!(err(&["--skip-containers", "rar"]).contains("unknown container"));
    }

    #[test]
    fn errors_and_help() {
        assert!(err(&["--bogus"]).contains("unknown option"));
        assert!(err(&["-z"]).contains("unknown option"));
        assert!(err(&["--name"]).contains("needs a value"));
        assert!(err(&["--modified-after", "someday"]).contains("invalid date"));
        let v: Vec<String> = vec!["-h".into()];
        assert!(matches!(parse(&v).unwrap(), Action::Help));
        let v: Vec<String> = vec!["--".into(), "-n".into()];
        match parse(&v).unwrap() {
            Action::Search(c) => assert_eq!(c.criteria.locations, "-n"),
            _ => panic!(),
        }
    }
}
