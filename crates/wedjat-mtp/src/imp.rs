// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The Windows Portable Devices implementation.
#![allow(unsafe_code)]

use super::{Device, Item};
use std::time::{Duration, SystemTime};
use windows::Win32::Devices::PortableDevices::*;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    IStream, STGM_READ,
};
use windows::Win32::System::Variant::VT_DATE;
use windows::core::{GUID, PCWSTR, PWSTR, w};

fn err(e: windows::core::Error) -> String {
    e.message()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Takes a string the system allocated and frees it.
fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` is a NUL-terminated string allocated by COM, freed right after reading.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn com() {
    // SAFETY: plain COM initialisation; "already initialised" results are fine.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn manager() -> Result<IPortableDeviceManager, String> {
    com();
    // SAFETY: creating a COM object by its class identifier.
    unsafe { CoCreateInstance(&PortableDeviceManager, None, CLSCTX_INPROC_SERVER) }.map_err(err)
}

/// The connected devices.
pub fn devices() -> Result<Vec<Device>, String> {
    let m = manager()?;
    let mut count = 0u32;
    // SAFETY: first call asks only for the number of devices.
    unsafe { m.GetDevices(std::ptr::null_mut(), &mut count) }.map_err(err)?;
    let mut ids = vec![PWSTR::null(); count as usize];
    if count > 0 {
        // SAFETY: `ids` has room for `count` entries.
        unsafe { m.GetDevices(ids.as_mut_ptr(), &mut count) }.map_err(err)?;
    }
    let mut out = Vec::new();
    for p in ids.into_iter().take(count as usize) {
        let id = take(p);
        let name = friendly_name(&m, &id).unwrap_or_else(|| id.clone());
        out.push(Device { id, name });
    }
    Ok(out)
}

fn friendly_name(m: &IPortableDeviceManager, id: &str) -> Option<String> {
    let wid = wide(id);
    let mut len = 0u32;
    // SAFETY: first call asks for the length; `wid` is NUL-terminated.
    unsafe { m.GetDeviceFriendlyName(PCWSTR(wid.as_ptr()), PWSTR::null(), &mut len) }.ok()?;
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: `buf` has room for `len` characters and the terminator.
    unsafe { m.GetDeviceFriendlyName(PCWSTR(wid.as_ptr()), PWSTR(buf.as_mut_ptr()), &mut len) }
        .ok()?;
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// An open device.
struct Session {
    content: IPortableDeviceContent,
    props: IPortableDeviceProperties,
    keys: IPortableDeviceKeyCollection,
    _device: IPortableDevice,
}

fn open(device_name: &str) -> Result<Session, String> {
    let list = devices()?;
    let dev = list
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(device_name) || d.id == device_name)
        .ok_or_else(|| format!("no connected device named '{device_name}'"))?;
    // SAFETY: COM calls on objects created here; strings are NUL-terminated and outlive them.
    unsafe {
        let device: IPortableDevice =
            CoCreateInstance(&PortableDeviceFTM, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        let client: IPortableDeviceValues =
            CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER).map_err(err)?;
        client
            .SetStringValue(&WPD_CLIENT_NAME, w!("Wedjat"))
            .map_err(err)?;
        let wid = wide(&dev.id);
        device.Open(PCWSTR(wid.as_ptr()), &client).map_err(err)?;
        let content = device.Content().map_err(err)?;
        let props = content.Properties().map_err(err)?;
        let keys: IPortableDeviceKeyCollection =
            CoCreateInstance(&PortableDeviceKeyCollection, None, CLSCTX_INPROC_SERVER)
                .map_err(err)?;
        for k in [
            WPD_OBJECT_NAME,
            WPD_OBJECT_ORIGINAL_FILE_NAME,
            WPD_OBJECT_CONTENT_TYPE,
            WPD_OBJECT_SIZE,
            WPD_OBJECT_DATE_MODIFIED,
        ] {
            keys.Add(&k).map_err(err)?;
        }
        Ok(Session {
            content,
            props,
            keys,
            _device: device,
        })
    }
}

/// Converts an OLE automation date (days since 1899-12-30) to a time.
fn ole_date(days: f64) -> Option<SystemTime> {
    let secs = (days - 25569.0) * 86400.0;
    if secs.is_finite() && secs >= 0.0 {
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs_f64(secs))
    } else {
        None
    }
}

impl Session {
    fn children(&self, parent: &str) -> Result<Vec<String>, String> {
        let wp = wide(parent);
        // SAFETY: COM enumeration with a NUL-terminated parent identifier.
        let list = unsafe {
            self.content
                .EnumObjects(0, PCWSTR(wp.as_ptr()), None::<&IPortableDeviceValues>)
                .map_err(err)?
        };
        let mut out = Vec::new();
        loop {
            let mut batch = [PWSTR::null(); 64];
            let mut fetched = 0u32;
            // SAFETY: `batch` is writable for its length.
            let _ = unsafe { list.Next(&mut batch, &mut fetched) };
            if fetched == 0 {
                break;
            }
            out.extend(batch.into_iter().take(fetched as usize).map(take));
        }
        Ok(out)
    }

    fn describe(&self, object_id: &str, parent_path: &[String]) -> Option<Item> {
        let wid = wide(object_id);
        // SAFETY: COM property reads; returned strings are taken and freed; the PROPVARIANT
        // is cleared after reading.
        unsafe {
            let vals = self
                .props
                .GetValues(PCWSTR(wid.as_ptr()), &self.keys)
                .ok()?;
            let string = |k: &PROPERTYKEY| {
                vals.GetStringValue(k)
                    .ok()
                    .map(take)
                    .filter(|s| !s.is_empty())
            };
            let name =
                string(&WPD_OBJECT_ORIGINAL_FILE_NAME).or_else(|| string(&WPD_OBJECT_NAME))?;
            let kind: GUID = vals
                .GetGuidValue(&WPD_OBJECT_CONTENT_TYPE)
                .unwrap_or_default();
            let is_dir =
                kind == WPD_CONTENT_TYPE_FOLDER || kind == WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT;
            let size = vals
                .GetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE)
                .unwrap_or(0);
            let modified = match vals.GetValue(&WPD_OBJECT_DATE_MODIFIED) {
                Ok(mut pv) => {
                    let inner = &pv.Anonymous.Anonymous;
                    let t = if inner.vt == VT_DATE {
                        ole_date(inner.Anonymous.date)
                    } else {
                        None
                    };
                    let _ = PropVariantClear(&mut pv as *mut PROPVARIANT);
                    t
                }
                Err(_) => None,
            };
            let mut path = parent_path.to_vec();
            path.push(name.clone());
            Some(Item {
                path,
                object_id: object_id.to_string(),
                name,
                is_dir,
                size,
                modified,
            })
        }
    }

    fn read(&self, object_id: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
        let wid = wide(object_id);
        // SAFETY: COM stream reads into a buffer we own, with its exact length.
        unsafe {
            let resources = self.content.Transfer().map_err(err)?;
            let mut optimal = 0u32;
            let mut stream: Option<IStream> = None;
            resources
                .GetStream(
                    PCWSTR(wid.as_ptr()),
                    &WPD_RESOURCE_DEFAULT,
                    STGM_READ.0,
                    &mut optimal,
                    &mut stream,
                )
                .map_err(err)?;
            let stream = stream.ok_or("the device returned no data")?;
            let chunk = optimal.clamp(64 * 1024, 4 * 1024 * 1024) as usize;
            let mut out = Vec::new();
            let mut buf = vec![0u8; chunk];
            loop {
                let mut got = 0u32;
                let hr = stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut got));
                if hr.is_err() {
                    return Err(windows::core::Error::from(hr).message());
                }
                if got == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..got as usize]);
                if out.len() as u64 > max_bytes {
                    return Err("the file is larger than the size limit".into());
                }
            }
            Ok(out)
        }
    }
}

/// Visits the items below `start` on device `device`; see the crate documentation.
pub fn walk(
    device: &str,
    start: &[String],
    want_data: &dyn Fn(&Item) -> bool,
    max_bytes: u64,
    visit: &mut dyn FnMut(Item, Option<Vec<u8>>) -> bool,
) -> Result<(), String> {
    let s = open(device)?;
    // Find the starting folder by name, level by level.
    let mut current = "DEVICE".to_string();
    let mut path: Vec<String> = Vec::new();
    for name in start {
        let next = s
            .children(&current)?
            .into_iter()
            .filter_map(|id| s.describe(&id, &path))
            .find(|it| it.is_dir && it.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("'{name}' was not found on {device}"))?;
        path.push(next.name.clone());
        current = next.object_id;
    }
    let mut stack = vec![(current, path)];
    while let Some((folder, parent)) = stack.pop() {
        for id in s.children(&folder)? {
            let Some(item) = s.describe(&id, &parent) else {
                continue;
            };
            if item.is_dir {
                stack.push((item.object_id.clone(), item.path.clone()));
            }
            let data = if !item.is_dir && item.size <= max_bytes && want_data(&item) {
                s.read(&item.object_id, max_bytes).ok()
            } else {
                None
            };
            if !visit(item, data) {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Reads a file from a device.
pub fn read(device: &str, object_id: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    open(device)?.read(object_id, max_bytes)
}
