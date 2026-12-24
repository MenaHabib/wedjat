// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The editable criteria of one search tab, and its conversion into engine criteria.

use wedjat_core::{
    AttributeFilter, ContainerOptions, DateSpec, DocumentOptions, ExprType, FuzzySensitivity,
    LocationSyntax, OrderBy, Preset, RegexSyntax, SearchCriteria, SearchMethod, SearchOptions,
};

/// Every value the criteria panel edits, as typed by the user.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CriteriaForm {
    pub name: String,
    pub name_type: ExprType,
    pub name_case: bool,
    pub name_invert: bool,
    pub preset: Option<Preset>,
    pub text: String,
    pub text_type: ExprType,
    pub text_case: bool,
    pub locations: String,
    pub location_syntax: LocationSyntax,
    pub subfolders: bool,

    pub modified_after: String,
    pub modified_before: String,
    pub created_after: String,
    pub created_before: String,
    pub accessed_after: String,
    pub accessed_before: String,
    pub size_min: String,
    pub size_max: String,
    pub attributes: AttributeFilter,

    pub whole_file: bool,
    pub term_wildcards: bool,
    pub regex_syntax: RegexSyntax,
    pub accented_ranges: bool,
    pub low_priority: bool,
    pub near_distance: usize,
    pub fuzzy: FuzzySensitivity,
    pub exclude_binary: bool,
    pub name_in_text: bool,
    pub path_in_name: bool,
    pub follow_links: bool,
    pub context_lines: usize,
    pub method: SearchMethod,
    pub threads: usize,
    pub documents: DocumentOptions,
    pub containers: ContainerOptions,
    /// Index or index group used to find candidate files (empty = none).
    pub index: String,
    /// Also search files whose words are not in the index.
    pub index_check_all: bool,
    /// Lua filter script and its parameter (empty = none).
    pub script_code: String,
    pub script_param: String,
}

impl Default for CriteriaForm {
    fn default() -> Self {
        let home = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| ".".into());
        CriteriaForm {
            name: String::new(),
            name_type: ExprType::Wildcard,
            name_case: false,
            name_invert: false,
            preset: None,
            text: String::new(),
            text_type: ExprType::Boolean,
            text_case: false,
            locations: home,
            location_syntax: LocationSyntax::Plain,
            subfolders: true,
            modified_after: String::new(),
            modified_before: String::new(),
            created_after: String::new(),
            created_before: String::new(),
            accessed_after: String::new(),
            accessed_before: String::new(),
            size_min: String::new(),
            size_max: String::new(),
            attributes: AttributeFilter::default(),
            whole_file: false,
            term_wildcards: true,
            regex_syntax: RegexSyntax::Perl,
            accented_ranges: false,
            low_priority: false,
            near_distance: 100,
            fuzzy: FuzzySensitivity::Medium,
            exclude_binary: false,
            name_in_text: false,
            path_in_name: false,
            follow_links: false,
            context_lines: 2,
            method: SearchMethod::Pipelined,
            threads: 0,
            documents: DocumentOptions::default(),
            containers: ContainerOptions::default(),
            index: String::new(),
            index_check_all: false,
            script_code: String::new(),
            script_param: String::new(),
        }
    }
}

/// Parses an optional date field; empty means "no limit".
pub fn parse_date_field(label: &str, value: &str) -> Result<Option<DateSpec>, String> {
    let v = value.trim();
    if v.is_empty() {
        return Ok(None);
    }
    DateSpec::parse(v)
        .map(Some)
        .map_err(|e| format!("{label}: {e}"))
}

/// Parses an optional size field; empty means "no limit".
pub fn parse_size_field(label: &str, value: &str) -> Result<Option<u64>, String> {
    let v = value.trim();
    if v.is_empty() {
        return Ok(None);
    }
    wedjat_expr::size::parse_size(v)
        .map(Some)
        .map_err(|e| format!("{label}: {e}"))
}

/// A short preview of what a date field currently evaluates to, for display next to it.
pub fn date_preview(value: &str) -> Option<Result<String, String>> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    Some(
        DateSpec::parse(v)
            .and_then(|s| s.resolve(&jiff::ZonedDateTime::now()))
            .map(|z| z.strftime("%Y-%m-%d %H:%M:%S").to_string()),
    )
}

impl CriteriaForm {
    /// Copies only the search criteria (name, text, locations, filters) from `other`,
    /// keeping this form's matching, document and archive settings.
    pub fn take_criteria(&mut self, other: &CriteriaForm) {
        self.name = other.name.clone();
        self.name_type = other.name_type;
        self.name_case = other.name_case;
        self.name_invert = other.name_invert;
        self.preset = other.preset;
        self.text = other.text.clone();
        self.text_type = other.text_type;
        self.text_case = other.text_case;
        self.locations = other.locations.clone();
        self.location_syntax = other.location_syntax;
        self.subfolders = other.subfolders;
        self.modified_after = other.modified_after.clone();
        self.modified_before = other.modified_before.clone();
        self.created_after = other.created_after.clone();
        self.created_before = other.created_before.clone();
        self.accessed_after = other.accessed_after.clone();
        self.accessed_before = other.accessed_before.clone();
        self.size_min = other.size_min.clone();
        self.size_max = other.size_max.clone();
        self.attributes = other.attributes;
    }

    /// The programs and scripts that a search with this form would run.
    pub fn programs(&self) -> Vec<String> {
        let d = &self.documents;
        let mut found: Vec<String> = d
            .converters
            .iter()
            .map(|c| {
                format!(
                    "for {} files, the program: {}",
                    c.extensions.join(", "),
                    c.command
                )
            })
            .collect();
        if let Some(t) = &d.ocr.tesseract {
            found.push(format!("to recognise text, the program: {}", t.display()));
        }
        if !self.script_code.trim().is_empty() {
            found.push(format!("a filter script:\n{}", self.script_code.trim()));
        }
        found
    }

    /// Takes out everything named by [`CriteriaForm::programs`].
    pub fn clear_programs(&mut self) {
        self.documents.converters.clear();
        self.documents.ocr.tesseract = None;
        self.script_code.clear();
        self.script_param.clear();
    }

    /// Takes out settings of a file that only make sense on the computer it was saved on.
    pub fn clear_local(&mut self) {
        let standard = DocumentOptions::default();
        self.documents.cache_dir = None;
        self.documents.cache_expiry_days = standard.cache_expiry_days;
        self.documents.cache_max_text_bytes = standard.cache_max_text_bytes;
    }

    /// A short label for the tab strip.
    pub fn title(&self) -> String {
        let pick = if !self.text.trim().is_empty() {
            self.text.trim()
        } else if !self.name.trim().is_empty() {
            self.name.trim()
        } else {
            "New search"
        };
        let mut s: String = pick.chars().take(24).collect();
        if pick.chars().count() > 24 {
            s.push('…');
        }
        s
    }

    /// Builds the engine criteria and options, validating dates and sizes.
    pub fn build(&self) -> Result<(SearchCriteria, SearchOptions), String> {
        let criteria = SearchCriteria {
            locations: self.locations.clone(),
            location_syntax: self.location_syntax,
            subfolders: self.subfolders,
            file_name: self.name.clone(),
            file_name_type: self.name_type,
            file_name_case_sensitive: self.name_case,
            file_name_exclude: self.name_invert,
            preset: self.preset,
            content: self.text.clone(),
            content_type: self.text_type,
            content_case_sensitive: self.text_case,
            modified_after: parse_date_field("Modified after", &self.modified_after)?,
            modified_before: parse_date_field("Modified before", &self.modified_before)?,
            created_after: parse_date_field("Created after", &self.created_after)?,
            created_before: parse_date_field("Created before", &self.created_before)?,
            accessed_after: parse_date_field("Accessed after", &self.accessed_after)?,
            accessed_before: parse_date_field("Accessed before", &self.accessed_before)?,
            size_min: parse_size_field("Minimum size", &self.size_min)?,
            size_max: parse_size_field("Maximum size", &self.size_max)?,
            attributes: self.attributes,
        };
        let options = SearchOptions {
            whole_file: self.whole_file,
            boolean_wildcards: self.term_wildcards,
            regex_syntax: self.regex_syntax,
            accented_ranges: self.accented_ranges,
            low_priority: self.low_priority,
            near_distance: self.near_distance,
            fuzzy_sensitivity: self.fuzzy,
            exclude_binary: self.exclude_binary,
            include_name_in_content: self.name_in_text,
            include_path_in_name: self.path_in_name,
            follow_links: self.follow_links,
            context_lines: self.context_lines,
            method: self.method,
            threads: self.threads,
            documents: self.documents.clone(),
            containers: self.containers.clone(),
            script: (!self.script_code.trim().is_empty()).then(|| wedjat_core::ScriptOptions {
                code: self.script_code.clone(),
                param: self.script_param.clone(),
            }),
            ..SearchOptions::default()
        };
        Ok((criteria, options))
    }
}

/// Labels for the expression types offered for names and text.
pub fn type_label(t: ExprType) -> &'static str {
    match t {
        ExprType::Wildcard => "Wildcard",
        ExprType::Boolean => "Boolean",
        ExprType::BooleanRegex => "Boolean regex",
        ExprType::WholeWord => "Whole word",
        ExprType::Fuzzy => "Fuzzy",
        ExprType::Plain => "Plain text",
        ExprType::Regex => "Regex",
        ExprType::MultiLineRegex => "Multi-line regex",
        ExprType::FileHash => "File digest",
        ExprType::HexBytes => "Hex bytes",
    }
}

pub const NAME_TYPES: [ExprType; 7] = [
    ExprType::Wildcard,
    ExprType::Regex,
    ExprType::Boolean,
    ExprType::Plain,
    ExprType::BooleanRegex,
    ExprType::WholeWord,
    ExprType::Fuzzy,
];

pub const TEXT_TYPES: [ExprType; 9] = [
    ExprType::Boolean,
    ExprType::Regex,
    ExprType::MultiLineRegex,
    ExprType::Plain,
    ExprType::BooleanRegex,
    ExprType::WholeWord,
    ExprType::HexBytes,
    ExprType::FileHash,
    ExprType::Fuzzy,
];

pub fn preset_label(p: Option<Preset>) -> &'static str {
    match p {
        None => "Any",
        Some(Preset::FoldersOnly) => "Folders only",
        Some(Preset::FilesOnly) => "Files only",
        Some(Preset::Documents) => "Documents",
        Some(Preset::Music) => "Music",
        Some(Preset::Pictures) => "Pictures",
        Some(Preset::Videos) => "Videos",
    }
}

pub const PRESETS: [Option<Preset>; 7] = [
    None,
    Some(Preset::FoldersOnly),
    Some(Preset::FilesOnly),
    Some(Preset::Documents),
    Some(Preset::Music),
    Some(Preset::Pictures),
    Some(Preset::Videos),
];

pub fn method_label(m: SearchMethod) -> &'static str {
    match m {
        SearchMethod::Pipelined => "Pipelined",
        SearchMethod::Inline => "Inline",
        SearchMethod::Sorted(OrderBy::Default) => "Sorted by path",
        SearchMethod::Sorted(OrderBy::Name) => "Sorted by name",
        SearchMethod::Sorted(OrderBy::Size) => "Sorted by size",
        SearchMethod::Sorted(OrderBy::Modified) => "Sorted by date",
        SearchMethod::Sorted(OrderBy::Depth) => "Sorted by depth",
    }
}

pub const METHODS: [SearchMethod; 7] = [
    SearchMethod::Pipelined,
    SearchMethod::Inline,
    SearchMethod::Sorted(OrderBy::Default),
    SearchMethod::Sorted(OrderBy::Name),
    SearchMethod::Sorted(OrderBy::Size),
    SearchMethod::Sorted(OrderBy::Modified),
    SearchMethod::Sorted(OrderBy::Depth),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_criteria_and_validates() {
        let mut f = CriteriaForm {
            name: "*.rs".into(),
            text: "unsafe".into(),
            size_min: "1KB".into(),
            modified_after: "today -2 days".into(),
            ..CriteriaForm::default()
        };
        let (c, _) = f.build().unwrap();
        assert_eq!(c.size_min, Some(1024));
        assert!(c.modified_after.is_some());
        f.size_max = "lots".into();
        assert!(f.build().unwrap_err().starts_with("Maximum size"));
    }

    #[test]
    fn titles() {
        let f = CriteriaForm {
            text: "a very long content expression here".into(),
            ..CriteriaForm::default()
        };
        assert_eq!(f.title(), "a very long content expr…");
        assert!(f.programs().is_empty());
        let mut f = CriteriaForm {
            script_code: "x()".into(),
            ..f
        };
        f.documents
            .converters
            .push(wedjat_core::Converter::default());
        f.documents.ocr.tesseract = Some("/tmp/t".into());
        assert_eq!(f.programs().len(), 3);
        f.clear_programs();
        assert!(f.programs().is_empty());
        assert_eq!(CriteriaForm::default().title(), "New search");
        assert!(date_preview("tomorrow-ish").unwrap().is_err());
        assert!(date_preview("").is_none());
    }
}
