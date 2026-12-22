// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Converts documents to plain text so their contents can be searched.
//!
//! Supported: Word, Excel and PowerPoint (current and legacy formats), OpenDocument text,
//! spreadsheets and presentations, PDF, RTF, HTML (optional), EPUB, MOBI, OneNote sections
//! and image metadata (EXIF). Every reader is wrapped so that a panic inside it becomes an
//! error instead of bringing the search down.

mod author;
mod binary_office;
mod html;
mod markup;
mod other;
mod rtf;
mod sheets;
mod xml;

pub use author::last_author;
pub use rtf::code_page;
use std::path::Path;

/// A document format with a text reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    WordDocument,
    Spreadsheet,
    Presentation,
    OpenDocumentText,
    OpenDocumentPresentation,
    Epub,
    Rtf,
    Html,
    LegacyWord,
    LegacyPowerPoint,
    Pdf,
    Mobi,
    OneNote,
    ImageMetadata,
}

impl Format {
    pub const ALL: [Format; 14] = [
        Format::WordDocument,
        Format::Spreadsheet,
        Format::Presentation,
        Format::OpenDocumentText,
        Format::OpenDocumentPresentation,
        Format::Epub,
        Format::Rtf,
        Format::Html,
        Format::LegacyWord,
        Format::LegacyPowerPoint,
        Format::Pdf,
        Format::Mobi,
        Format::OneNote,
        Format::ImageMetadata,
    ];

    /// Stable identifier used in settings and on the command line.
    pub fn id(self) -> &'static str {
        match self {
            Format::WordDocument => "word",
            Format::Spreadsheet => "spreadsheet",
            Format::Presentation => "presentation",
            Format::OpenDocumentText => "odt",
            Format::OpenDocumentPresentation => "odp",
            Format::Epub => "epub",
            Format::Rtf => "rtf",
            Format::Html => "html",
            Format::LegacyWord => "doc",
            Format::LegacyPowerPoint => "ppt",
            Format::Pdf => "pdf",
            Format::Mobi => "mobi",
            Format::OneNote => "onenote",
            Format::ImageMetadata => "exif",
        }
    }

    /// Human-readable name.
    pub fn label(self) -> &'static str {
        match self {
            Format::WordDocument => "Word documents (.docx)",
            Format::Spreadsheet => "Spreadsheets (.xlsx, .xls, .ods)",
            Format::Presentation => "PowerPoint presentations (.pptx)",
            Format::OpenDocumentText => "OpenDocument text (.odt)",
            Format::OpenDocumentPresentation => "OpenDocument presentations (.odp)",
            Format::Epub => "EPUB books",
            Format::Rtf => "Rich Text (.rtf)",
            Format::Html => "HTML pages (text only)",
            Format::LegacyWord => "Word 97–2003 (.doc)",
            Format::LegacyPowerPoint => "PowerPoint 97–2003 (.ppt)",
            Format::Pdf => "PDF",
            Format::Mobi => "MOBI books",
            Format::OneNote => "OneNote sections (.one)",
            Format::ImageMetadata => "Image metadata (EXIF)",
        }
    }

    pub fn from_id(id: &str) -> Option<Format> {
        Format::ALL
            .into_iter()
            .find(|f| f.id().eq_ignore_ascii_case(id.trim()))
    }

    /// The format for a file name, by extension.
    pub fn for_path(path: &Path) -> Option<Format> {
        let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
        Some(match ext.as_str() {
            "docx" | "docm" | "dotx" | "dotm" => Format::WordDocument,
            "xlsx" | "xlsm" | "xltx" | "xltm" | "xlsb" | "xls" | "xlt" | "ods" | "ots" => {
                Format::Spreadsheet
            }
            "pptx" | "pptm" | "potx" | "potm" | "ppsx" | "ppsm" => Format::Presentation,
            "odt" | "ott" | "fodt" => Format::OpenDocumentText,
            "odp" | "otp" => Format::OpenDocumentPresentation,
            "epub" => Format::Epub,
            "rtf" => Format::Rtf,
            "htm" | "html" | "xhtml" => Format::Html,
            "doc" | "dot" => Format::LegacyWord,
            "ppt" | "pps" | "pot" => Format::LegacyPowerPoint,
            "pdf" => Format::Pdf,
            "mobi" | "azw" | "azw3" | "prc" => Format::Mobi,
            "one" => Format::OneNote,
            "jpg" | "jpeg" | "tif" | "tiff" | "heic" | "heif" | "png" | "webp" => {
                Format::ImageMetadata
            }
            _ => return None,
        })
    }

    /// Whether the format is read by default. HTML is off by default so that markup stays
    /// searchable; turning it on searches only the visible text.
    pub fn enabled_by_default(self) -> bool {
        self != Format::Html
    }

    /// Whether files of this format are ZIP containers (their raw parts can be searched).
    pub fn is_zip_based(self) -> bool {
        matches!(
            self,
            Format::WordDocument
                | Format::Presentation
                | Format::OpenDocumentText
                | Format::OpenDocumentPresentation
                | Format::Epub
        )
    }
}

/// Converts `bytes` (the contents of `path`) to text.
pub fn extract(format: Format, bytes: &[u8], path: &Path) -> Result<String, String> {
    let run = || match format {
        Format::WordDocument => markup::docx(bytes),
        Format::Presentation => markup::pptx(bytes),
        Format::OpenDocumentText | Format::OpenDocumentPresentation => markup::odf(bytes),
        Format::Epub => markup::epub(bytes),
        Format::Spreadsheet => sheets::workbook(bytes),
        Format::Rtf => Ok(rtf::to_text(bytes)),
        Format::Html => Ok(html::to_text(&String::from_utf8_lossy(bytes))),
        Format::LegacyWord => binary_office::doc(bytes),
        Format::LegacyPowerPoint => binary_office::ppt(bytes),
        Format::Pdf => other::pdf(bytes),
        Format::Mobi => other::mobi(bytes),
        Format::OneNote => other::onenote(bytes, path),
        Format::ImageMetadata => other::exif(bytes),
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(r) => r,
        Err(_) => Err(format!("the {} reader failed on this file", format.id())),
    }
}

/// Converts HTML to its visible text.
pub fn html_to_text(html: &str) -> String {
    html::to_text(html)
}

/// The raw parts of a ZIP-based document (its XML), joined, for searching markup and
/// metadata the text reader leaves out.
pub fn raw_zip_text(bytes: &[u8]) -> Option<String> {
    markup::raw_parts(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    pub(crate) fn zip_with(files: &[(&str, &str)]) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut out);
            for (name, body) in files {
                w.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                w.write_all(body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        out.into_inner()
    }

    #[test]
    fn formats_by_extension() {
        assert_eq!(
            Format::for_path(Path::new("a/B.DOCX")),
            Some(Format::WordDocument)
        );
        assert_eq!(
            Format::for_path(Path::new("x.ods")),
            Some(Format::Spreadsheet)
        );
        assert_eq!(Format::for_path(Path::new("x.txt")), None);
        assert_eq!(Format::from_id("PDF"), Some(Format::Pdf));
        assert!(!Format::Html.enabled_by_default());
    }

    #[test]
    fn docx_text_with_paragraphs_and_tabs() {
        let xml = r#"<w:document xmlns:w="w"><w:body>
            <w:p><w:r><w:t>Quarterly</w:t></w:r><w:r><w:t xml:space="preserve"> report &amp; notes</w:t></w:r></w:p>
            <w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let bytes = zip_with(&[
            ("word/document.xml", xml),
            (
                "word/footer1.xml",
                "<w:ftr xmlns:w=\"w\"><w:p><w:r><w:t>Page footer</w:t></w:r></w:p></w:ftr>",
            ),
        ]);
        let text = extract(Format::WordDocument, &bytes, Path::new("t.docx")).unwrap();
        assert!(text.contains("Quarterly report & notes\n"), "{text:?}");
        assert!(text.contains("a\tb\n"));
        assert!(text.contains("Page footer"));
        let raw = raw_zip_text(&bytes).unwrap();
        assert!(raw.contains("<w:t>Quarterly</w:t>"));
    }

    #[test]
    fn pptx_slides_in_order() {
        let slide = |t: &str| {
            format!(
                "<p:sld xmlns:p=\"p\" xmlns:a=\"a\"><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:sld>"
            )
        };
        let (s1, s2, s10) = (slide("first"), slide("second"), slide("tenth"));
        let bytes = zip_with(&[
            ("ppt/slides/slide10.xml", &s10),
            ("ppt/slides/slide2.xml", &s2),
            ("ppt/slides/slide1.xml", &s1),
        ]);
        let text = extract(Format::Presentation, &bytes, Path::new("t.pptx")).unwrap();
        let (a, b, c) = (
            text.find("first").unwrap(),
            text.find("second").unwrap(),
            text.find("tenth").unwrap(),
        );
        assert!(a < b && b < c, "{text:?}");
    }

    #[test]
    fn odf_text() {
        let content = r#"<office:document-content xmlns:office="o" xmlns:text="t"><office:body><office:text>
            <text:h>Title</text:h><text:p>one<text:s/>two<text:tab/>three</text:p>
        </office:text></office:body></office:document-content>"#;
        let bytes = zip_with(&[("content.xml", content)]);
        let text = extract(Format::OpenDocumentText, &bytes, Path::new("t.odt")).unwrap();
        assert!(text.contains("Title\n"));
        assert!(text.contains("one two\tthree"));
    }

    #[test]
    fn epub_follows_spine() {
        let container = r#"<container><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#;
        let opf = r#"<package><manifest><item id="b" href="b.xhtml"/><item id="a" href="a.xhtml"/></manifest>
            <spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#;
        let bytes = zip_with(&[
            ("META-INF/container.xml", container),
            ("OEBPS/book.opf", opf),
            (
                "OEBPS/a.xhtml",
                "<html><body><p>Chapter one</p></body></html>",
            ),
            (
                "OEBPS/b.xhtml",
                "<html><body><p>Chapter two</p></body></html>",
            ),
        ]);
        let text = extract(Format::Epub, &bytes, Path::new("t.epub")).unwrap();
        assert!(text.find("Chapter one").unwrap() < text.find("Chapter two").unwrap());
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        for f in Format::ALL {
            let _ = extract(f, b"not a document", Path::new("x"));
        }
    }
}
