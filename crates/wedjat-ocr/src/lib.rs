// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Text recognition (OCR). Wedjat runs the Tesseract program on pictures and on the pages of
//! scanned PDFs. The Windows installer brings it along; elsewhere it is installed separately.

pub mod process;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Picture types Tesseract can read.
pub const IMAGE_EXTENSIONS: [&str; 13] = [
    "png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif", "webp", "pnm", "pbm", "pgm", "ppm", "jp2",
];

/// Whether a file name is a picture that can be recognised.
pub fn is_image(name: &str) -> bool {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.as_str()))
}

fn program_name() -> &'static str {
    if cfg!(windows) {
        "tesseract.exe"
    } else {
        "tesseract"
    }
}

/// The folder next to Wedjat's own programs in which its Tesseract is.
fn own_folder() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    Some(program.parent()?.join("tesseract"))
}

/// Finds the Tesseract program: the configured path, next to Wedjat, on the `PATH`, in the
/// usual install folders, and last the one that came with Wedjat. (One that the user installed
/// may have more languages.)
pub fn find_tesseract(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = configured.filter(|p| !p.as_os_str().is_empty()) {
        return p.is_file().then(|| p.to_path_buf());
    }
    let name = program_name();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        candidates.push(dir.join(name));
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|d| d.join(name)));
    }
    if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                candidates.push(PathBuf::from(&base).join("Tesseract-OCR").join(name));
                candidates.push(
                    PathBuf::from(&base)
                        .join("Programs")
                        .join("Tesseract-OCR")
                        .join(name),
                );
            }
        }
    } else {
        for dir in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/usr/bin",
            "/opt/local/bin",
        ] {
            candidates.push(PathBuf::from(dir).join(name));
        }
    }
    candidates.extend(own_folder().map(|d| d.join(name)));
    candidates.into_iter().find(|p| p.is_file())
}

fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    // One thread per recognition: Wedjat already runs several at once.
    cmd.env("OMP_THREAD_LIMIT", "1");
    // The program that came with Wedjat has its own language data, whatever this variable says
    // for another one.
    if let Some(own) = own_folder().filter(|d| exe.parent() == Some(d.as_path())) {
        cmd.env("TESSDATA_PREFIX", own.join("tessdata"));
    }
    cmd
}

/// Most text accepted from one recognition.
const MAX_OUTPUT: u64 = 64 * 1024 * 1024;

/// Runs a command, stopping it after `timeout`. Returns standard output.
fn run(cmd: Command, timeout: Duration) -> Result<String, String> {
    process::run(cmd, timeout, MAX_OUTPUT)
        .map(|out| String::from_utf8_lossy(&out).into_owned())
        .map_err(|e| format!("Tesseract: {e}"))
}

/// The version line of a Tesseract program.
pub fn version(exe: &Path) -> Result<String, String> {
    let mut cmd = command(exe);
    cmd.arg("--version");
    let out = run(cmd, Duration::from_secs(10))?;
    Ok(out.lines().next().unwrap_or("").trim().to_string())
}

/// Languages installed for a Tesseract program (codes like `eng`, `deu`), without the
/// script-detection data.
pub fn languages(exe: &Path) -> Result<Vec<String>, String> {
    let mut cmd = command(exe);
    cmd.arg("--list-langs");
    let out = run(cmd, Duration::from_secs(10))?;
    let mut langs: Vec<String> = out
        .lines()
        .skip_while(|l| !l.contains("languages"))
        .skip(1)
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "osd")
        .map(str::to_string)
        .collect();
    langs.sort();
    Ok(langs)
}

/// The name of a language whose code Tesseract uses; the code itself for less usual ones.
pub fn language_name(code: &str) -> &str {
    match code {
        "ara" => "Arabic",
        "chi_sim" => "Chinese (simplified)",
        "chi_tra" => "Chinese (traditional)",
        "deu" => "German",
        "ell" => "Greek",
        "eng" => "English",
        "fas" => "Persian",
        "fra" => "French",
        "heb" => "Hebrew",
        "hin" => "Hindi",
        "ita" => "Italian",
        "jpn" => "Japanese",
        "kor" => "Korean",
        "nld" => "Dutch",
        "pol" => "Polish",
        "por" => "Portuguese",
        "rus" => "Russian",
        "spa" => "Spanish",
        "tur" => "Turkish",
        "ukr" => "Ukrainian",
        "urd" => "Urdu",
        other => other,
    }
}

/// A configured recogniser.
#[derive(Debug, Clone)]
pub struct Ocr {
    pub exe: PathBuf,
    /// Languages joined with `+`, e.g. `eng+deu` (empty: Tesseract's default).
    pub languages: String,
    pub timeout: Duration,
}

impl Ocr {
    /// Recognises the text of a picture file.
    pub fn image_file(&self, path: &Path) -> Result<String, String> {
        // Not every Tesseract can read these.
        let kind = path.extension().unwrap_or_default().to_ascii_lowercase();
        if kind == "gif" || kind == "webp" {
            let picture = image::ImageReader::open(path)
                .and_then(|r| r.with_guessed_format())
                .map_err(|e| e.to_string())?
                .decode()
                .map_err(|e| e.to_string())?;
            // On white, where the picture is transparent.
            let mut page = image::RgbaImage::from_pixel(
                picture.width(),
                picture.height(),
                image::Rgba([255; 4]),
            );
            image::imageops::overlay(&mut page, &picture.to_rgba8(), 0, 0);
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(page)
                .to_luma8()
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            return self.image_bytes(&png.into_inner(), "png");
        }
        let mut cmd = command(&self.exe);
        cmd.arg(path).arg("stdout");
        if !self.languages.is_empty() {
            // The names become file names of language data: nothing outside its folder.
            let odd = |c: char| !(c.is_ascii_alphanumeric() || "_-+/".contains(c));
            if self.languages.contains(odd) || self.languages.starts_with(['/', '-']) {
                return Err(format!("not a language name: {}", self.languages));
            }
            cmd.arg("-l").arg(&self.languages);
        }
        run(cmd, self.timeout).map(|t| tidy(&t))
    }

    /// Recognises the text of a picture held in memory; `ext` is its file type (e.g. `png`).
    pub fn image_bytes(&self, bytes: &[u8], ext: &str) -> Result<String, String> {
        let mut file = tempfile::Builder::new()
            .prefix("wedjat-ocr-")
            .suffix(&format!(".{ext}"))
            .tempfile()
            .map_err(|e| format!("cannot create a temporary file: {e}"))?;
        std::io::Write::write_all(&mut file, bytes).map_err(|e| e.to_string())?;
        self.image_file(file.path())
    }

    /// Recognises the pages of a PDF, up to `max_pages` pages. Returns the text and the number
    /// of pages recognised.
    pub fn pdf(&self, bytes: &[u8], max_pages: usize) -> Result<(String, usize), String> {
        let failed = |_| "the PDF reader failed on this file".to_string();
        let document = std::panic::catch_unwind(|| wedjat_pdf::Document::open(bytes.to_vec()))
            .map_err(failed)??;
        let document = std::panic::AssertUnwindSafe(document);
        let mut text = String::new();
        let mut done = 0;
        let mut first_error = None;
        for page in 0..document.page_count().min(max_pages) {
            let recognised = std::panic::catch_unwind(|| page_png(&document, page))
                .map_err(failed)
                .and_then(|picture| match picture? {
                    Some(png) => self.image_bytes(&png, "png").map(Some),
                    None => Ok(None),
                });
            match recognised {
                Ok(Some(t)) => {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&t);
                    done += 1;
                }
                // An empty page.
                Ok(None) => {}
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        match (done, first_error) {
            (0, Some(e)) => Err(e),
            _ => Ok((text, done)),
        }
    }
}

/// A PDF page as a grey PNG picture; `None` when there is nothing on it.
fn page_png(document: &wedjat_pdf::Document, page: usize) -> Result<Option<Vec<u8>>, String> {
    let Some(picture) = document.render(page, document.scan_scale(page)) else {
        return Ok(None);
    };
    let grey: Vec<u8> = picture
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| ((u32::from(p[0]) * 77 + u32::from(p[1]) * 150 + u32::from(p[2]) * 29) >> 8) as u8)
        .collect();
    if grey.iter().all(|&g| g == grey[0]) {
        if document.is_scan(page) {
            return Err(format!(
                "the picture on page {} could not be read",
                page + 1
            ));
        }
        return Ok(None);
    }
    let (w, h) = (picture.width as u32, picture.height as u32);
    let mut out = std::io::Cursor::new(Vec::new());
    image::GrayImage::from_raw(w, h, grey)
        .ok_or("the page could not be drawn")?
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(Some(out.into_inner()))
}

/// Removes the form feeds and trailing blank lines Tesseract adds.
fn tidy(text: &str) -> String {
    let t = text.replace('\u{c}', "\n");
    let lines: Vec<&str> = t.lines().map(str::trim_end).collect();
    let mut out = lines.join("\n");
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

/// The number of pages of a PDF.
pub fn pdf_page_count(bytes: &[u8]) -> Option<usize> {
    let run = || {
        Some(
            wedjat_pdf::Document::open(bytes.to_vec())
                .ok()?
                .page_count(),
        )
    };
    std::panic::catch_unwind(run).ok().flatten()
}

/// How many characters of text there are, ignoring white space (used to tell scanned PDFs,
/// which have little or no text, from PDFs that have text).
pub fn visible_chars(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_tidying() {
        assert!(is_image("scan.TIFF"));
        assert!(!is_image("notes.txt"));
        assert_eq!(tidy("one  \ntwo\n\n\u{c}"), "one\ntwo");
        assert_eq!(visible_chars(" a b\n c "), 3);
    }
}
