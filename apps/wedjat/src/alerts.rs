// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Alerts: a sound and a desktop notification when a search finishes, and a sound when the
//! first result arrives.

#[cfg(not(windows))]
use std::process::{Command, Stdio};

/// Which event a sound is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Found,
    Finished,
}

/// Plays the sound for an event: the chosen sound file, or the system's own sound.
pub fn play(event: Event, custom: &str) {
    let custom = custom.trim().to_string();
    std::thread::spawn(move || {
        if !custom.is_empty() {
            play_file(&custom);
        } else {
            play_default(event);
        }
    });
}

#[cfg(not(windows))]
fn quiet(cmd: &mut Command) -> bool {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(windows)]
fn play_file(path: &str) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_FILENAME, SND_SYNC};
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
    #[allow(unsafe_code)]
    unsafe {
        PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), SND_FILENAME | SND_SYNC);
    }
}

#[cfg(windows)]
fn play_default(event: Event) {
    use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_OK};
    let kind = match event {
        Event::Found => MB_OK,
        Event::Finished => MB_ICONASTERISK,
    };
    // SAFETY: MessageBeep takes a plain flag value and has no pointer arguments.
    #[allow(unsafe_code)]
    unsafe {
        MessageBeep(kind);
    }
}

#[cfg(target_os = "macos")]
fn play_file(path: &str) {
    quiet(Command::new("afplay").arg(path));
}

#[cfg(target_os = "macos")]
fn play_default(event: Event) {
    let sound = match event {
        Event::Found => "/System/Library/Sounds/Tink.aiff",
        Event::Finished => "/System/Library/Sounds/Glass.aiff",
    };
    quiet(Command::new("afplay").arg(sound));
}

#[cfg(not(any(windows, target_os = "macos")))]
fn play_file(path: &str) {
    if !quiet(Command::new("paplay").arg(path)) {
        quiet(Command::new("aplay").arg("-q").arg(path));
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn play_default(event: Event) {
    let (id, file) = match event {
        Event::Found => (
            "message",
            "/usr/share/sounds/freedesktop/stereo/message.oga",
        ),
        Event::Finished => (
            "complete",
            "/usr/share/sounds/freedesktop/stereo/complete.oga",
        ),
    };
    if !quiet(Command::new("canberra-gtk-play").arg("-i").arg(id)) {
        quiet(Command::new("paplay").arg(file));
    }
}

/// Shows a desktop notification (in the background; failures are ignored).
pub fn notify(title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        let mut n = notify_rust::Notification::new();
        n.summary(&title).body(&body).appname("Wedjat");
        // Known once the menu entries are added (see `shell`).
        #[cfg(not(any(windows, target_os = "macos")))]
        n.icon("wedjat");
        // Without a name known to Windows, it would name another program as the sender.
        #[cfg(windows)]
        if crate::shell::register_sender().is_ok() {
            n.app_id(crate::shell::SENDER);
        }
        let _ = n.show();
    });
}
