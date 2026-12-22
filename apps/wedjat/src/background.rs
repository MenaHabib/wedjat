// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.
//! Work kept off the window's own thread, so that the window never freezes.

use egui::Context;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// The newest answer to a question that keeps changing (what was typed, for example). One
/// answer is worked out at a time; questions that came and went meanwhile are left out.
pub struct Latest<K, V> {
    key: Option<K>,
    value: Option<V>,
    running: Option<(K, Receiver<V>)>,
}

impl<K, V> Default for Latest<K, V> {
    fn default() -> Self {
        Latest {
            key: None,
            value: None,
            running: None,
        }
    }
}

impl<K: Clone + PartialEq + Send + 'static, V: Send + 'static> Latest<K, V> {
    /// Asks for the answer to `key`, worked out by `work` in the background if it is not known
    /// yet. Call it every frame while the answer is wanted.
    pub fn ask(&mut self, ctx: &Context, key: &K, work: impl FnOnce(K) -> V + Send + 'static) {
        if let Some((k, rx)) = &self.running {
            match rx.try_recv() {
                Ok(v) => self.value = Some(v),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.value = None,
            }
            self.key = Some(k.clone());
            self.running = None;
        }
        if self.key.as_ref() == Some(key) {
            return;
        }
        let (tx, rx) = channel();
        let (k, ctx) = (key.clone(), ctx.clone());
        std::thread::spawn(move || {
            // Also when `work` panics.
            let _repaint = Repaint(ctx);
            let _ = tx.send(work(k));
        });
        self.running = Some((key.clone(), rx));
    }

    /// The newest answer, which may still be the one to an earlier question.
    pub fn value(&self) -> Option<&V> {
        self.value.as_ref()
    }

    pub fn busy(&self) -> bool {
        self.running.is_some()
    }
}

struct Repaint(Context);

impl Drop for Repaint {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

/// What a finished task tells the user.
#[derive(Default)]
pub struct Done {
    pub notice: String,
    /// Text for the clipboard.
    pub clipboard: Option<String>,
}

impl Done {
    pub fn say(notice: impl Into<String>) -> Self {
        Done {
            notice: notice.into(),
            clipboard: None,
        }
    }
}

/// Something done once in the background, like an export.
pub struct Task {
    /// Shown while it runs, e.g. "Exporting".
    pub label: String,
    result: Receiver<Result<Done, String>>,
}

impl Task {
    pub fn start(
        ctx: &Context,
        label: &str,
        work: impl FnOnce() -> Result<Done, String> + Send + 'static,
    ) -> Self {
        let (tx, result) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _repaint = Repaint(ctx);
            let _ = tx.send(work());
        });
        Task {
            label: label.into(),
            result,
        }
    }

    /// The outcome, once there is one.
    pub fn poll(&self) -> Option<Result<Done, String>> {
        match self.result.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(format!("{} stopped unexpectedly", self.label)))
            }
        }
    }
}
