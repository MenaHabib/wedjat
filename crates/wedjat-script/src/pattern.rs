// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.
//! Lua's string patterns (`find`, `match`, `gmatch`, `gsub`), as described in the Lua 5.4
//! manual, but with a time limit: Lua's own functions can't be interrupted, and some patterns
//! take practically forever.

use mlua::{Error, Function, Lua, LuaString, MultiValue, Result, Table, Value};
use std::cell::Cell;
use std::rc::Rc;

/// Most captures in a pattern.
const MAX_CAPTURES: usize = 32;
/// Most nested parts of a match.
const MAX_DEPTH: u32 = 200;

/// Is asked now and then during long matches; an error stops them.
pub type Ticker = Rc<dyn Fn() -> Result<()>>;

#[derive(Clone, Copy)]
enum Capture {
    Open(usize),
    Position(usize),
    Text(usize, usize),
}

struct Matcher<'a> {
    src: &'a [u8],
    pat: &'a [u8],
    captures: Vec<Capture>,
    depth: u32,
    steps: Cell<u32>,
    tick: &'a Ticker,
}

fn malformed(what: &str) -> Error {
    Error::runtime(format!("malformed pattern ({what})"))
}

fn in_class(c: u8, class: u8) -> bool {
    let found = match class.to_ascii_lowercase() {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c.is_ascii_control(),
        b'd' => c.is_ascii_digit(),
        b'g' => c.is_ascii_graphic(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => c.is_ascii_whitespace() || c == 0x0b,
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        _ => return class == c,
    };
    found != class.is_ascii_uppercase()
}

impl Matcher<'_> {
    fn step(&self) -> Result<()> {
        let n = self.steps.get().wrapping_add(1);
        self.steps.set(n);
        if n.is_multiple_of(1 << 14) {
            (self.tick)()?;
        }
        Ok(())
    }

    /// The end of the single-character class that starts at `p`.
    fn class_end(&self, mut p: usize) -> Result<usize> {
        let first = self.pat[p];
        p += 1;
        match first {
            b'%' => {
                if p >= self.pat.len() {
                    return Err(malformed("ends with '%'"));
                }
                Ok(p + 1)
            }
            b'[' => {
                if self.pat.get(p) == Some(&b'^') {
                    p += 1;
                }
                // A ']' in the first place stands for itself.
                loop {
                    let Some(&c) = self.pat.get(p) else {
                        return Err(malformed("missing ']'"));
                    };
                    p += if c == b'%' { 2 } else { 1 };
                    if self.pat.get(p) == Some(&b']') {
                        return Ok(p + 1);
                    }
                }
            }
            _ => Ok(p),
        }
    }

    /// Whether `c` is in the set `[…]` between `p` and `end` (just after the `]`).
    fn in_set(&self, c: u8, mut p: usize, end: usize) -> bool {
        let last = end - 1;
        p += 1;
        let mut found = true;
        if self.pat[p] == b'^' {
            found = false;
            p += 1;
        }
        while p < last {
            if self.pat[p] == b'%' && p + 1 < last {
                if in_class(c, self.pat[p + 1]) {
                    return found;
                }
                p += 2;
            } else if p + 2 < last && self.pat[p + 1] == b'-' {
                if (self.pat[p]..=self.pat[p + 2]).contains(&c) {
                    return found;
                }
                p += 3;
            } else {
                if self.pat[p] == c {
                    return found;
                }
                p += 1;
            }
        }
        !found
    }

    fn single(&self, s: usize, p: usize, end: usize) -> bool {
        let Some(&c) = self.src.get(s) else {
            return false;
        };
        match self.pat[p] {
            b'.' => true,
            b'%' => in_class(c, self.pat[p + 1]),
            b'[' => self.in_set(c, p, end),
            x => x == c,
        }
    }

    fn run(&mut self, s: usize, p: usize) -> Result<Option<usize>> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::runtime("pattern too complex"));
        }
        let r = self.run_from(s, p);
        self.depth -= 1;
        r
    }

    /// The end of the match of the pattern from `p` at `s`.
    fn run_from(&mut self, mut s: usize, mut p: usize) -> Result<Option<usize>> {
        loop {
            self.step()?;
            let Some(&c) = self.pat.get(p) else {
                return Ok(Some(s));
            };
            match c {
                b'(' => {
                    let (capture, next) = if self.pat.get(p + 1) == Some(&b')') {
                        (Capture::Position(s), p + 2)
                    } else {
                        (Capture::Open(s), p + 1)
                    };
                    if self.captures.len() >= MAX_CAPTURES {
                        return Err(Error::runtime("too many captures"));
                    }
                    self.captures.push(capture);
                    let end = self.run(s, next)?;
                    if end.is_none() {
                        self.captures.pop();
                    }
                    return Ok(end);
                }
                b')' => {
                    let Some(i) = self
                        .captures
                        .iter()
                        .rposition(|c| matches!(c, Capture::Open(_)))
                    else {
                        return Err(Error::runtime("invalid pattern capture"));
                    };
                    let open = self.captures[i];
                    if let Capture::Open(start) = open {
                        self.captures[i] = Capture::Text(start, s);
                    }
                    let end = self.run(s, p + 1)?;
                    if end.is_none() {
                        self.captures[i] = open;
                    }
                    return Ok(end);
                }
                b'$' if p + 1 == self.pat.len() => {
                    return Ok((s == self.src.len()).then_some(s));
                }
                b'%' => match self.pat.get(p + 1) {
                    Some(b'b') => {
                        let Some(next) = self.balanced(s, p + 2)? else {
                            return Ok(None);
                        };
                        s = next;
                        p += 4;
                        continue;
                    }
                    Some(b'f') => {
                        p += 2;
                        if self.pat.get(p) != Some(&b'[') {
                            return Err(malformed("missing '[' after '%f'"));
                        }
                        let end = self.class_end(p)?;
                        let before = if s == 0 { 0 } else { self.src[s - 1] };
                        let after = self.src.get(s).copied().unwrap_or(0);
                        if self.in_set(before, p, end) || !self.in_set(after, p, end) {
                            return Ok(None);
                        }
                        p = end;
                        continue;
                    }
                    Some(d @ b'0'..=b'9') => {
                        let (from, to) = self.earlier(*d)?;
                        let text = &self.src[from..to];
                        if !self.src[s..].starts_with(text) {
                            return Ok(None);
                        }
                        s += text.len();
                        p += 2;
                        continue;
                    }
                    _ => {}
                },
                _ => {}
            }
            let end = self.class_end(p)?;
            match self.pat.get(end) {
                Some(b'?') => {
                    if self.single(s, p, end)
                        && let Some(e) = self.run(s + 1, end + 1)?
                    {
                        return Ok(Some(e));
                    }
                    p = end + 1;
                }
                Some(b'+') => {
                    return if self.single(s, p, end) {
                        self.longest(s + 1, p, end)
                    } else {
                        Ok(None)
                    };
                }
                Some(b'*') => return self.longest(s, p, end),
                Some(b'-') => loop {
                    if let Some(e) = self.run(s, end + 1)? {
                        return Ok(Some(e));
                    }
                    if !self.single(s, p, end) {
                        return Ok(None);
                    }
                    s += 1;
                },
                _ => {
                    if !self.single(s, p, end) {
                        return Ok(None);
                    }
                    s += 1;
                    p = end;
                }
            }
        }
    }

    fn longest(&mut self, s: usize, p: usize, end: usize) -> Result<Option<usize>> {
        let mut n = 0;
        while self.single(s + n, p, end) {
            self.step()?;
            n += 1;
        }
        loop {
            if let Some(e) = self.run(s + n, end + 1)? {
                return Ok(Some(e));
            }
            if n == 0 {
                return Ok(None);
            }
            n -= 1;
        }
    }

    /// `%bxy` with the two characters at `p`.
    fn balanced(&self, s: usize, p: usize) -> Result<Option<usize>> {
        let (Some(&open), Some(&close)) = (self.pat.get(p), self.pat.get(p + 1)) else {
            return Err(malformed("missing arguments to '%b'"));
        };
        if self.src.get(s) != Some(&open) {
            return Ok(None);
        }
        let mut depth = 1usize;
        for (i, &c) in self.src.iter().enumerate().skip(s + 1) {
            self.step()?;
            if c == close {
                depth -= 1;
                if depth == 0 {
                    return Ok(Some(i + 1));
                }
            } else if c == open {
                depth += 1;
            }
        }
        Ok(None)
    }

    /// The text of the capture that `%1` … `%9` refers to.
    fn earlier(&self, digit: u8) -> Result<(usize, usize)> {
        match usize::from(digit - b'0')
            .checked_sub(1)
            .and_then(|i| self.captures.get(i))
        {
            Some(&Capture::Text(from, to)) => Ok((from, to)),
            _ => Err(Error::runtime(format!(
                "invalid capture index %{}",
                char::from(digit)
            ))),
        }
    }

    fn value(&self, lua: &Lua, c: Capture) -> Result<Value> {
        match c {
            Capture::Open(_) => Err(Error::runtime("unfinished capture")),
            Capture::Position(s) => Ok(Value::Integer(s as i64 + 1)),
            Capture::Text(from, to) => Ok(Value::String(lua.create_string(&self.src[from..to])?)),
        }
    }

    /// The captures of a match, or the whole match when there are none.
    fn values(&self, lua: &Lua, from: usize, to: usize) -> Result<Vec<Value>> {
        if self.captures.is_empty() {
            return Ok(vec![self.value(lua, Capture::Text(from, to))?]);
        }
        self.captures.iter().map(|&c| self.value(lua, c)).collect()
    }
}

/// The first match at or after `init`: its start, its end and the matcher with its captures.
/// `last_end` is where the previous match ended, for repeated matching.
fn search<'a>(
    src: &'a [u8],
    pattern: &'a [u8],
    init: usize,
    last_end: Option<usize>,
    anchors: bool,
    tick: &'a Ticker,
) -> Result<Option<(usize, usize, Matcher<'a>)>> {
    let (anchored, pat) = match pattern.strip_prefix(b"^") {
        Some(rest) if anchors => (true, rest),
        _ => (false, pattern),
    };
    let mut m = Matcher {
        src,
        pat,
        captures: Vec::new(),
        depth: 0,
        steps: Cell::new(0),
        tick,
    };
    for s in init..=src.len() {
        m.captures.clear();
        m.depth = 0;
        if let Some(e) = m.run(s, 0)?
            && last_end != Some(e)
        {
            return Ok(Some((s, e, m)));
        }
        if anchored {
            break;
        }
    }
    Ok(None)
}

/// A Lua start position (1-based, negative from the end) as an offset.
fn start_at(init: Option<i64>, len: usize) -> usize {
    match init.unwrap_or(1) {
        0 | 1 => 0,
        n if n > 0 => usize::try_from(n - 1).unwrap_or(usize::MAX),
        n => len.saturating_sub(usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX)),
    }
}

fn replacement(
    lua: &Lua,
    with: &Value,
    m: &Matcher<'_>,
    from: usize,
    to: usize,
    out: &mut Vec<u8>,
) -> Result<()> {
    let value = match with {
        Value::Function(f) => f.call::<Value>(MultiValue::from_iter(m.values(lua, from, to)?))?,
        Value::Table(t) => t.raw_get::<Value>(m.values(lua, from, to)?.swap_remove(0))?,
        other => {
            let Some(text) = lua.coerce_string(other.clone())? else {
                return Err(Error::runtime("string/function/table expected"));
            };
            let text = text.as_bytes();
            let mut bytes = text.iter().copied();
            while let Some(c) = bytes.next() {
                if c != b'%' {
                    out.push(c);
                    continue;
                }
                match bytes.next() {
                    Some(b'%') => out.push(b'%'),
                    Some(b'0') => out.extend_from_slice(&m.src[from..to]),
                    Some(d @ b'1'..=b'9') => {
                        let i = usize::from(d - b'1');
                        let v = m.values(lua, from, to)?.into_iter().nth(i).ok_or_else(|| {
                            Error::runtime("invalid capture index in replacement string")
                        })?;
                        if let Some(s) = lua.coerce_string(v)? {
                            out.extend_from_slice(&s.as_bytes());
                        }
                    }
                    _ => {
                        return Err(Error::runtime("invalid use of '%' in replacement string"));
                    }
                }
            }
            return Ok(());
        }
    };
    match value {
        // Keeps the original text.
        Value::Nil | Value::Boolean(false) => out.extend_from_slice(&m.src[from..to]),
        v => match lua.coerce_string(v)? {
            Some(s) => out.extend_from_slice(&s.as_bytes()),
            None => return Err(Error::runtime("invalid replacement value")),
        },
    }
    Ok(())
}

/// Puts the time-limited functions in the `string` library. `max_bytes` limits texts that are
/// put together outside Lua's own memory limit.
pub fn install(lua: &Lua, tick: &Ticker, max_bytes: usize) -> Result<()> {
    let string: Table = lua.globals().get("string")?;

    let t = tick.clone();
    string.set(
        "find",
        lua.create_function(
            move |lua, (s, p, init, plain): (LuaString, LuaString, Option<i64>, Option<bool>)| {
                let (s, p) = (s.as_bytes(), p.as_bytes());
                let init = start_at(init, s.len());
                if init > s.len() {
                    return Ok(MultiValue::from_iter([Value::Nil]));
                }
                let special = b"^$*+?.([%-";
                if plain == Some(true) || !p.iter().any(|c| special.contains(c)) {
                    return Ok(match memchr::memmem::find(&s[init..], &p) {
                        Some(i) => MultiValue::from_iter([
                            Value::Integer((init + i) as i64 + 1),
                            Value::Integer((init + i + p.len()) as i64),
                        ]),
                        None => MultiValue::from_iter([Value::Nil]),
                    });
                }
                Ok(match search(&s, &p, init, None, true, &t)? {
                    Some((from, to, m)) => {
                        let mut out =
                            vec![Value::Integer(from as i64 + 1), Value::Integer(to as i64)];
                        if !m.captures.is_empty() {
                            out.extend(m.values(lua, from, to)?);
                        }
                        MultiValue::from_iter(out)
                    }
                    None => MultiValue::from_iter([Value::Nil]),
                })
            },
        )?,
    )?;

    let t = tick.clone();
    string.set(
        "match",
        lua.create_function(
            move |lua, (s, p, init): (LuaString, LuaString, Option<i64>)| {
                let (s, p) = (s.as_bytes(), p.as_bytes());
                let init = start_at(init, s.len());
                if init > s.len() {
                    return Ok(MultiValue::from_iter([Value::Nil]));
                }
                Ok(match search(&s, &p, init, None, true, &t)? {
                    Some((from, to, m)) => MultiValue::from_iter(m.values(lua, from, to)?),
                    None => MultiValue::from_iter([Value::Nil]),
                })
            },
        )?,
    )?;

    let t = tick.clone();
    string.set(
        "gmatch",
        lua.create_function(
            move |lua, (s, p, init): (LuaString, LuaString, Option<i64>)| -> Result<Function> {
                let next = Cell::new(start_at(init, s.as_bytes().len()));
                let last_end = Cell::new(None);
                let t = t.clone();
                lua.create_function(move |lua, _: MultiValue| {
                    let (s, p) = (s.as_bytes(), p.as_bytes());
                    if next.get() > s.len() {
                        return Ok(MultiValue::from_iter([Value::Nil]));
                    }
                    Ok(
                        match search(&s, &p, next.get(), last_end.get(), false, &t)? {
                            Some((from, to, m)) => {
                                next.set(to);
                                last_end.set(Some(to));
                                MultiValue::from_iter(m.values(lua, from, to)?)
                            }
                            None => {
                                next.set(usize::MAX);
                                MultiValue::from_iter([Value::Nil])
                            }
                        },
                    )
                })
            },
        )?,
    )?;

    let t = tick.clone();
    string.set(
        "gsub",
        lua.create_function(
            move |lua, (s, p, with, max): (LuaString, LuaString, Value, Option<i64>)| {
                let (s, p) = (s.as_bytes(), p.as_bytes());
                let max = max.unwrap_or(i64::MAX);
                let anchored = p.first() == Some(&b'^');
                let mut out = Vec::new();
                let (mut pos, mut last_end, mut count) = (0, None, 0);
                while count < max && pos <= s.len() {
                    t()?;
                    let Some((from, to, m)) = search(&s, &p, pos, last_end, true, &t)? else {
                        break;
                    };
                    out.extend_from_slice(&s[pos..from]);
                    replacement(lua, &with, &m, from, to, &mut out)?;
                    if out.len() > max_bytes {
                        return Err(Error::runtime("not enough memory"));
                    }
                    count += 1;
                    pos = to;
                    last_end = Some(to);
                    if anchored {
                        break;
                    }
                }
                out.extend_from_slice(&s[pos.min(s.len())..]);
                Ok((lua.create_string(&out)?, count))
            },
        )?,
    )?;

    // Repeating nothing very often would take as long as repeating something.
    let rep: Function = string.get("rep")?;
    string.set(
        "rep",
        lua.create_function(
            move |_, (s, n, sep): (LuaString, i64, Option<LuaString>)| -> Result<LuaString> {
                let empty =
                    s.as_bytes().is_empty() && sep.as_ref().is_none_or(|x| x.as_bytes().is_empty());
                if empty {
                    return Ok(s);
                }
                rep.call((s, n, sep))
            },
        )?,
    )?;
    Ok(())
}
