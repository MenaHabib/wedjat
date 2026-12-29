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
//! * Windows: registry keys under `HKEY_CURRENT_USER\Software\Classes`, or under
//!   `HKEY_LOCAL_MACHINE\Software\Classes` for a copy installed for everyone.
//! * Linux: a desktop entry, file types, and menu entries for Files (GNOME), Dolphin (KDE)
//!   and Nemo (Cinnamon), in the user's data folder.
//! * macOS: comes with the application bundle (Finder reads it from there).

use std::path::PathBuf;

const MENU_LABEL: &str = "Search with Wedjat";

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("cannot find the program: {e}"))
}

#[cfg(windows)]
pub use imp::{SENDER, has_hotkey, register_sender, set_hotkey};

#[cfg(windows)]
mod imp {
    use super::{MENU_LABEL, exe};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{HSTRING, Interface};
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS};

    const KINDS: [(&str, &str, &str); 3] = [
        ("wedjat-search", "Wedjat.Search", "Wedjat saved search"),
        ("wedjat-tab", "Wedjat.Tab", "Wedjat saved tab"),
        ("wedjat-workspace", "Wedjat.Workspace", "Wedjat workspace"),
    ];

    fn classes() -> Result<RegKey, String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey("Software\\Classes")
            .map(|(key, _)| key)
            .map_err(|e| e.to_string())
    }

    /// The classes for everyone, when this program may change them.
    fn everyones_classes() -> Option<RegKey> {
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags("Software\\Classes", KEY_ALL_ACCESS)
            .ok()
    }

    /// Where the menu entries and file types go: for everyone, when Wedjat is installed for
    /// everyone and this program may write there; otherwise for the user.
    fn menu_classes() -> Result<RegKey, String> {
        match everyones_classes() {
            Some(c) if crate::updates::for_everyone() => Ok(c),
            _ => classes(),
        }
    }

    fn has_menu(c: &RegKey) -> bool {
        c.open_subkey("Directory\\shell\\Wedjat").is_ok()
    }

    pub fn install() -> Result<String, String> {
        let exe = exe()?.display().to_string();
        let c = menu_classes()?;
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
        let user = classes()?;
        for c in everyones_classes().iter().chain([&user]) {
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
        }
        let _ = user.delete_subkey_all(sender_key());
        if RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey("Software\\Classes")
            .is_ok_and(|c| has_menu(&c))
        {
            return Err(
                "Wedjat is in the menu for everyone on this computer, and only an administrator \
                 can remove it from there."
                    .into(),
            );
        }
        Ok("Removed Wedjat from the Explorer menus and file types.".into())
    }

    pub fn installed() -> bool {
        classes().is_ok_and(|c| has_menu(&c))
            || RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey("Software\\Classes")
                .is_ok_and(|c| has_menu(&c))
    }

    /// Ctrl+Alt+F: the key's letter, and the marks for Ctrl and Alt above it.
    const HOTKEY: u16 = 0x0600 | b'F' as u16;

    /// The entry in the Start menu, which the installer makes as well. Windows watches the keys
    /// of the entries there.
    fn start_menu_entry() -> Result<std::path::PathBuf, String> {
        let programs = dirs::config_dir()
            .ok_or("the Start menu folder is unknown")?
            .join("Microsoft\\Windows\\Start Menu\\Programs");
        Ok(programs.join("Wedjat.lnk"))
    }

    /// The Start menu entry for everyone, made when Wedjat is installed for everyone.
    fn everyones_entry() -> Option<std::path::PathBuf> {
        let data = std::env::var_os("ProgramData")?;
        Some(
            std::path::PathBuf::from(data)
                .join("Microsoft\\Windows\\Start Menu\\Programs\\Wedjat.lnk"),
        )
    }

    /// The entry as an object, read from its file if there is one.
    #[allow(unsafe_code)]
    fn link(file: &std::path::Path) -> windows::core::Result<IShellLinkW> {
        // SAFETY: called on the thread of the window, where the window library has set up COM;
        // the name outlives the call.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            if file.exists() {
                link.cast::<IPersistFile>()?
                    .Load(&HSTRING::from(file), STGM_READ)?;
            }
            Ok(link)
        }
    }

    /// Whether Ctrl+Alt+F opens Wedjat from any program.
    fn has_keys(file: &std::path::Path) -> bool {
        // SAFETY: the call only returns a number.
        #[allow(unsafe_code)]
        let keys = link(file).and_then(|l| unsafe { l.GetHotkey() });
        file.exists() && keys == Ok(HOTKEY)
    }

    pub fn has_hotkey() -> bool {
        start_menu_entry().is_ok_and(|f| has_keys(&f))
            || everyones_entry().is_some_and(|f| has_keys(&f))
    }

    /// Sets or removes the keys of a Start menu entry.
    #[allow(unsafe_code)]
    fn save_keys(file: &std::path::Path, on: bool) -> Result<(), String> {
        let exe = exe()?;
        let save = || -> windows::core::Result<()> {
            let link = link(file)?;
            let path = HSTRING::from(file);
            // SAFETY: as in `link`; the names outlive the calls.
            unsafe {
                if on {
                    link.SetPath(&HSTRING::from(exe.as_path()))?;
                }
                link.SetHotkey(if on { HOTKEY } else { 0 })?;
                link.cast::<IPersistFile>()?.Save(&path, true)
            }
        };
        save().map_err(|e| format!("the shortcut could not be saved: {}", e.message()))
    }

    /// Sets or removes the keys. They go on the user's own Start menu entry, or on the one for
    /// everyone when only that is there; when Windows does not let this program change that one,
    /// the user gets an entry of their own.
    pub fn set_hotkey(on: bool) -> Result<(), String> {
        let mine = start_menu_entry()?;
        let everyones = everyones_entry().filter(|f| f.exists());
        if !on {
            for file in [Some(mine), everyones].into_iter().flatten() {
                if has_keys(&file) {
                    save_keys(&file, false)?;
                }
            }
            return Ok(());
        }
        match everyones {
            Some(file) if !mine.exists() => {
                save_keys(&file, true).or_else(|_| save_keys(&mine, true))
            }
            _ => save_keys(&mine, true),
        }
    }

    /// The name under which Windows knows the sender of notifications.
    pub const SENDER: &str = "MenaHabib.Wedjat";

    fn sender_key() -> String {
        format!("AppUserModelId\\{SENDER}")
    }

    /// Tells Windows the name and the picture to show with notifications.
    pub fn register_sender() -> Result<(), String> {
        let picture = wedjat_core::paths::data_dir().join("wedjat.png");
        let png = include_bytes!("../../../assets/icon/wedjat.png");
        if std::fs::read(&picture).ok().as_deref() != Some(png.as_slice()) {
            wedjat_core::paths::write_atomic(&picture, png).map_err(|e| e.to_string())?;
        }
        let (key, _) = classes()?
            .create_subkey(sender_key())
            .map_err(|e| e.to_string())?;
        key.set_value("DisplayName", &"Wedjat")
            .and_then(|()| key.set_value("IconUri", &picture.display().to_string()))
            .map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{MENU_LABEL, exe};
    use std::path::PathBuf;

    /// A quick action of Finder is a folder with two property lists.
    fn action() -> Result<PathBuf, String> {
        let services = dirs::home_dir()
            .ok_or("the home folder is unknown")?
            .join("Library")
            .join("Services");
        Ok(services.join(format!("{MENU_LABEL}.workflow")))
    }

    fn refresh() {
        let _ = std::process::Command::new("/System/Library/CoreServices/pbs")
            .arg("-update")
            .status();
    }

    pub fn install() -> Result<String, String> {
        let program = exe()?.display().to_string();
        let script = format!("exec '{}' \"$@\"", program.replace('\'', "'\\''"));
        let contents = action()?.join("Contents");
        std::fs::create_dir_all(&contents).map_err(|e| format!("{}: {e}", contents.display()))?;
        for (name, text) in [
            ("Info.plist", INFO.replace("@LABEL@", MENU_LABEL)),
            (
                "document.wflow",
                WORKFLOW.replace("@SCRIPT@", &xml(&script)),
            ),
        ] {
            let path = contents.join(name);
            std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        refresh();
        Ok("Added “Search with Wedjat” to Finder's quick actions for folders.".into())
    }

    pub fn uninstall() -> Result<String, String> {
        let action = action()?;
        if action.exists() {
            std::fs::remove_dir_all(&action).map_err(|e| format!("{}: {e}", action.display()))?;
        }
        refresh();
        Ok("Removed Wedjat from Finder's quick actions.".into())
    }

    pub fn installed() -> bool {
        action().is_ok_and(|a| a.exists())
    }

    fn xml(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    const INFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>NSServices</key>
  <array>
    <dict>
      <key>NSMenuItem</key>
      <dict><key>default</key><string>@LABEL@</string></dict>
      <key>NSMessage</key>
      <string>runWorkflowAsService</string>
      <key>NSRequiredContext</key>
      <dict><key>NSApplicationIdentifier</key><string>com.apple.finder</string></dict>
      <key>NSSendFileTypes</key>
      <array><string>public.folder</string></array>
    </dict>
  </array>
</dict>
</plist>
"#;

    /// One step: a shell script that gets the folders as arguments.
    const WORKFLOW: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>AMApplicationVersion</key><string>2.10</string>
  <key>AMDocumentVersion</key><string>2</string>
  <key>actions</key>
  <array>
    <dict>
      <key>action</key>
      <dict>
        <key>ActionBundlePath</key><string>/System/Library/Automator/Run Shell Script.action</string>
        <key>ActionName</key><string>Run Shell Script</string>
        <key>ActionParameters</key>
        <dict>
          <key>COMMAND_STRING</key><string>@SCRIPT@</string>
          <key>CheckedForUserDefaultShell</key><true/>
          <key>inputMethod</key><integer>1</integer>
          <key>shell</key><string>/bin/sh</string>
          <key>source</key><string></string>
        </dict>
        <key>BundleIdentifier</key><string>com.apple.RunShellScript</string>
        <key>Class Name</key><string>RunShellScriptAction</string>
        <key>AMAccepts</key>
        <dict>
          <key>Container</key><string>List</string>
          <key>Optional</key><true/>
          <key>Types</key><array><string>com.apple.cocoa.string</string></array>
        </dict>
        <key>AMProvides</key>
        <dict>
          <key>Container</key><string>List</string>
          <key>Types</key><array><string>com.apple.cocoa.string</string></array>
        </dict>
      </dict>
    </dict>
  </array>
  <key>connectors</key><dict/>
  <key>workflowMetaData</key>
  <dict>
    <key>serviceInputTypeIdentifier</key><string>com.apple.Automator.fileSystemObject.folder</string>
    <key>serviceApplicationBundleID</key><string>com.apple.finder</string>
    <key>serviceOutputTypeIdentifier</key><string>com.apple.Automator.nothing</string>
    <key>workflowTypeIdentifier</key><string>com.apple.Automator.servicesMenu</string>
  </dict>
</dict>
</plist>
"#;
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use super::{MENU_LABEL, exe};
    use std::path::{Path, PathBuf};

    const MIME_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-wedjat-search"><comment>Wedjat saved search</comment><icon name="wedjat"/><glob pattern="*.wedjat-search"/></mime-type>
  <mime-type type="application/x-wedjat-tab"><comment>Wedjat saved tab</comment><icon name="wedjat"/><glob pattern="*.wedjat-tab"/></mime-type>
  <mime-type type="application/x-wedjat-workspace"><comment>Wedjat workspace</comment><icon name="wedjat"/><glob pattern="*.wedjat-workspace"/></mime-type>
</mime-info>
"#;

    fn data_home() -> PathBuf {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")))
            .unwrap_or_else(std::env::temp_dir)
    }

    /// The per-user script of the file manager Files; it has no folder for all users.
    fn files_script() -> PathBuf {
        PathBuf::from("nautilus").join("scripts").join(MENU_LABEL)
    }

    /// A file to install: its place below the data folder, its contents, and whether it is a
    /// program.
    struct Entry {
        place: PathBuf,
        contents: Vec<u8>,
        executable: bool,
    }

    fn write(root: &Path, e: &Entry) -> Result<(), String> {
        let path = root.join(&e.place);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, &e.contents).map_err(|e| format!("{}: {e}", path.display()))?;
        if e.executable {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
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

    /// Everything there is to install for the program with this path (or name, when it is in the
    /// search path).
    fn entries(program: &str) -> Result<Vec<Entry>, String> {
        if program.chars().any(char::is_control) {
            return Err("the path of the Wedjat program contains control characters".into());
        }
        let exe = exec_word(program);
        let text = |place: &str, contents: String, executable| Entry {
            place: PathBuf::from(place),
            contents: contents.into_bytes(),
            executable,
        };
        let mut all = vec![
            text(
                "applications/wedjat.desktop",
                format!(
                    "[Desktop Entry]\nType=Application\nName=Wedjat\nComment=Find files by name and content\nExec={exe} --open %f\nIcon=wedjat\nStartupWMClass=Wedjat\nTerminal=false\nCategories=Utility;FileTools;\nMimeType=application/x-wedjat-search;application/x-wedjat-tab;application/x-wedjat-workspace;\n"
                ),
                false,
            ),
            text("mime/packages/wedjat.xml", MIME_TYPES.into(), false),
            text(
                "kio/servicemenus/wedjat-search.desktop",
                format!(
                    "[Desktop Entry]\nType=Service\nMimeType=inode/directory;\nActions=wedjatSearch;\n\n[Desktop Action wedjatSearch]\nName={MENU_LABEL}\nIcon=wedjat\nExec={exe} %f\n"
                ),
                true,
            ),
            text(
                "nemo/actions/wedjat-search.nemo_action",
                format!(
                    "[Nemo Action]\nName={MENU_LABEL}\nComment=Search this folder with Wedjat\nExec={exe} %F\nIcon-Name=wedjat\nSelection=any\nExtensions=dir;\n"
                ),
                false,
            ),
            Entry {
                place: files_script(),
                contents: format!(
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
                    shell_word(program)
                )
                .into_bytes(),
                executable: true,
            },
        ];
        for size in [16, 24, 32, 48, 64, 128, 256] {
            let pixels = crate::icon::tile(crate::icon::Tile::Night, size);
            all.push(Entry {
                place: PathBuf::from(format!("icons/hicolor/{size}x{size}/apps/wedjat.png")),
                contents: crate::icon::png(&pixels, size)?,
                executable: false,
            });
        }
        Ok(all)
    }

    pub fn install() -> Result<String, String> {
        for e in entries(&exe()?.display().to_string())? {
            write(&data_home(), &e)?;
        }
        refresh();
        Ok("Added “Search with Wedjat” to the folder menus of Files (Scripts), Dolphin and Nemo, and file types for saved searches.".into())
    }

    /// Writes the same files for a package that installs Wedjat for all users; `share` is the
    /// package's `/usr/share`.
    pub fn write_package(share: &Path) -> Result<(), String> {
        entries("wedjat")?
            .iter()
            .filter(|e| e.place != files_script())
            .try_for_each(|e| write(share, e))
    }

    pub fn uninstall() -> Result<String, String> {
        for e in entries("wedjat")? {
            let _ = std::fs::remove_file(data_home().join(e.place));
        }
        refresh();
        Ok("Removed Wedjat from the file manager menus and file types.".into())
    }

    pub fn installed() -> bool {
        data_home().join("applications/wedjat.desktop").exists()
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

/// Writes the files that a Linux package installs besides the programs.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn write_package(share: &std::path::Path) -> Result<(), String> {
    imp::write_package(share)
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
