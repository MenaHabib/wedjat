// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Search criteria, options, results and statistics.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use wedjat_expr::date::DateSpec;
use wedjat_match::{ExprType, FuzzySensitivity, HashAlgorithm, LineHit, RegexSyntax};
use wedjat_walk::{AttributeFilter, LocationSyntax};

/// Preset file-type collections for the file-name criterion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Preset {
    FoldersOnly,
    FilesOnly,
    Documents,
    Music,
    Pictures,
    Videos,
}

impl Preset {
    /// File extensions (lower case, without dot) belonging to the preset, if it is type based.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Preset::FoldersOnly | Preset::FilesOnly => &[],
            Preset::Documents => &[
                "doc", "docx", "docm", "dot", "dotx", "odt", "ott", "rtf", "txt", "md", "pdf",
                "xls", "xlsx", "xlsm", "ods", "csv", "ppt", "pptx", "pptm", "odp", "epub", "mobi",
                "one", "htm", "html", "xml", "json", "msg", "eml",
            ],
            Preset::Music => &[
                "mp3", "wav", "flac", "aac", "m4a", "ogg", "oga", "opus", "wma", "aiff", "aif",
                "alac", "mid", "midi",
            ],
            Preset::Pictures => &[
                "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "webp", "heic", "heif", "svg",
                "ico", "raw", "cr2", "nef", "arw", "dng", "psd",
            ],
            Preset::Videos => &[
                "mp4", "m4v", "mov", "avi", "mkv", "wmv", "webm", "flv", "mpg", "mpeg", "3gp",
                "ts", "m2ts", "vob",
            ],
        }
    }
}

/// What to search for.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchCriteria {
    /// Locations to search: paths, `!` exclusions, `folder:`/`skip:` filters, `@` list files,
    /// `<Documents>`-style standard folders and environment variables.
    pub locations: String,
    pub location_syntax: LocationSyntax,
    pub subfolders: bool,

    /// File-name expression (empty = all names). With list files enabled, `@path` loads the
    /// expression from a file, one pattern per line.
    pub file_name: String,
    pub file_name_type: ExprType,
    pub file_name_case_sensitive: bool,
    /// Report the items that do *not* match the file-name expression.
    pub file_name_exclude: bool,
    pub preset: Option<Preset>,

    /// Content expression (empty = no content search).
    pub content: String,
    pub content_type: ExprType,
    pub content_case_sensitive: bool,

    pub modified_after: Option<DateSpec>,
    pub modified_before: Option<DateSpec>,
    pub created_after: Option<DateSpec>,
    pub created_before: Option<DateSpec>,
    pub accessed_after: Option<DateSpec>,
    pub accessed_before: Option<DateSpec>,

    pub size_min: Option<u64>,
    pub size_max: Option<u64>,

    pub attributes: AttributeFilter,
}

impl Default for SearchCriteria {
    fn default() -> Self {
        SearchCriteria {
            locations: ".".into(),
            location_syntax: LocationSyntax::Plain,
            subfolders: true,
            file_name: String::new(),
            file_name_type: ExprType::Wildcard,
            file_name_case_sensitive: false,
            file_name_exclude: false,
            preset: None,
            content: String::new(),
            content_type: ExprType::Boolean,
            content_case_sensitive: false,
            modified_after: None,
            modified_before: None,
            created_after: None,
            created_before: None,
            accessed_after: None,
            accessed_before: None,
            size_min: None,
            size_max: None,
            attributes: AttributeFilter::default(),
        }
    }
}

/// Order in which files are content-searched by [`SearchMethod::Sorted`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum OrderBy {
    /// Path order.
    #[default]
    Default,
    Name,
    Size,
    Modified,
    Depth,
}

/// How discovery and content searching are scheduled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SearchMethod {
    /// Files found by the walker are queued and searched concurrently by worker threads.
    #[default]
    Pipelined,
    /// Each file is content-searched by the thread that found it.
    Inline,
    /// All files are found first, then searched and reported in the chosen order (exact
    /// progress). Entries of archives and mail files follow the file that holds them.
    Sorted(OrderBy),
}

/// How documents (Office, PDF, ...) are read.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct DocumentOptions {
    /// Convert supported document formats to text before searching them.
    pub enabled: bool,
    /// Format identifiers (see `wedjat_extract::Format::id`) that are not converted.
    pub disabled_formats: Vec<String>,
    /// Search only the visible text of HTML pages (otherwise markup is searched too).
    pub html_text_only: bool,
    /// When the converted text has no match, also search the raw file (or, for ZIP-based
    /// documents, their raw XML parts).
    pub raw_fallback: bool,
    /// Keep converted text in a cache for faster repeat searches.
    pub cache: bool,
    /// Cache folder (default: the user's cache folder).
    pub cache_dir: Option<PathBuf>,
    /// Converted texts larger than this are not cached.
    pub cache_max_text_bytes: usize,
    /// Cache entries unused for this many days are removed.
    pub cache_expiry_days: u64,
    /// Convert documents in a separate helper process, so a damaged file cannot crash the app.
    pub isolate: bool,
    /// Time limit for converting one document in the helper process.
    pub timeout_secs: u64,
    /// Text recognition in pictures and scanned PDFs.
    pub ocr: OcrOptions,
    /// Programs that turn other file types into text (tried before the built-in readers).
    pub converters: Vec<Converter>,
}

/// An external program that converts files of some types to text on its standard output.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Converter {
    /// File extensions handled, without dots (e.g. `dwg`, `cad`).
    pub extensions: Vec<String>,
    /// Command line; `{file}` is replaced by the file's path.
    pub command: String,
    /// Time limit per file, in seconds (0 = 60).
    pub timeout_secs: u64,
}

/// Text recognition (OCR) with the Tesseract program.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct OcrOptions {
    pub enabled: bool,
    /// Tesseract language codes (e.g. `eng`, `deu`); empty = Tesseract's default.
    pub languages: Vec<String>,
    /// The Tesseract program (found automatically when not set).
    pub tesseract: Option<PathBuf>,
    /// Recognise text in pictures.
    pub images: bool,
    /// Recognise text in the page images of PDFs.
    pub pdfs: bool,
    /// Only recognise PDFs that have (almost) no text of their own.
    pub skip_pdfs_with_text: bool,
    /// A PDF with fewer visible characters per page than this counts as scanned.
    pub min_chars_per_page: usize,
    /// Most PDF pages recognised per file.
    pub max_pdf_pages: usize,
    /// Keep recognised text in a cache (recognition is slow).
    pub cache: bool,
    /// Time limit for recognising one picture.
    pub timeout_secs: u64,
}

impl Default for OcrOptions {
    fn default() -> Self {
        OcrOptions {
            enabled: false,
            languages: Vec::new(),
            tesseract: None,
            images: true,
            pdfs: true,
            skip_pdfs_with_text: true,
            min_chars_per_page: 30,
            max_pdf_pages: 200,
            cache: true,
            timeout_secs: 120,
        }
    }
}

impl Default for DocumentOptions {
    fn default() -> Self {
        DocumentOptions {
            enabled: true,
            disabled_formats: Vec::new(),
            html_text_only: false,
            raw_fallback: false,
            cache: false,
            cache_dir: None,
            cache_max_text_bytes: 10 * 1024 * 1024,
            cache_expiry_days: 60,
            isolate: false,
            timeout_secs: 30,
            ocr: OcrOptions::default(),
            converters: Vec::new(),
        }
    }
}

/// How archives and mailboxes are searched.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ContainerOptions {
    /// Search inside archives (ZIP, 7z, TAR, GZ, BZ2, XZ).
    pub archives: bool,
    /// Search inside mail files (EML, MBOX, MSG, PST).
    pub mail: bool,
    /// Container types not opened (identifiers: zip, 7z, tar, gz, bz2, xz, eml, mbox, msg, pst).
    pub disabled: Vec<String>,
    /// How many containers deep to look (an archive inside an archive is depth 2).
    pub max_depth: usize,
    /// Entries larger than this are listed but not searched.
    pub max_entry_bytes: u64,
    /// Containers larger than this are not opened (PST stores excepted, they are read from disk).
    pub max_container_bytes: u64,
    /// Report mail attachments as child items of their message.
    pub attachments: bool,
    /// Prefix attachment names with the message subject.
    pub prefix_attachment_names: bool,
    /// Add a separate `.txt` item with each message's body.
    pub body_items: bool,
    /// Turn HTML message bodies into plain text.
    pub strip_html: bool,
}

impl Default for ContainerOptions {
    fn default() -> Self {
        ContainerOptions {
            archives: true,
            mail: true,
            disabled: Vec::new(),
            max_depth: 3,
            max_entry_bytes: 256 * 1024 * 1024,
            max_container_bytes: 1024 * 1024 * 1024,
            attachments: true,
            prefix_attachment_names: false,
            body_items: false,
            strip_html: true,
        }
    }
}

/// A Lua filter script (see `wedjat_script`).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ScriptOptions {
    pub code: String,
    /// Passed to the script's filters as `param`.
    pub param: String,
}

/// Where a result found inside a container lives.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct VirtualSource {
    /// The container file on disk.
    pub container: PathBuf,
    /// The item's path inside the container, then inside each nested container.
    pub chain: Vec<String>,
}

/// How to search.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchOptions {
    /// Evaluate Boolean content expressions across the whole file instead of line by line.
    pub whole_file: bool,
    /// Treat `* ? < >` in Boolean terms as wildcards.
    pub boolean_wildcards: bool,
    pub regex_syntax: RegexSyntax,
    /// `[a-z]` in regular expressions also finds accented letters such as `é`.
    pub accented_ranges: bool,
    /// Search with lower priority, so that other programs are not slowed down.
    pub low_priority: bool,
    pub near_distance: usize,
    pub fuzzy_sensitivity: FuzzySensitivity,
    pub multiline_max_lines: usize,

    /// Match the file-name expression against the full path.
    pub include_path_in_name: bool,
    /// Also match the content expression against the file name (as line 0).
    pub include_name_in_content: bool,
    /// Also match the content expression against the full path (as line 0).
    pub include_path_in_content: bool,

    /// Skip files that contain NUL bytes near the start.
    pub exclude_binary: bool,
    /// Treat a lone CR as a line end.
    pub cr_line_ends: bool,
    pub max_lines_per_file: usize,
    pub max_line_chars: Option<usize>,
    pub context_lines: usize,

    /// Threads for traversal and content search (0 = one per CPU core).
    pub threads: usize,
    pub method: SearchMethod,
    pub follow_links: bool,

    pub hash_algorithms: Vec<HashAlgorithm>,
    /// Allow `@path` list files in the file-name field.
    pub name_list_files: bool,
    /// Allow `@path` term-list files in the content field.
    pub content_list_files: bool,
    /// File extensions (without dot) read as UTF-8 when their encoding cannot be detected.
    pub utf8_default_extensions: Vec<String>,
    /// Replace typographic quotes in expressions with plain quotes.
    pub normalize_quotes: bool,
    /// Location filters appended to every search (e.g. `skip:.git;skip:node_modules`).
    pub global_filters: Vec<String>,
    /// Base for relative location paths (defaults to the current directory).
    pub working_dir: Option<PathBuf>,
    /// Document conversion settings.
    pub documents: DocumentOptions,
    /// Archive and mailbox settings.
    pub containers: ContainerOptions,
    /// A Lua script that filters files and matching lines.
    pub script: Option<ScriptOptions>,
    /// Search only these items (paths of earlier results, including paths inside containers)
    /// instead of walking the locations. Used to refine a search within its results.
    pub restrict_to: Option<Vec<PathBuf>>,
    /// Memory for file contents being searched at the same time, in bytes. Larger files are
    /// searched one at a time, and in pieces where the expression allows it.
    pub max_memory: u64,
    /// Memory for the matching lines of all results, in bytes. Files found after that are
    /// listed without their lines.
    pub max_result_bytes: u64,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions {
            whole_file: false,
            boolean_wildcards: true,
            regex_syntax: RegexSyntax::Perl,
            accented_ranges: false,
            low_priority: false,
            near_distance: 100,
            fuzzy_sensitivity: FuzzySensitivity::Medium,
            multiline_max_lines: 10,
            include_path_in_name: false,
            include_name_in_content: false,
            include_path_in_content: false,
            exclude_binary: false,
            cr_line_ends: false,
            max_lines_per_file: 10_000,
            max_line_chars: Some(5_000),
            context_lines: 2,
            threads: 0,
            method: SearchMethod::Pipelined,
            follow_links: false,
            hash_algorithms: vec![
                HashAlgorithm::Md5,
                HashAlgorithm::Sha1,
                HashAlgorithm::Sha256,
            ],
            name_list_files: true,
            content_list_files: false,
            utf8_default_extensions: Vec::new(),
            normalize_quotes: true,
            global_filters: Vec::new(),
            working_dir: None,
            documents: DocumentOptions::default(),
            containers: ContainerOptions::default(),
            restrict_to: None,
            max_memory: 1024 * 1024 * 1024,
            max_result_bytes: 1024 * 1024 * 1024,
            script: None,
        }
    }
}

/// A found file or folder.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FileHit {
    pub path: PathBuf,
    pub name: String,
    pub folder: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    /// Depth below the search root.
    pub depth: usize,
    /// Number of hits (0 for name-only searches).
    pub hit_count: u64,
    /// Number of matching lines (may exceed `lines.len()`).
    pub matched_lines: u64,
    pub lines: Vec<LineHit>,
    /// Text encoding used to read the file, for content searches.
    pub encoding: Option<std::borrow::Cow<'static, str>>,
    /// Set when the item was found inside an archive or mailbox; `path` is then a display path
    /// made of the container path and the item's path inside it.
    pub source: Option<VirtualSource>,
}

/// The [`FileHit::encoding`] of text found in a binary file.
pub const BINARY: &str = "binary";
/// The [`FileHit::encoding`] of bytes found by a search for bytes.
pub const BYTES: &str = "bytes";

impl FileHit {
    /// Whether the numbers of the lines are places in the file, in bytes.
    pub fn has_places(&self) -> bool {
        matches!(self.encoding.as_deref(), Some(BINARY | BYTES))
    }

    /// Where a line is, for display: its number, or its place in a binary file, such as `0x1F0`.
    pub fn place(&self, line: &wedjat_match::LineHit) -> String {
        if self.has_places() {
            format!("0x{:X}", line.number)
        } else {
            line.number.to_string()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MessageLevel {
    Info,
    Warning,
    Error,
}

/// A warning or error raised during a search (unreadable folder, missing location, ...).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Message {
    pub level: MessageLevel,
    pub path: Option<PathBuf>,
    pub text: String,
}

/// Search statistics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Stats {
    /// Items reported as results.
    pub found_files: u64,
    pub found_bytes: u64,
    /// Total hits in found files.
    pub hits: u64,
    /// Items checked against the file-name criteria.
    pub checked_files: u64,
    pub checked_bytes: u64,
    /// Files whose contents were searched.
    pub searched_files: u64,
    pub searched_bytes: u64,
    /// Files waiting to be content-searched.
    pub pending: u64,
    pub excluded_by_name: u64,
    pub excluded_by_filters: u64,
    pub excluded_by_content: u64,
    pub errors: u64,
    pub elapsed: Duration,
    pub cancelled: bool,
}

/// Events delivered while a search runs.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchEvent {
    Found(Box<FileHit>),
    Message(Message),
    /// Always the last event.
    Finished(Stats),
}
