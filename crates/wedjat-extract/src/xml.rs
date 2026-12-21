// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! A small, rule-driven XML-to-text converter used by the ZIP-based formats.

use quick_xml::Reader;
use quick_xml::events::Event;

/// Which elements carry text and which ones produce line breaks or tabs.
pub struct Rules<'a> {
    /// Text is only collected inside these elements (empty = everywhere).
    pub text_in: &'a [&'a str],
    /// The end of these elements produces a new line.
    pub line_after: &'a [&'a str],
    /// These (usually empty) elements produce a new line.
    pub line_at: &'a [&'a str],
    /// These elements produce a tab.
    pub tab_at: &'a [&'a str],
    /// These elements produce a space.
    pub space_at: &'a [&'a str],
    /// Text inside these elements is ignored.
    pub skip: &'a [&'a str],
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn is(list: &[&str], name: &str) -> bool {
    let n = local(name);
    list.contains(&n)
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => return None,
    })
}

/// Extracts text from `xml` following `rules`, appending to `out`.
pub fn text(xml: &[u8], rules: &Rules<'_>, out: &mut String) -> Result<(), String> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().check_end_names = false;
    let mut buf = Vec::new();
    let mut depth_text = 0usize;
    let mut depth_skip = 0usize;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.name();
                if is(rules.skip, name.as_ref()) {
                    depth_skip += 1;
                }
                if rules.text_in.is_empty() || is(rules.text_in, name.as_ref()) {
                    depth_text += 1;
                }
                if is(rules.tab_at, name.as_ref()) {
                    out.push('\t');
                }
            }
            Ok(Event::Empty(e)) => {
                let name = e.name();
                if is(rules.line_at, name.as_ref()) || is(rules.line_after, name.as_ref()) {
                    out.push('\n');
                } else if is(rules.tab_at, name.as_ref()) {
                    out.push('\t');
                } else if is(rules.space_at, name.as_ref()) {
                    out.push(' ');
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                if is(rules.skip, name.as_ref()) {
                    depth_skip = depth_skip.saturating_sub(1);
                }
                if !rules.text_in.is_empty() && is(rules.text_in, name.as_ref()) {
                    depth_text = depth_text.saturating_sub(1);
                }
                if is(rules.line_after, name.as_ref()) && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Ok(Event::Text(t))
                if depth_skip == 0 && (rules.text_in.is_empty() || depth_text > 0) =>
            {
                out.push_str(&t);
            }
            Ok(Event::CData(t))
                if depth_skip == 0 && (rules.text_in.is_empty() || depth_text > 0) =>
            {
                out.push_str(&t);
            }
            Ok(Event::GeneralRef(r))
                if depth_skip == 0 && (rules.text_in.is_empty() || depth_text > 0) =>
            {
                match r.resolve_char_ref() {
                    Ok(Some(c)) => out.push(c),
                    _ => {
                        if let Some(c) = entity(&r) {
                            out.push(c);
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("XML error: {e}")),
        }
        buf.clear();
    }
    Ok(())
}

/// The value of attribute `attr` on every element named `element` (local names).
pub fn attributes(xml: &[u8], element: &str, attr: &str) -> Vec<String> {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut found = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) if local(e.name().as_ref()) == element => {
                for a in e.attributes().flatten() {
                    if local(a.key.as_ref()) == attr {
                        found.push(a.value.into_owned());
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    found
}
