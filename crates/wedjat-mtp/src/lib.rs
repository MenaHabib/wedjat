// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Phones, cameras and other portable devices that connect with MTP, searched through the
//! Windows Portable Devices interface. Locations look like `mtp:DEVICE/FOLDER/...`, using the
//! names shown in File Explorer. On other systems, devices that the system mounts appear as
//! normal folders and are searched like any folder.

use std::time::SystemTime;

/// A connected device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// A file or folder on a device.
#[derive(Debug, Clone)]
pub struct Item {
    /// Folder names from the device root to this item, ending with its own name.
    pub path: Vec<String>,
    /// The device's identifier for the item (used to read it).
    pub object_id: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Splits an `mtp:DEVICE/FOLDER/...` location into the device name and folder names.
pub fn parse_location(location: &str) -> Option<(String, Vec<String>)> {
    let rest = location.trim();
    let rest = rest
        .get(..4)
        .filter(|p| p.eq_ignore_ascii_case("mtp:"))
        .map(|_| &rest[4..])?;
    let mut parts = rest
        .split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .map(str::to_string);
    let device = parts.next()?;
    Some((device, parts.collect()))
}

#[cfg(windows)]
mod imp;

#[cfg(windows)]
pub use imp::{devices, read, walk};

#[cfg(not(windows))]
const NOT_HERE: &str = "portable devices (mtp:) are searched on Windows; on this system, \
                        search the folder where the device is mounted";

/// The connected devices.
#[cfg(not(windows))]
pub fn devices() -> Result<Vec<Device>, String> {
    Ok(Vec::new())
}

/// Visits the items below `start` (folder names under the device) on device `device`
/// (matched by name). For files that `want_data` accepts, the contents (up to `max_bytes`)
/// are read and passed along. `visit` returns false to stop.
#[cfg(not(windows))]
pub fn walk(
    _device: &str,
    _start: &[String],
    _want_data: &dyn Fn(&Item) -> bool,
    _max_bytes: u64,
    _visit: &mut dyn FnMut(Item, Option<Vec<u8>>) -> bool,
) -> Result<(), String> {
    Err(NOT_HERE.into())
}

/// Reads a file from a device.
#[cfg(not(windows))]
pub fn read(_device: &str, _object_id: &str, _max_bytes: u64) -> Result<Vec<u8>, String> {
    Err(NOT_HERE.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations() {
        assert_eq!(
            parse_location("MTP:My Phone/Internal shared storage/DCIM"),
            Some((
                "My Phone".into(),
                vec!["Internal shared storage".into(), "DCIM".into()]
            ))
        );
        assert_eq!(parse_location("C:/x"), None);
        assert_eq!(parse_location("mtp:"), None);
    }
}
