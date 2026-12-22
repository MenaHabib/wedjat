// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Lower priority for searches, so that they don't slow down other work.

/// Lowers the priority of the thread that calls this (once; it stays so until the thread ends).
/// On systems other than Windows and Linux nothing changes.
pub fn lower() {
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if !DONE.with(|d| d.replace(true)) {
        lower_now();
    }
}

#[cfg(target_os = "linux")]
fn lower_now() {
    // On Linux this is about the calling thread, and threads it starts.
    let _ = rustix::process::setpriority_process(None, 10);
}

#[cfg(windows)]
fn lower_now() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
    };
    // SAFETY: the handle stands for the calling thread and needs no closing.
    #[allow(unsafe_code)]
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn lower_now() {}
