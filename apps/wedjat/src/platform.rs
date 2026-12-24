// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Opening files and showing them in the system file manager.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Starts a program without waiting for it.
fn launch(cmd: &mut Command) -> std::io::Result<()> {
    let mut child = cmd.spawn()?;
    // Collected when it ends; otherwise finished programs would stay in the process list.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(windows)]
fn open_default(path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    // Not through the command interpreter, which would run parts of some file names.
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call; the other
    // pointers may be null.
    #[allow(unsafe_code)]
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    match code {
        33.. => Ok(()),
        31 => Err(std::io::Error::other(
            "no program is set for this file type",
        )),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(target_os = "macos")]
fn open_default(path: &Path) -> std::io::Result<()> {
    launch(Command::new("open").arg(path))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn open_default(path: &Path) -> std::io::Result<()> {
    launch(Command::new("xdg-open").arg(path))
}

/// Opens `path` with its default application.
pub fn open(path: &Path) -> Result<(), String> {
    wedjat_core::policy::check(path)?;
    open_default(path).map_err(|e| format!("cannot open {}: {e}", path.display()))
}

/// Opens one of Wedjat's own pages in the browser.
pub fn open_page(address: &str) -> Result<(), String> {
    if !address.starts_with("https://github.com/MenaHabib/wedjat/") {
        return Err("this is not one of Wedjat's pages".into());
    }
    open_default(Path::new(address)).map_err(|e| format!("cannot open {address}: {e}"))
}

#[cfg(windows)]
fn show(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    // Explorer reads its command line itself and wants the quotes only around the path (file
    // names can't contain quotes).
    let mut arg = std::ffi::OsString::from("/select,\"");
    arg.push(path);
    arg.push("\"");
    launch(Command::new("explorer").raw_arg(arg))
}

#[cfg(target_os = "macos")]
fn show(path: &Path) -> std::io::Result<()> {
    launch(Command::new("open").arg("-R").arg(path))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn show(path: &Path) -> std::io::Result<()> {
    launch(Command::new("xdg-open").arg(path.parent().unwrap_or(path)))
}

/// Shows `path` in the file manager, selected where the platform supports it.
pub fn reveal(path: &Path) -> Result<(), String> {
    wedjat_core::policy::check(path)?;
    show(path).map_err(|e| format!("cannot show {}: {e}", path.display()))
}

/// Editor presets: (name, command template). `{file}`, `{line}` and `{folder}` are replaced.
pub const EDITORS: &[(&str, &str)] = &[
    ("Visual Studio Code", "code --goto \"{file}:{line}\""),
    ("VSCodium", "codium --goto \"{file}:{line}\""),
    ("Sublime Text", "subl \"{file}:{line}\""),
    ("Zed", "zed \"{file}:{line}\""),
    ("JetBrains IDE", "idea --line {line} \"{file}\""),
    ("Notepad++", "notepad++ -n{line} \"{file}\""),
    ("Vim (graphical)", "gvim +{line} \"{file}\""),
    ("Emacs", "emacs +{line} \"{file}\""),
    ("Kate", "kate --line {line} \"{file}\""),
    ("gedit", "gedit +{line} \"{file}\""),
    ("Notepad", "notepad \"{file}\""),
    ("TextEdit", "open -a TextEdit \"{file}\""),
];

/// Splits a command line into words; double quotes group words, `\"` is a quote.
pub fn split_command(cmd: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut has_word = false;
    let mut chars = cmd.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
                has_word = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                has_word = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_word {
                    words.push(std::mem::take(&mut cur));
                    has_word = false;
                }
            }
            c => {
                cur.push(c);
                has_word = true;
            }
        }
    }
    if has_word {
        words.push(cur);
    }
    words
}

/// Opens `file` at `line` with the editor command `template`.
pub fn open_in_editor(template: &str, file: &Path, line: u64) -> Result<(), String> {
    wedjat_core::policy::check(file)?;
    let folder = file
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let words: Vec<String> = split_command(template)
        .into_iter()
        .map(|w| {
            w.replace("{file}", &file.display().to_string())
                .replace("{line}", &line.max(1).to_string())
                .replace("{folder}", &folder)
        })
        .collect();
    let Some((program, args)) = words.split_first() else {
        return Err("no editor command is set (Tools ➡ Settings)".into());
    };
    launch(Command::new(find_program(program)).args(args))
        .map_err(|e| format!("cannot start {program}: {e}"))
}

/// The file of a program given by name. Editors on Windows are often batch files (code.cmd),
/// which are only found with their file type; the standard library then takes care that no
/// part of a file name is run.
fn find_program(program: &str) -> PathBuf {
    let given = PathBuf::from(program);
    if !cfg!(windows) || given.extension().is_some() || given.components().count() > 1 {
        return given;
    }
    let folders = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&folders)
        .filter(|d| d.is_absolute())
        .flat_map(|d| ["exe", "cmd", "bat"].map(|ext| d.join(&given).with_extension(ext)))
        .find(|p| p.is_file())
        .unwrap_or(given)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_words() {
        assert_eq!(
            split_command(r#"code --goto "{file}:{line}""#),
            vec!["code", "--goto", "{file}:{line}"]
        );
        assert_eq!(split_command(r#"a "" b"#), vec!["a", "", "b"]);
        assert_eq!(split_command(r#"say \"hi\""#), vec!["say", "\"hi\""]);
    }
}
