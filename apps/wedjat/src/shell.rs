// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Integration with the system: a "Search with Wedjat" entry in the file manager's menu for
//! folders, and opening Wedjat's saved searches, tabs and workspaces by double-clicking them.
//! Everything is installed for the current user only (no administrator rights needed).
//!
//! * Windows: registry keys under `HKEY_CURRENT_USER\Software\Classes`.
//! * Linux: a desktop entry, file types, and menu entries for Files (GNOME), Dolphin (KDE)
//!   and Nemo (Cinnamon), in the user's data folder.
//! * macOS: comes with the application bundle (Finder reads it from there).

use std::path::PathBuf;

const MENU_LABEL: &str = "Search with Wedjat";

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("cannot find the program: {e}"))
}

#[cfg(windows)]
mod imp {
    use super::{MENU_LABEL, exe};
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    const KINDS: [(&str, &str, &str); 3] = [
        ("wedjat-search", "Wedjat.Search", "Wedjat saved search"),
        ("wedjat-tab", "Wedjat.Tab", "Wedjat saved tab"),
        ("wedjat-workspace", "Wedjat.Workspace", "Wedjat workspace"),
    ];

    fn classes() -> Result<RegKey, String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags("Software\\Classes", winreg::enums::KEY_ALL_ACCESS)
            .map_err(|e| e.to_string())
    }

    pub fn install() -> Result<String, String> {
        let exe = exe()?.display().to_string();
        let c = classes()?;
        for (key, arg) in [
            ("Directory\\shell\\Wedjat", "\"%1\""),
            ("Directory\\Background\\shell\\Wedjat", "\"%V\""),
            // A drive is given as C:\, and a quote after that would count as escaped.
            ("Drive\\shell\\Wedjat", "%1"),
        ] {
            let (k, _) = c.create_subkey(key).map_err(|e| e.to_string())?;
            k.set_value("", &MENU_LABEL).map_err(|e| e.to_string())?;
            k.set_value("Icon", &format!("\"{exe}\""))
                .map_err(|e| e.to_string())?;
            let (cmd, _) = k.create_subkey("command").map_err(|e| e.to_string())?;
            cmd.set_value("", &format!("\"{exe}\" {arg}"))
                .map_err(|e| e.to_string())?;
        }
        for (ext, prog_id, label) in KINDS {
            let (e, _) = c
                .create_subkey(format!(".{ext}"))
                .map_err(|e| e.to_string())?;
            e.set_value("", &prog_id).map_err(|e| e.to_string())?;
            let (p, _) = c.create_subkey(prog_id).map_err(|e| e.to_string())?;
            p.set_value("", &label).map_err(|e| e.to_string())?;
            let (icon, _) = p.create_subkey("DefaultIcon").map_err(|e| e.to_string())?;
            icon.set_value("", &format!("\"{exe}\",0"))
                .map_err(|e| e.to_string())?;
            let (cmd, _) = p
                .create_subkey("shell\\open\\command")
                .map_err(|e| e.to_string())?;
            cmd.set_value("", &format!("\"{exe}\" --open \"%1\""))
                .map_err(|e| e.to_string())?;
        }
        Ok("Added “Search with Wedjat” to the Explorer menu for folders and drives, and file types for saved searches.".into())
    }

    pub fn uninstall() -> Result<String, String> {
        let c = classes()?;
        for key in [
            "Directory\\shell\\Wedjat",
            "Directory\\Background\\shell\\Wedjat",
            "Drive\\shell\\Wedjat",
        ] {
            let _ = c.delete_subkey_all(key);
        }
        for (ext, prog_id, _) in KINDS {
            let _ = c.delete_subkey_all(format!(".{ext}"));
            let _ = c.delete_subkey_all(prog_id);
        }
        Ok("Removed Wedjat from the Explorer menus and file types.".into())
    }

    pub fn installed() -> bool {
        classes().is_ok_and(|c| c.open_subkey("Directory\\shell\\Wedjat").is_ok())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    pub fn install() -> Result<String, String> {
        Err(
            "On macOS the Finder menu and file types come with the Wedjat application bundle."
                .into(),
        )
    }
    pub fn uninstall() -> Result<String, String> {
        Err("On macOS, remove the Wedjat application to remove its Finder entries.".into())
    }
    pub fn installed() -> bool {
        false
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use super::{MENU_LABEL, exe};
    use std::path::PathBuf;

    fn data_home() -> PathBuf {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")))
            .unwrap_or_else(std::env::temp_dir)
    }

    fn files() -> Vec<PathBuf> {
        let d = data_home();
        vec![
            d.join("applications").join("wedjat.desktop"),
            d.join("mime").join("packages").join("wedjat.xml"),
            d.join("kio")
                .join("servicemenus")
                .join("wedjat-search.desktop"),
            d.join("nemo")
                .join("actions")
                .join("wedjat-search.nemo_action"),
            d.join("nautilus").join("scripts").join(MENU_LABEL),
        ]
    }

    /// The application icon, in the sizes that menus and file managers use.
    fn icons() -> impl Iterator<Item = (usize, PathBuf)> {
        let d = data_home().join("icons").join("hicolor");
        [16, 24, 32, 48, 64, 128, 256].into_iter().map(move |s| {
            let folder = d.join(format!("{s}x{s}")).join("apps");
            (s, folder.join("wedjat.png"))
        })
    }

    fn write(path: &PathBuf, text: impl AsRef<[u8]>, executable: bool) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        if executable {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
        }
        Ok(())
    }

    /// A program path for the `Exec` line of a desktop entry.
    pub(super) fn exec_word(path: &str) -> String {
        let mut s = String::from("\"");
        for c in path.chars() {
            match c {
                // Escaped once for the quoted word, and once more for the entry's value.
                '\\' => s.push_str("\\\\\\\\"),
                '"' | '`' | '$' => {
                    s.push_str("\\\\");
                    s.push(c);
                }
                '%' => s.push_str("%%"),
                c => s.push(c),
            }
        }
        s.push('"');
        s
    }

    /// A word for a shell script.
    pub(super) fn shell_word(text: &str) -> String {
        format!("'{}'", text.replace('\'', "'\\''"))
    }

    fn refresh() {
        let d = data_home();
        let _ = std::process::Command::new("update-mime-database")
            .arg(d.join("mime"))
            .status();
        let _ = std::process::Command::new("update-desktop-database")
            .arg(d.join("applications"))
            .status();
    }

    pub fn install() -> Result<String, String> {
        let program = exe()?.display().to_string();
        if program.chars().any(char::is_control) {
            return Err("the path of the Wedjat program contains control characters".into());
        }
        let exe = exec_word(&program);
        for (size, path) in icons() {
            let pixels = crate::icon::tile(crate::icon::Tile::Night, size);
            write(&path, crate::icon::png(&pixels, size)?, false)?;
        }
        let f = files();
        write(
            &f[0],
            format!(
                "[Desktop Entry]\nType=Application\nName=Wedjat\nComment=Find files by name and content\nExec={exe} --open %f\nIcon=wedjat\nStartupWMClass=Wedjat\nTerminal=false\nCategories=Utility;FileTools;\nMimeType=application/x-wedjat-search;application/x-wedjat-tab;application/x-wedjat-workspace;\n"
            ),
            false,
        )?;
        write(
            &f[1],
            r#"<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-wedjat-search"><comment>Wedjat saved search</comment><icon name="wedjat"/><glob pattern="*.wedjat-search"/></mime-type>
  <mime-type type="application/x-wedjat-tab"><comment>Wedjat saved tab</comment><icon name="wedjat"/><glob pattern="*.wedjat-tab"/></mime-type>
  <mime-type type="application/x-wedjat-workspace"><comment>Wedjat workspace</comment><icon name="wedjat"/><glob pattern="*.wedjat-workspace"/></mime-type>
</mime-info>
"#,
            false,
        )?;
        write(
            &f[2],
            format!(
                "[Desktop Entry]\nType=Service\nMimeType=inode/directory;\nActions=wedjatSearch;\n\n[Desktop Action wedjatSearch]\nName={MENU_LABEL}\nIcon=wedjat\nExec={exe} %f\n"
            ),
            true,
        )?;
        write(
            &f[3],
            format!(
                "[Nemo Action]\nName={MENU_LABEL}\nComment=Search this folder with Wedjat\nExec={exe} %F\nIcon-Name=wedjat\nSelection=any\nExtensions=dir;\n"
            ),
            false,
        )?;
        write(
            &f[4],
            format!(
                "#!/bin/sh
# Search the selected folders (or the current one) with Wedjat.
set --
while IFS= read -r p; do
  if [ -n \"$p\" ]; then set -- \"$@\" \"$p\"; fi
done <<WEDJAT_END
$NAUTILUS_SCRIPT_SELECTED_FILE_PATHS
WEDJAT_END
if [ $# -eq 0 ]; then set -- \"$PWD\"; fi
exec {} \"$@\"
",
                shell_word(&program)
            ),
            true,
        )?;
        refresh();
        Ok("Added “Search with Wedjat” to the folder menus of Files (Scripts), Dolphin and Nemo, and file types for saved searches.".into())
    }

    pub fn uninstall() -> Result<String, String> {
        for f in files().into_iter().chain(icons().map(|(_, p)| p)) {
            let _ = std::fs::remove_file(f);
        }
        refresh();
        Ok("Removed Wedjat from the file manager menus and file types.".into())
    }

    pub fn installed() -> bool {
        files()[0].exists()
    }
}

/// Adds the menu entries and file types. Returns a message for the user.
pub fn install() -> Result<String, String> {
    imp::install()
}

/// Removes them.
pub fn uninstall() -> Result<String, String> {
    imp::uninstall()
}

/// Whether they are installed.
pub fn installed() -> bool {
    imp::installed()
}

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
mod tests {
    use super::imp::{exec_word, shell_word};

    #[test]
    fn program_paths_are_escaped() {
        assert_eq!(exec_word("/opt/a b/x"), "\"/opt/a b/x\"");
        assert_eq!(exec_word("/o/$(x)%"), "\"/o/\\\\$(x)%%\"");
        assert_eq!(shell_word("a'b"), "'a'\\''b'");
    }
}
