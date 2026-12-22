// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Opening files from Finder: macOS sends them as an event instead of naming them when it
//! starts the app.

#![allow(unsafe_code)]

use objc2::rc::Retained;
use objc2::runtime::NSObject;
use objc2::{AnyThread, define_class, msg_send, sel};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSString,
};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// A four-letter code, as these events use for names.
const fn code(letters: [u8; 4]) -> u32 {
    u32::from_be_bytes(letters)
}

const CORE_EVENTS: u32 = code(*b"aevt");
const OPEN_DOCUMENTS: u32 = code(*b"odoc");
const DIRECT_OBJECT: u32 = code(*b"----");

/// Files that were not opened yet, and the window to wake for them.
static FILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static WINDOW: OnceLock<egui::Context> = OnceLock::new();

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and the class has no fields to drop.
    #[unsafe(super(NSObject))]
    #[name = "WedjatFileOpener"]
    struct Opener;

    impl Opener {
        // SAFETY: the signature is that of a notification handler.
        #[unsafe(method(starting:))]
        fn starting(&self, _: &NSNotification) {
            let manager = NSAppleEventManager::sharedAppleEventManager();
            // SAFETY: the object lives as long as the app, and the method below has the
            // signature of an event handler.
            unsafe {
                manager.setEventHandler_andSelector_forEventClass_andEventID(
                    self,
                    sel!(open:reply:),
                    CORE_EVENTS,
                    OPEN_DOCUMENTS,
                );
            }
        }

        // SAFETY: the signature is that of an event handler.
        #[unsafe(method(open:reply:))]
        fn open(&self, event: &NSAppleEventDescriptor, _: &NSAppleEventDescriptor) {
            let Some(list) = event.paramDescriptorForKeyword(DIRECT_OBJECT) else {
                return;
            };
            // Counted from 1.
            let files = (1..=list.numberOfItems())
                .filter_map(|i| list.descriptorAtIndex(i)?.fileURLValue()?.path())
                .map(|p| PathBuf::from(p.to_string()));
            if let Ok(mut waiting) = FILES.lock() {
                waiting.extend(files);
            }
            if let Some(window) = WINDOW.get() {
                window.request_repaint();
            }
        }
    }
);

/// Begins to listen; called before the app starts, because the first files come very early.
pub fn listen() {
    // SAFETY: a plain object, set up by its superclass.
    let opener: Retained<Opener> = unsafe { msg_send![Opener::alloc(), init] };
    let name = NSString::from_str("NSApplicationWillFinishLaunchingNotification");
    // SAFETY: the method has the signature of a notification handler, and the object is never
    // freed (below).
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &opener,
            sel!(starting:),
            Some(&name),
            None,
        );
    }
    std::mem::forget(opener);
}

/// The files that came since the last call.
pub fn files(ctx: &egui::Context) -> Vec<PathBuf> {
    let _ = WINDOW.get_or_init(|| ctx.clone());
    FILES
        .lock()
        .map(|mut f| std::mem::take(&mut *f))
        .unwrap_or_default()
}
