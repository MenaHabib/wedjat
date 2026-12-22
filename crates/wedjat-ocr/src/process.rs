// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Running helper programs (converters, readers, text recognition) with a time limit.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Most bytes of error output kept.
const MAX_ERROR_OUTPUT: u64 = 64 * 1024;
/// How long to wait for the rest of the output once the program has ended. Programs it left
/// running can keep its output open; they are not waited for.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// Reads a stream on its own thread. The buffer can be taken even when the stream never ends.
struct Collector {
    data: Arc<Mutex<Vec<u8>>>,
    ended: Receiver<()>,
}

impl Collector {
    fn new(stream: impl Read + Send + 'static, limit: u64) -> Self {
        let data = Arc::new(Mutex::new(Vec::new()));
        let (tx, ended) = channel();
        let shared = data.clone();
        std::thread::spawn(move || {
            let mut stream = stream;
            let mut buf = vec![0u8; 64 * 1024];
            let mut left = limit;
            while let Ok(n) = stream.read(&mut buf) {
                if n == 0 {
                    break;
                }
                // Past the limit, keep reading so the program isn't blocked, but drop the data.
                let keep = (n as u64).min(left) as usize;
                left -= keep as u64;
                if let Ok(mut d) = shared.lock() {
                    d.extend_from_slice(&buf[..keep]);
                }
            }
            let _ = tx.send(());
        });
        Collector { data, ended }
    }

    fn finish(self, wait: Duration) -> Vec<u8> {
        let _ = self.ended.recv_timeout(wait);
        self.data
            .lock()
            .map(|mut d| std::mem::take(&mut *d))
            .unwrap_or_default()
    }
}

/// Ends a program and the programs it started.
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        // The program was started as the leader of its own process group.
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let taskkill = std::path::Path::new(&system)
            .join("System32")
            .join("taskkill.exe");
        let _ = Command::new(taskkill)
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Runs a program and returns its standard output (at most `max_output` bytes). It is stopped,
/// with the programs it started, after `timeout`. On failure the error is the last line it
/// wrote to its error output.
pub fn run(mut cmd: Command, timeout: Duration, max_output: u64) -> Result<Vec<u8>, String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("cannot start: {e}"))?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        kill_tree(&mut child);
        return Err("no output".into());
    };
    let out = Collector::new(stdout, max_output);
    let err = Collector::new(stderr, MAX_ERROR_OUTPUT);
    let started = Instant::now();
    let mut pause = Duration::from_millis(1);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > timeout => {
                kill_tree(&mut child);
                return Err(format!("stopped after {} s", timeout.as_secs()));
            }
            Ok(None) => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(20));
            }
            Err(e) => {
                kill_tree(&mut child);
                return Err(e.to_string());
            }
        }
    };
    let out = out.finish(OUTPUT_GRACE);
    if status.success() {
        return Ok(out);
    }
    let err = err.finish(OUTPUT_GRACE);
    let err = String::from_utf8_lossy(&err);
    let last = err.lines().map(str::trim).rfind(|l| !l.is_empty());
    Err(last.map_or_else(|| format!("failed ({status})"), str::to_string))
}
