// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Opening files and showing them in the system file manager.

use std::path::Path;
use std::process::Command;

/// Opens `path` with its default application.
pub fn open(path: &Path) -> Result<(), String> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]).arg(path);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(path);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot open {}: {e}", path.display()))
}

/// Shows `path` in the file manager, selected where the platform supports it.
pub fn reveal(path: &Path) -> Result<(), String> {
    let result = if cfg!(windows) {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        Command::new("explorer").arg(arg).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg("-R").arg(path).spawn()
    } else {
        let folder = path.parent().unwrap_or(path);
        Command::new("xdg-open").arg(folder).spawn()
    };
    result
        .map(|_| ())
        .map_err(|e| format!("cannot show {}: {e}", path.display()))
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
        return Err("no editor command is set (Tools → Settings)".into());
    };
    match Command::new(program).args(args).spawn() {
        Ok(_) => Ok(()),
        // Windows editors are often batch files (code.cmd), which need the command shell.
        Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::NotFound => Command::new("cmd")
            .arg("/C")
            .arg(program)
            .args(args)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("cannot start {program}: {e}")),
        Err(e) => Err(format!("cannot start {program}: {e}")),
    }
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
