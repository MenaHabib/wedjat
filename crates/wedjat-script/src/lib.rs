// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Lua script filters. A script may define either or both of:
//!
//! ```lua
//! function file_filter(path, name, param)   -- return true to keep the file
//! function line_filter(number, text, param) -- return true to keep a matching line
//! ```
//!
//! `param` is the text given with the script. Scripts run in a sandbox: only the `string`,
//! `table`, `math` and `utf8` libraries are available (no files, programs or network), memory
//! is limited, and a call that runs too long is stopped.

use mlua::{Function, HookTriggers, Lua, LuaOptions, StdLib, VmState};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Longest a single filter call may run.
const CALL_LIMIT: Duration = Duration::from_secs(2);
/// Memory a script may use.
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;

/// An example script, shown in the app.
pub const EXAMPLE: &str = r##"-- Keep files whose name contains the parameter, and skip build folders.
function file_filter(path, name, param)
  if string.find(path, "/target/", 1, true) or string.find(path, "\\target\\", 1, true) then
    return false
  end
  return param == "" or string.find(string.lower(name), string.lower(param), 1, true) ~= nil
end

-- Keep matching lines that are not comments.
function line_filter(number, text, param)
  local trimmed = string.match(text, "^%s*(.-)$")
  return string.sub(trimmed, 1, 2) ~= "//" and string.sub(trimmed, 1, 1) ~= "#"
end
"##;

/// A compiled script.
pub struct Script {
    lua: Lua,
    file: Option<Function>,
    line: Option<Function>,
    param: String,
    /// When the current call started, in milliseconds since `epoch` (0 = no call running).
    started: Arc<AtomicU64>,
    epoch: Instant,
}

impl Script {
    /// Compiles a script. Fails when it does not parse or defines neither filter.
    pub fn compile(code: &str, param: &str) -> Result<Script, String> {
        let lua = Lua::new_with(
            StdLib::STRING | StdLib::TABLE | StdLib::MATH | StdLib::UTF8,
            LuaOptions::default(),
        )
        .map_err(|e| e.to_string())?;
        let _ = lua.set_memory_limit(MEMORY_LIMIT);
        let started = Arc::new(AtomicU64::new(0));
        let epoch = Instant::now();
        let watch = started.clone();
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(10_000),
            move |_, _| {
                let s = watch.load(Ordering::Relaxed);
                if s != 0 {
                    let now = epoch.elapsed().as_millis() as u64;
                    if now.saturating_sub(s) > CALL_LIMIT.as_millis() as u64 {
                        return Err(mlua::Error::runtime(
                            "the script took too long and was stopped",
                        ));
                    }
                }
                Ok(VmState::Continue)
            },
        )
        .map_err(|e| e.to_string())?;
        // Loading also runs the top level, which counts as a call.
        started.store(epoch.elapsed().as_millis() as u64 + 1, Ordering::Relaxed);
        let loaded = lua.load(code).set_name("script").exec();
        started.store(0, Ordering::Relaxed);
        loaded.map_err(|e| clean(&e))?;
        let get = |name: &str| lua.globals().get::<Option<Function>>(name).ok().flatten();
        let file = get("file_filter");
        let line = get("line_filter");
        if file.is_none() && line.is_none() {
            return Err("the script defines neither file_filter nor line_filter".into());
        }
        Ok(Script {
            lua,
            file,
            line,
            param: param.to_string(),
            started,
            epoch,
        })
    }

    pub fn has_file_filter(&self) -> bool {
        self.file.is_some()
    }

    pub fn has_line_filter(&self) -> bool {
        self.line.is_some()
    }

    fn timed<T>(&self, f: impl FnOnce() -> mlua::Result<T>) -> Result<T, String> {
        self.started.store(
            self.epoch.elapsed().as_millis() as u64 + 1,
            Ordering::Relaxed,
        );
        let r = f();
        self.started.store(0, Ordering::Relaxed);
        r.map_err(|e| clean(&e))
    }

    /// Whether to keep a file (true when the script has no file filter).
    pub fn accepts_file(&self, path: &str, name: &str) -> Result<bool, String> {
        let Some(f) = &self.file else { return Ok(true) };
        self.timed(|| f.call::<Option<bool>>((path, name, self.param.as_str())))
            .map(|v| v.unwrap_or(false))
    }

    /// Whether to keep a matching line (true when the script has no line filter).
    pub fn accepts_line(&self, number: u64, text: &str) -> Result<bool, String> {
        let Some(f) = &self.line else { return Ok(true) };
        self.timed(|| f.call::<Option<bool>>((number, text, self.param.as_str())))
            .map(|v| v.unwrap_or(false))
    }

    /// Memory the script is using, in bytes.
    pub fn memory_used(&self) -> usize {
        self.lua.used_memory()
    }
}

/// A shorter error message, without Lua's stack trace.
fn clean(e: &mlua::Error) -> String {
    let s = e.to_string();
    s.lines().next().unwrap_or(&s).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_sandbox() {
        let s = Script::compile(EXAMPLE, "main").unwrap();
        assert!(s.accepts_file("/p/src/main.rs", "main.rs").unwrap());
        assert!(!s.accepts_file("/p/target/main.rs", "main.rs").unwrap());
        assert!(!s.accepts_line(3, "   // TODO").unwrap());
        assert!(s.accepts_line(4, "let x = 1; // TODO").unwrap());
        assert!(
            Script::compile("x = 1", "")
                .err()
                .unwrap_or_default()
                .contains("neither")
        );
        assert!(
            Script::compile("function file_filter() return io.open('x') end", "")
                .unwrap()
                .accepts_file("a", "b")
                .is_err()
        );
        let slow = Script::compile("function line_filter() while true do end end", "").unwrap();
        assert!(slow.accepts_line(1, "x").unwrap_err().contains("too long"));
    }
}
