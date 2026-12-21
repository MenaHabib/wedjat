// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Custom export formats: an XSLT stylesheet applied to Wedjat's XML export, using a pure-Rust
//! XSLT processor. `xsl:include` and `xsl:import` are not resolved: keep a stylesheet in one
//! file.

use xrust::item::{Item, Node, SequenceTrait};
use xrust::output::Method;
use xrust::parser::ParseError;
use xrust::parser::xml::parse;
use xrust::transform::context::StaticContextBuilder;
use xrust::trees::smite::RNode;
use xrust::xdmerror::{Error, ErrorKind};
use xrust::xslt::from_document;

fn parse_doc(s: &str) -> Result<RNode, Error> {
    let doc = RNode::new_document();
    parse(
        doc.clone(),
        s,
        Some(|_: &_| {
            Err(ParseError::MissingNameSpace {
                prefix: None,
                nsuri: None,
                message: Some("namespace not declared".to_string()),
            })
        }),
    )?;
    Ok(doc)
}

/// Applies `stylesheet` to `xml`. Text-method stylesheets produce plain text; others produce
/// XML or HTML markup.
pub fn transform(xml: &str, stylesheet: &str) -> Result<String, String> {
    let run = || -> Result<String, String> {
        let source = parse_doc(xml).map_err(|e| format!("results XML: {e}"))?;
        let style = parse_doc(stylesheet).map_err(|e| format!("stylesheet: {e}"))?;
        let mut static_context = StaticContextBuilder::new()
            .message(|_| Ok(()))
            .external(|_| Err(Error::new(ErrorKind::NotImplemented, "not available")))
            .parser(|_| Err(Error::new(ErrorKind::NotImplemented, "not available")))
            .build();
        let mut ctxt = from_document(style, None, parse_doc, |_| {
            Err(Error::new(
                ErrorKind::NotImplemented,
                "xsl:include and xsl:import are not supported",
            ))
        })
        .map_err(|e| format!("stylesheet: {e}"))?;
        ctxt.context(vec![Item::Node(source)], 0);
        ctxt.result_document(RNode::new_document());
        let seq = ctxt
            .evaluate(&mut static_context)
            .map_err(|e| format!("transform: {e}"))?;
        let od = ctxt.output_definition_ref().clone();
        Ok(if od.method() == Method::Text {
            seq.to_string()
        } else {
            seq.to_xml_with_options(&od)
        })
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(r) => r,
        Err(_) => Err("the XSLT processor failed on this stylesheet".into()),
    }
}

/// Example stylesheets shipped with Wedjat: (file name, description, contents).
pub const SAMPLES: [(&str, &str, &str); 3] = [
    (
        "results-table.xsl",
        "HTML table of the found files",
        include_str!("../templates/results-table.xsl"),
    ),
    (
        "paths.xsl",
        "Plain list of paths, one per line",
        include_str!("../templates/paths.xsl"),
    ),
    (
        "markdown.xsl",
        "Markdown list with matching lines",
        include_str!("../templates/markdown.xsl"),
    ),
];
