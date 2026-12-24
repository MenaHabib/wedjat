// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! C API. Searches are described with the same options as `wedjat-cli`, passed as a JSON
//! array of strings, and results come back as JSON text. See `bindings/c/wedjat.h`.
//!
//! Strings returned by these functions belong to the caller and must be released with
//! `wedjat_string_free`. Handles must be released with `wedjat_search_free`.
//!
//! A search handle may be used from several threads at once, except that nothing may use it
//! during or after `wedjat_search_free`.
#![allow(unsafe_code)]

use serde_json::{Value, json};
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use wedjat_core::{FileHit, Message, MessageLevel, Search, SearchEvent, Stats};

/// A running search.
pub struct WedjatSearch {
    search: Search,
    done: AtomicBool,
}

/// Runs `f`, turning a crash into an error: a panic must not reach the calling program.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err("internal error in Wedjat".into()))
}

fn to_c(s: String) -> *mut c_char {
    CString::new(s.replace('\0', " ")).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// `p` must be null or a valid NUL-terminated string.
unsafe fn from_c(p: *const c_char) -> Result<String, String> {
    if p.is_null() {
        return Err("a required text argument is missing".into());
    }
    // SAFETY: the caller guarantees `p` is a valid NUL-terminated string.
    let s = unsafe { CStr::from_ptr(p) };
    s.to_str()
        .map(str::to_string)
        .map_err(|_| "text arguments must be UTF-8".into())
}

/// # Safety
/// `error` must be null or point to writable storage for one pointer.
unsafe fn set_error(error: *mut *mut c_char, message: String) {
    if !error.is_null() {
        // SAFETY: the caller guarantees `error` points to writable storage.
        unsafe { *error = to_c(message) };
    }
}

fn time(t: Option<std::time::SystemTime>) -> Value {
    t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(Value::Null, |d| json!(d.as_secs_f64()))
}

pub(crate) fn hit_json(h: &FileHit) -> Value {
    json!({
        "path": h.path.to_string_lossy(),
        "name": h.name,
        "folder": h.folder.to_string_lossy(),
        "is_folder": h.is_dir,
        "size": h.size,
        "modified": time(h.modified),
        "created": time(h.created),
        "accessed": time(h.accessed),
        "hits": h.hit_count,
        "matching_lines": h.matched_lines,
        "lines": h.lines.iter().map(|l| json!({
            "number": l.number,
            "place": h.place(l),
            "text": l.text,
            "spans": l.spans.iter().map(|(s, e)| json!([s, e])).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "container": h.source.as_ref().map(|s| s.container.to_string_lossy().into_owned()),
    })
}

fn message_json(m: &Message) -> Value {
    json!({
        "level": match m.level {
            MessageLevel::Info => "info",
            MessageLevel::Warning => "warning",
            MessageLevel::Error => "error",
        },
        "path": m.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
        "text": m.text,
    })
}

fn stats_json(s: &Stats) -> Value {
    json!({
        "found": s.found_files,
        "found_bytes": s.found_bytes,
        "hits": s.hits,
        "searched": s.searched_files,
        "checked": s.checked_files,
        "errors": s.errors,
        "seconds": s.elapsed.as_secs_f64(),
        "cancelled": s.cancelled,
    })
}

fn event_json(e: &SearchEvent) -> Value {
    match e {
        SearchEvent::Found(h) => json!({ "type": "found", "item": hit_json(h) }),
        SearchEvent::Message(m) => json!({ "type": "message", "message": message_json(m) }),
        SearchEvent::Finished(s) => json!({ "type": "finished", "stats": stats_json(s) }),
    }
}

/// Starts a search from `wedjat-cli` options (a JSON array of strings).
pub fn start(args_json: &str) -> Result<Search, String> {
    let args: Vec<String> = serde_json::from_str(args_json)
        .map_err(|e| format!("the options must be a JSON array of strings: {e}"))?;
    match wedjat_cli::args::parse(&args)? {
        wedjat_cli::args::Action::Search(cli) => {
            let cli = *cli;
            wedjat_cli::start(
                cli.criteria,
                cli.options,
                cli.index.as_deref(),
                cli.index_check_all,
            )
        }
        _ => Err("the options do not describe a search".into()),
    }
}

/// The library version, e.g. `"0.1.0"`. The string is static: do not free it.
#[unsafe(no_mangle)]
pub extern "C" fn wedjat_version() -> *const c_char {
    static VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");
    VERSION.as_ptr().cast()
}

/// Starts a search. `args_json` is a JSON array of `wedjat-cli` options, e.g.
/// `["--text", "invoice AND paid", "C:\\Docs"]`. Returns a handle, or null with `*error` set.
///
/// # Safety
/// `args_json` must be a valid NUL-terminated UTF-8 string; `error` must be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wedjat_search_start(
    args_json: *const c_char,
    error: *mut *mut c_char,
) -> *mut WedjatSearch {
    // SAFETY: forwarded from the caller's guarantees.
    let result = guarded(|| unsafe { from_c(args_json) }.and_then(|a| start(&a)));
    match result {
        Ok(search) => Box::into_raw(Box::new(WedjatSearch {
            search,
            done: AtomicBool::new(false),
        })),
        Err(e) => {
            // SAFETY: forwarded from the caller's guarantees.
            unsafe { set_error(error, e) };
            std::ptr::null_mut()
        }
    }
}

/// Waits up to `timeout_ms` for the next event and returns it as JSON:
/// `{"type":"found","item":{...}}`, `{"type":"message","message":{...}}` or
/// `{"type":"finished","stats":{...}}` (always last). Returns null on timeout or after the
/// finished event.
///
/// # Safety
/// `search` must be a handle from `wedjat_search_start` that has not been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wedjat_search_next(
    search: *mut WedjatSearch,
    timeout_ms: u32,
) -> *mut c_char {
    // SAFETY: the caller guarantees a live handle.
    let Some(s) = (unsafe { search.as_ref() }) else {
        return std::ptr::null_mut();
    };
    guarded(|| {
        if s.done.load(Ordering::Acquire) {
            return Ok(std::ptr::null_mut());
        }
        let wait = Duration::from_millis(u64::from(timeout_ms));
        let event = match s.search.events().recv_timeout(wait) {
            Ok(event) => event,
            Err(e) if e.is_timeout() => return Ok(std::ptr::null_mut()),
            // The search ended without saying so.
            Err(_) => SearchEvent::Finished(s.search.stats()),
        };
        if matches!(event, SearchEvent::Finished(_)) && s.done.swap(true, Ordering::AcqRel) {
            return Ok(std::ptr::null_mut());
        }
        Ok(to_c(event_json(&event).to_string()))
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Asks a search to stop; a finished event still follows.
///
/// # Safety
/// `search` must be a handle from `wedjat_search_start` that has not been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wedjat_search_cancel(search: *mut WedjatSearch) {
    // SAFETY: the caller guarantees a live handle.
    if let Some(s) = unsafe { search.as_ref() } {
        s.search.cancel();
    }
}

/// Stops (if needed) and releases a search. Waits until its threads have ended, so the
/// library may be unloaded afterwards.
///
/// # Safety
/// `search` must be null or a handle from `wedjat_search_start`, not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wedjat_search_free(search: *mut WedjatSearch) {
    if !search.is_null() {
        // SAFETY: the caller hands back ownership of a handle we created with Box::into_raw.
        let s = unsafe { Box::from_raw(search) };
        let _ = guarded(|| {
            s.search.stop_and_wait();
            Ok(())
        });
    }
}

/// Runs a search to the end and returns
/// `{"items":[...],"messages":[...],"stats":{...}}`, or null with `*error` set.
///
/// # Safety
/// As for `wedjat_search_start`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wedjat_search_run(
    args_json: *const c_char,
    error: *mut *mut c_char,
) -> *mut c_char {
    // SAFETY: forwarded from the caller's guarantees.
    let result = guarded(|| {
        // SAFETY: forwarded from the caller's guarantees.
        let search = unsafe { from_c(args_json) }.and_then(|a| start(&a))?;
        let (mut items, mut messages) = (Vec::new(), Vec::new());
        let mut stats = None;
        for event in search.events().iter() {
            match event {
                SearchEvent::Found(h) => items.push(hit_json(&h)),
                SearchEvent::Message(m) => messages.push(message_json(&m)),
                SearchEvent::Finished(s) => {
                    stats = Some(s);
                    break;
                }
            }
        }
        let stats = stats_json(&stats.unwrap_or_else(|| search.stats()));
        search.stop_and_wait();
        Ok(json!({ "items": items, "messages": messages, "stats": stats }).to_string())
    });
    match result {
        Ok(text) => to_c(text),
        Err(e) => {
            // SAFETY: forwarded from the caller's guarantees.
            unsafe { set_error(error, e) };
            std::ptr::null_mut()
        }
    }
}

/// Releases a string returned by this library.
///
/// # Safety
/// `s` must be null or a string returned by this library, not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wedjat_string_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: the caller hands back ownership of a string we created with CString::into_raw.
        drop(unsafe { CString::from_raw(s) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_and_free() {
        let dir = std::env::temp_dir().join(format!("wedjat-ffi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "needle here").unwrap();
        let args =
            CString::new(json!(["--text", "needle", dir.to_string_lossy()]).to_string()).unwrap();
        let mut err = std::ptr::null_mut();
        // SAFETY: valid strings and storage.
        let out = unsafe { wedjat_search_run(args.as_ptr(), &mut err) };
        assert!(!out.is_null());
        // SAFETY: returned by the library.
        let text = unsafe { CStr::from_ptr(out) }.to_str().unwrap().to_string();
        unsafe { wedjat_string_free(out) };
        assert!(text.contains("a.txt"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
