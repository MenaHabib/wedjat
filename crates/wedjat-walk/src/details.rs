// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Facts about files that take longer to find out than size and dates.

use std::path::Path;

/// The name of the user or group a file belongs to.
#[cfg(unix)]
pub fn owner(path: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let id = std::fs::symlink_metadata(path).ok()?.uid();
    let user = nix::unistd::User::from_uid(nix::unistd::Uid::from_raw(id));
    Some(match user {
        Ok(Some(user)) => user.name,
        // Files from other computers may belong to a user who is unknown here.
        _ => id.to_string(),
    })
}

#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// The name of the user or group a file belongs to.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn owner(path: &Path) -> Option<String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{LookupAccountSidW, OWNER_SECURITY_INFORMATION};
    let path = wide(path);
    let mut id = null_mut();
    let mut descriptor = null_mut();
    // SAFETY: `path` ends with a zero; the other pointers are to variables that live longer
    // than the call.
    let failed = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut id,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if failed != 0 {
        return None;
    }
    let (mut name, mut domain) = ([0u16; 257], [0u16; 257]);
    let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
    let mut kind = 0;
    // SAFETY: `id` points into `descriptor`, which is freed only afterwards; the buffers have
    // the lengths given.
    let found = unsafe {
        let found = !id.is_null()
            && LookupAccountSidW(
                null(),
                id,
                name.as_mut_ptr(),
                &mut name_len,
                domain.as_mut_ptr(),
                &mut domain_len,
                &mut kind,
            ) != 0;
        LocalFree(descriptor);
        found
    };
    found.then(|| {
        let text =
            |b: &[u16], len: u32| String::from_utf16_lossy(&b[..(len as usize).min(b.len())]);
        match text(&domain, domain_len) {
            d if d.is_empty() => text(&name, name_len),
            d => format!("{d}\\{}", text(&name, name_len)),
        }
    })
}

/// The product version and the file version a Windows program or library names.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn versions(path: &Path) -> Option<(String, String)> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    let path = wide(path);
    // SAFETY: `path` ends with a zero, and no other result is asked for.
    let size = unsafe { GetFileVersionInfoSizeW(path.as_ptr(), null_mut()) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    let root = [u16::from(b'\\'), 0];
    let mut info = null_mut();
    let mut len = 0;
    // SAFETY: `data` has the size given; on success `info` points to `len` bytes inside it.
    let info = unsafe {
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0
            || VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut info, &mut len) == 0
            || info.is_null()
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        info.cast::<VS_FIXEDFILEINFO>().read_unaligned()
    };
    let text = |high: u32, low: u32| {
        format!(
            "{}.{}.{}.{}",
            high >> 16,
            high & 0xFFFF,
            low >> 16,
            low & 0xFFFF
        )
    };
    Some((
        text(info.dwProductVersionMS, info.dwProductVersionLS),
        text(info.dwFileVersionMS, info.dwFileVersionLS),
    ))
}

/// Only Windows files have versions.
#[cfg(not(windows))]
pub fn versions(_: &Path) -> Option<(String, String)> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn root_owns_the_root_folder() {
        assert_eq!(super::owner("/".as_ref()).as_deref(), Some("root"));
        assert_eq!(super::owner("/no/such/file".as_ref()), None);
    }
}
