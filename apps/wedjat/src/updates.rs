// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! New versions: asking the user once whether to look for them, looking for them now and then,
//! and offering what was found. Nothing is downloaded or installed without a click.

use crate::settings::Settings;
use egui::{RichText, Ui};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use wedjat_core::policy::policy;
use wedjat_update::{Progress, Release};

const DAY: u64 = 24 * 60 * 60;
/// How often to look for new versions.
const EVERY: u64 = 7 * DAY;

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Looking {
        /// By the user, who then wants to hear the answer in any case.
        asked: bool,
        answer: Receiver<Result<Option<Release>, String>>,
    },
    Found(Release),
    Downloading {
        release: Release,
        progress: Arc<Progress>,
        answer: Receiver<Result<PathBuf, String>>,
    },
}

#[derive(Default)]
pub struct Updates {
    state: State,
    /// The answer to the user's question, or what went wrong.
    message: Option<String>,
}

/// What the app has to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Wish {
    /// Show a page of Wedjat's releases.
    Page(String),
    /// Start this installer, which was verified, and end.
    Install(PathBuf),
}

pub fn allowed() -> bool {
    !policy().disable_updates
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether it is time to look again. A time in the future comes from a wrong clock.
fn due(last: u64, now: u64) -> bool {
    last > now || now - last >= EVERY
}

/// The folder of this program.
#[cfg(windows)]
fn own_folder() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(std::path::Path::to_path_buf))
}

/// Whether the installer put this copy here, for the user (`HKEY_CURRENT_USER`) or for everyone
/// (`HKEY_LOCAL_MACHINE`).
#[cfg(windows)]
fn installed_in(root: winreg::HKEY) -> bool {
    let Some(folder) = own_folder() else {
        return false;
    };
    let recorded: Option<String> = winreg::RegKey::predef(root)
        .open_subkey("Software\\Wedjat")
        .and_then(|k| k.get_value("Folder"))
        .ok();
    let same = |a: &std::path::Path, b: &std::path::Path| matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b);
    folder.join("uninstall.exe").exists() && recorded.is_some_and(|r| same(r.as_ref(), &folder))
}

/// Whether this copy was put here by the installer, which can then renew it.
#[cfg(windows)]
fn has_installer() -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    installed_in(HKEY_CURRENT_USER) || installed_in(HKEY_LOCAL_MACHINE)
}

#[cfg(not(windows))]
fn has_installer() -> bool {
    false
}

/// Whether this copy is installed for everyone on the computer.
#[cfg(windows)]
pub fn for_everyone() -> bool {
    installed_in(winreg::enums::HKEY_LOCAL_MACHINE)
}

#[cfg(not(windows))]
pub fn for_everyone() -> bool {
    false
}

/// Whether the installer left word that an update was not made. It does so when it cannot tell
/// Wedjat by an argument; the word is taken away.
#[cfg(windows)]
pub fn take_failure_word() -> bool {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    let Ok(key) = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags("Software\\Wedjat", KEY_READ | KEY_SET_VALUE)
    else {
        return false;
    };
    let there = key.get_value::<u32, _>("UpdateFailed").is_ok();
    if there {
        let _ = key.delete_value("UpdateFailed");
    }
    there
}

#[cfg(not(windows))]
pub fn take_failure_word() -> bool {
    false
}

/// Runs `work` in the background and shows its answer when it is there.
fn start<T: Send + 'static>(
    ctx: &egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    rx
}

impl Updates {
    /// Shows `text` until the user has read it.
    pub fn say(&mut self, text: impl Into<String>) {
        self.message = Some(text.into());
    }

    /// Looks for a new version because the user asked for it.
    pub fn look(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        if allowed() && !matches!(self.state, State::Downloading { .. }) {
            // Asked for by hand, a version is shown again that was skipped.
            settings.skipped_version.clear();
            self.message = None;
            self.begin(ctx, settings, true);
        }
    }

    fn begin(&mut self, ctx: &egui::Context, settings: &mut Settings, asked: bool) {
        settings.last_update_check = now();
        self.state = State::Looking {
            asked,
            answer: start(ctx, || wedjat_update::check(wedjat_core::VERSION)),
        };
    }

    pub fn is_looking(&self) -> bool {
        matches!(self.state, State::Looking { .. })
    }

    /// Takes answers, and looks for new versions when it is time. Call it every frame.
    pub fn poll(&mut self, ctx: &egui::Context, settings: &mut Settings) -> Option<Wish> {
        if !allowed() {
            return None;
        }
        match std::mem::take(&mut self.state) {
            State::Idle => {
                if settings.check_for_updates == Some(true)
                    && due(settings.last_update_check, now())
                {
                    self.begin(ctx, settings, false);
                }
                None
            }
            State::Looking { asked, answer } => match answer.try_recv() {
                Err(TryRecvError::Empty) => {
                    self.state = State::Looking { asked, answer };
                    None
                }
                Err(TryRecvError::Disconnected) => None,
                Ok(Ok(Some(release))) => {
                    if asked || release.version.to_string() != settings.skipped_version {
                        self.state = State::Found(release);
                    }
                    None
                }
                Ok(Ok(None)) => {
                    if asked {
                        self.say(format!("{} is up to date", wedjat_core::banner()));
                    }
                    None
                }
                Ok(Err(e)) => {
                    // Without a connection, for example: tried again tomorrow.
                    settings.last_update_check = now().saturating_sub(EVERY - DAY);
                    if asked {
                        self.say(format!("⚠ {e}"));
                    }
                    None
                }
            },
            State::Downloading {
                release,
                progress,
                answer,
            } => match answer.try_recv() {
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    self.state = State::Downloading {
                        release,
                        progress,
                        answer,
                    };
                    None
                }
                Ok(Ok(file)) => {
                    // Still offered when the installer cannot be started.
                    self.state = State::Found(release);
                    Some(Wish::Install(file))
                }
                Ok(Err(e)) => {
                    let stopped = progress.cancel.load(Ordering::Relaxed);
                    self.state = State::Found(release);
                    if !stopped {
                        self.say(format!("⚠ {e}"));
                    }
                    None
                }
                Err(TryRecvError::Disconnected) => {
                    self.state = State::Found(release);
                    self.say("⚠ the download stopped unexpectedly");
                    None
                }
            },
            found => {
                self.state = found;
                None
            }
        }
    }

    /// Whether there is something to show in [`bar`](Self::bar).
    pub fn has_bar(&self, settings: &Settings) -> bool {
        allowed()
            && (settings.check_for_updates.is_none()
                || self.message.is_some()
                || matches!(self.state, State::Found(_) | State::Downloading { .. }))
    }

    /// The question whether to look for new versions, the new version, or its download.
    pub fn bar(&mut self, ui: &mut Ui, settings: &mut Settings) -> Option<Wish> {
        let mut wish = None;
        let mut next = None;
        if let Some(text) = &self.message {
            let read = ui
                .horizontal_wrapped(|ui| {
                    ui.label(text);
                    ui.button("OK").clicked()
                })
                .inner;
            if read {
                self.message = None;
            }
        }
        let quiet = matches!(self.state, State::Idle | State::Looking { .. });
        if quiet && settings.check_for_updates.is_some() {
            return None;
        }
        ui.horizontal_wrapped(|ui| match &self.state {
            State::Found(release) => {
                ui.label(RichText::new(format!("Wedjat {} is available", release.version)).strong());
                if ui.button("What's new").clicked() {
                    wish = Some(Wish::Page(release.page()));
                }
                if has_installer() && release.has_installer() {
                    if ui
                        .add(crate::theme::primary_button("Install and restart"))
                        .on_hover_text(
                            "Downloads the new version from GitHub, checks its signature, and \
                             starts Wedjat again with your tabs",
                        )
                        .clicked()
                    {
                        next = Some(Self::download(ui.ctx(), release.clone()));
                    }
                } else if ui.button("Download page").clicked() {
                    wish = Some(Wish::Page(release.page()));
                }
                if ui.button("Later").clicked() {
                    next = Some(State::Idle);
                }
                if ui
                    .button("Skip this version")
                    .on_hover_text("Tells you about the next one again")
                    .clicked()
                {
                    settings.skipped_version = release.version.to_string();
                    next = Some(State::Idle);
                }
            }
            State::Downloading {
                release, progress, ..
            } => {
                let done = progress.done.load(Ordering::Relaxed);
                let total = progress.total.load(Ordering::Relaxed);
                ui.label(format!("Downloading Wedjat {}", release.version));
                let part = if total == 0 {
                    0.0
                } else {
                    done as f32 / total as f32
                };
                ui.add(
                    egui::ProgressBar::new(part)
                        .desired_width(220.0)
                        .text(crate::format::size(done)),
                );
                if ui.button("Stop").clicked() {
                    progress.cancel.store(true, Ordering::Relaxed);
                }
            }
            _ => {
                ui.label("Look for new versions of Wedjat once a week?");
                if ui.button("Yes").clicked() {
                    settings.check_for_updates = Some(true);
                }
                if ui.button("No").clicked() {
                    settings.check_for_updates = Some(false);
                }
                ui.label(
                    RichText::new(
                        "This asks GitHub, and sends nothing about you, your files or your searches.",
                    )
                    .small()
                    .weak(),
                );
            }
        });
        if let Some(state) = next {
            self.state = state;
        }
        wish
    }

    fn download(ctx: &egui::Context, release: Release) -> State {
        let progress = Arc::new(Progress::default());
        let (wanted, shown) = (release.clone(), progress.clone());
        State::Downloading {
            release,
            progress,
            answer: start(ctx, move || {
                let folder = wedjat_core::paths::private_temp_dir()?;
                wedjat_update::download(&wanted, &folder, &shown)
            }),
        }
    }
}

/// The tabs of a window that was closed for an update.
pub fn tabs_file() -> PathBuf {
    wedjat_core::paths::data_dir().join(format!("after-update.{}", crate::saved::WORKSPACE_EXT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_once_a_week() {
        let now = 1_800_000_000;
        assert!(due(0, now));
        assert!(due(now - EVERY, now));
        assert!(!due(now - EVERY + 1, now));
        assert!(!due(now, now));
        assert!(due(now + 5, now));
    }

    #[test]
    fn nothing_happens_before_the_user_agrees() {
        let ctx = egui::Context::default();
        for answer in [None, Some(false)] {
            let mut settings = Settings {
                check_for_updates: answer,
                ..Settings::default()
            };
            let mut updates = Updates::default();
            assert_eq!(updates.poll(&ctx, &mut settings), None);
            assert!(!updates.is_looking());
            assert_eq!(settings.last_update_check, 0);
            assert_eq!(updates.has_bar(&settings), answer.is_none());
        }
    }
}
