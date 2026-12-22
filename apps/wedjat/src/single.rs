// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Single-window mode: a second launch hands its search to the running window and exits.
//!
//! The running window listens on a local port (127.0.0.1 only) and writes the port and a
//! random token to a file in the settings folder that only this user can read; a new launch
//! sends its arguments with the token.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const MARKER: &str = "single-window";
const INSTANCE_FILE: &str = "instance.json";

/// Whether single-window mode is on (kept in a small file so it is known before the window
/// opens).
pub fn enabled() -> bool {
    wedjat_core::paths::config_dir().join(MARKER).exists()
}

pub fn set_enabled(on: bool) {
    let dir = wedjat_core::paths::config_dir();
    let marker = dir.join(MARKER);
    if on {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(marker, b"");
    } else {
        let _ = std::fs::remove_file(marker);
    }
}

#[derive(Serialize, Deserialize)]
struct Instance {
    port: u16,
    token: String,
}

#[derive(Serialize, Deserialize)]
struct Request {
    token: String,
    args: Vec<String>,
    cwd: PathBuf,
}

/// Arguments (and the folder they were given in) from another launch.
pub struct Launch {
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

/// 32 random bytes from the operating system.
fn random_token() -> Option<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compares without telling, by the time it takes, how much was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// Sends the arguments to a running window. Returns true when it accepted them.
pub fn hand_off(args: &[String]) -> bool {
    let file = wedjat_core::paths::config_dir().join(INSTANCE_FILE);
    let Some(inst) = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| serde_json::from_str::<Instance>(&t).ok())
    else {
        return false;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], inst.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let req = Request {
        token: inst.token,
        args: args.to_vec(),
        cwd: std::env::current_dir().unwrap_or_default(),
    };
    let Ok(mut line) = serde_json::to_string(&req) else {
        return false;
    };
    line.push('\n');
    if stream.write_all(line.as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

/// Listens for other launches. The instance file is removed when the listener is dropped.
pub struct Listener {
    pub launches: Receiver<Launch>,
    file: PathBuf,
    token: String,
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Only remove the file if it is still ours.
        if std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|t| serde_json::from_str::<Instance>(&t).ok())
            .is_some_and(|i| i.token == self.token)
        {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

fn write_private(path: &PathBuf, text: &str) -> std::io::Result<()> {
    // A new file: an existing one would keep its permissions.
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)?.write_all(text.as_bytes())
}

/// Starts listening (in the background).
pub fn listen() -> Option<Listener> {
    let dir = wedjat_core::paths::config_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = random_token()?;
    let file = dir.join(INSTANCE_FILE);
    let inst = serde_json::to_string(&Instance {
        port,
        token: token.clone(),
    })
    .ok()?;
    write_private(&file, &inst).ok()?;
    let (tx, rx) = channel();
    let expected = token.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let Ok(mut writer) = stream.try_clone() else {
                continue;
            };
            let mut line = String::new();
            let mut reader = BufReader::new(std::io::Read::take(stream, 64 * 1024));
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            match serde_json::from_str::<Request>(&line) {
                Ok(req) if same(&req.token, &expected) => {
                    let _ = writer.write_all(b"ok\n");
                    if tx
                        .send(Launch {
                            args: req.args,
                            cwd: req.cwd,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                _ => {
                    let _ = writer.write_all(b"no\n");
                }
            }
        }
    });
    Some(Listener {
        launches: rx,
        file,
        token,
    })
}
