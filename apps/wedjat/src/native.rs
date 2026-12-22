// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! What only the system's file manager can do with files: its own context menu (Windows), and
//! dragging files into other programs (Windows and macOS).

use std::path::PathBuf;

/// Whether files can be dragged out of the window on this system.
pub const DRAG: bool = cfg!(any(windows, target_os = "macos"));

/// Whether the file manager's own context menu can be shown on this system.
pub const MENU: bool = cfg!(windows);

/// Lets the user drag `files` into another program, until the mouse button is released. The
/// other program gets a copy; the files themselves are never moved.
#[cfg(windows)]
pub fn drag(frame: &eframe::Frame, files: &[PathBuf]) -> Result<(), String> {
    imp::drag(frame, files)
}

/// Shows the file manager's context menu for `files` at the mouse pointer.
#[cfg(windows)]
pub fn menu(frame: &eframe::Frame, files: &[PathBuf]) -> Result<(), String> {
    imp::menu(frame, files)
}

#[cfg(not(windows))]
pub fn menu(_frame: &eframe::Frame, _files: &[PathBuf]) -> Result<(), String> {
    Err("this system has no such menu".into())
}

#[cfg(target_os = "macos")]
pub fn drag(frame: &eframe::Frame, files: &[PathBuf]) -> Result<(), String> {
    let picture = crate::icon::png(&crate::icon::tile(crate::icon::Tile::Night, 32), 32)?;
    drag::start_drag(
        frame,
        drag::DragItem::Files(files.to_vec()),
        drag::Image::Raw(picture),
        |_, _| {},
        drag::Options::default(),
    )
    .map_err(|e| e.to_string())
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn drag(_frame: &eframe::Frame, _files: &[PathBuf]) -> Result<(), String> {
    Err("dragging files is not available on this system".into())
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod imp {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::RefCell;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows::Win32::Foundation::{
        DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, E_FAIL,
        E_NOTIMPL, E_OUTOFMEMORY, HWND, LPARAM, LRESULT, OLE_E_ADVISENOTSUPPORTED, POINT, S_OK,
        WPARAM,
    };
    use windows::Win32::System::Com::{
        DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
        IEnumFORMATETC, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::{
        CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, IDropSource, IDropSource_Impl,
    };
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_SHIFT};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        BHID_SFUIObject, CMF_EXTENDEDVERBS, CMF_NORMAL, CMINVOKECOMMANDINFO, IContextMenu,
        IContextMenu2, IContextMenu3, ILFree, IShellFolder, SHBindToParent,
        SHCreateShellItemArrayFromIDLists, SHCreateStdEnumFmtEtc, SHDoDragDrop, SHParseDisplayName,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, GetCursorPos,
        HMENU, PostMessageW, RegisterClassW, SW_SHOWNORMAL, SetForegroundWindow, TPM_RETURNCMD,
        TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_DRAWITEM, WM_INITMENUPOPUP, WM_LBUTTONUP,
        WM_MEASUREITEM, WM_MENUCHAR, WM_NULL, WNDCLASSW, WS_POPUP,
    };
    use windows::core::{BOOL, HRESULT, Interface, PCSTR, PCWSTR, implement, w};

    /// The shell's name of a file.
    struct Item(*mut ITEMIDLIST);

    impl Item {
        fn new(path: &Path) -> Result<Self, String> {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            let mut list = std::ptr::null_mut();
            // SAFETY: `wide` ends with a NUL and outlives the call; `list` receives a list that
            // is freed when the value is dropped.
            unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut list, 0, None) }
                .map_err(|e| format!("{}: {}", path.display(), e.message()))?;
            Ok(Item(list))
        }
    }

    impl Drop for Item {
        fn drop(&mut self) {
            // SAFETY: the list came from SHParseDisplayName and is freed only here.
            unsafe { ILFree(Some(self.0)) }
        }
    }

    /// A path without the prefix for long paths.
    fn plain(path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        match text.strip_prefix(r"\\?\") {
            Some(rest) => match rest.strip_prefix(r"UNC\") {
                Some(share) => PathBuf::from(format!(r"\\{share}")),
                None => PathBuf::from(rest),
            },
            None => path.to_path_buf(),
        }
    }

    fn window(frame: &eframe::Frame) -> Result<HWND, String> {
        match frame.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => Ok(HWND(h.hwnd.get() as *mut _)),
            _ => Err("the window is not known".into()),
        }
    }

    fn items(files: &[PathBuf]) -> Result<Vec<Item>, String> {
        if files.is_empty() {
            return Err("no files".into());
        }
        // The shell doesn't know the long form of paths.
        files.iter().map(|f| Item::new(&plain(f))).collect()
    }

    /// What the shell offers for files that are all in one folder, such as their menu.
    fn in_folder<T: Interface>(window: HWND, items: &[Item]) -> windows::core::Result<T> {
        let mut names = Vec::with_capacity(items.len());
        let mut folder: windows::core::Result<IShellFolder> = Err(E_FAIL.into());
        // SAFETY: the lists outlive the calls, and the short names point into them.
        unsafe {
            for item in items {
                let mut name = std::ptr::null_mut();
                folder = SHBindToParent(item.0, Some(&mut name));
                if folder.is_err() {
                    break;
                }
                names.push(name.cast_const());
            }
            folder?.GetUIObjectOf(window, &names, None)
        }
    }

    fn same_folder(files: &[PathBuf]) -> bool {
        let parent = files.first().and_then(|f| f.parent());
        files.iter().all(|f| f.parent() == parent)
    }

    /// The menu for a group of files.
    fn menu_for(window: HWND, files: &[PathBuf]) -> Result<IContextMenu, String> {
        let items = items(files)?;
        let menu = if same_folder(files) {
            in_folder(window, &items)
        } else {
            let lists: Vec<_> = items.iter().map(|i| i.0.cast_const()).collect();
            // SAFETY: the lists are alive until the end of the function.
            unsafe {
                SHCreateShellItemArrayFromIDLists(&lists)
                    .and_then(|a| a.BindToHandler(None, &BHID_SFUIObject))
            }
        };
        menu.map_err(|e| e.message().to_string())
    }

    /// The files as data for other programs.
    fn data_for(window: HWND, files: &[PathBuf]) -> Result<IDataObject, String> {
        if same_folder(files) {
            return in_folder(window, &items(files)?).map_err(|e| e.message().to_string());
        }
        Ok(FileList(files.iter().map(|f| plain(f)).collect()).into())
    }

    /// Files from several folders, as the list of paths that all programs understand. (The
    /// shell's own objects are for the files of one folder.)
    #[implement(IDataObject)]
    struct FileList(Vec<PathBuf>);

    const LIST_FORMAT: FORMATETC = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };

    /// The contents of the list: a header with the place of the names and whether they are
    /// UTF-16, then the names, each with a NUL, and one more NUL.
    fn list_bytes(files: &[PathBuf]) -> Vec<u8> {
        const HEADER: u32 = 20;
        let mut out = Vec::new();
        for n in [HEADER, 0, 0, 0, 1] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        for f in files {
            for unit in f.as_os_str().encode_wide().chain([0]) {
                out.extend_from_slice(&unit.to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
        out
    }

    impl IDataObject_Impl for FileList_Impl {
        fn GetData(&self, format: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
            self.QueryGetData(format).ok()?;
            let bytes = list_bytes(&self.0);
            // SAFETY: the new memory has room for all bytes. The receiver frees it.
            unsafe {
                let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
                let place = GlobalLock(memory);
                if place.is_null() {
                    return Err(E_OUTOFMEMORY.into());
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), place.cast(), bytes.len());
                let _ = GlobalUnlock(memory);
                Ok(STGMEDIUM {
                    tymed: TYMED_HGLOBAL.0 as u32,
                    u: STGMEDIUM_0 { hGlobal: memory },
                    pUnkForRelease: std::mem::ManuallyDrop::new(None),
                })
            }
        }

        fn QueryGetData(&self, format: *const FORMATETC) -> HRESULT {
            // SAFETY: a null pointer or a valid structure, by the rules of this call.
            match unsafe { format.as_ref() } {
                Some(f)
                    if f.cfFormat == LIST_FORMAT.cfFormat
                        && f.dwAspect == LIST_FORMAT.dwAspect
                        && f.tymed & LIST_FORMAT.tymed != 0 =>
                {
                    S_OK
                }
                _ => DV_E_FORMATETC,
            }
        }

        fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
            if direction != DATADIR_GET.0 as u32 {
                return Err(E_NOTIMPL.into());
            }
            // SAFETY: the call copies the formats.
            unsafe { SHCreateStdEnumFmtEtc(&[LIST_FORMAT]) }
        }

        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT {
            E_NOTIMPL
        }

        fn SetData(
            &self,
            _: *const FORMATETC,
            _: *const STGMEDIUM,
            _: BOOL,
        ) -> windows::core::Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn DAdvise(
            &self,
            _: *const FORMATETC,
            _: u32,
            _: windows::core::Ref<IAdviseSink>,
        ) -> windows::core::Result<u32> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }

        fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }

        fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
            Err(OLE_E_ADVISENOTSUPPORTED.into())
        }
    }

    /// Decides when a drag ends: with the left button's release, or without a drop when Escape
    /// or the right button is pressed.
    #[implement(IDropSource)]
    struct Source;

    impl IDropSource_Impl for Source_Impl {
        fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
            if escape.as_bool() || keys.contains(MK_RBUTTON) {
                DRAGDROP_S_CANCEL
            } else if keys.contains(MK_LBUTTON) {
                S_OK
            } else {
                DRAGDROP_S_DROP
            }
        }

        fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    pub fn drag(frame: &eframe::Frame, files: &[PathBuf]) -> Result<(), String> {
        let window = window(frame)?;
        // SAFETY: the call takes a number and returns one.
        if unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } >= 0 {
            // Released while files were unpacked.
            return Ok(());
        }
        let data = data_for(window, files)?;
        let source: IDropSource = Source.into();
        // SAFETY: called on the thread of the window, where the window library has set up OLE.
        unsafe {
            let done = SHDoDragDrop(
                Some(window),
                &data,
                &source,
                DROPEFFECT_COPY | DROPEFFECT_LINK,
            );
            // The release of the button went to the other program.
            let _ = PostMessageW(Some(window), WM_LBUTTONUP, WPARAM(0), LPARAM(0));
            done.map(|_| ()).map_err(|e| e.message().to_string())
        }
    }

    thread_local! {
        /// The menu that is open; it draws some of its entries itself.
        static OPEN: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
    }

    /// The window that owns the menu passes the messages for drawing on to it.
    unsafe extern "system" fn owner(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if matches!(
            message,
            WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
        ) {
            let open = OPEN.with(|o| o.borrow().clone());
            if let Some(menu) = open {
                let mut result = LRESULT(0);
                // SAFETY: the values are those of the message, as the menu expects them.
                unsafe {
                    if let Ok(menu) = menu.cast::<IContextMenu3>() {
                        if menu
                            .HandleMenuMsg2(message, w, l, Some(&mut result))
                            .is_ok()
                        {
                            return result;
                        }
                    } else if let Ok(menu) = menu.cast::<IContextMenu2>()
                        && menu.HandleMenuMsg(message, w, l).is_ok()
                    {
                        return result;
                    }
                }
            }
        }
        // SAFETY: the values are those this function was called with.
        unsafe { DefWindowProcW(window, message, w, l) }
    }

    /// Closes the popup menu and its window in every case.
    struct Popup {
        window: HWND,
        menu: HMENU,
    }

    impl Drop for Popup {
        fn drop(&mut self) {
            OPEN.with(|o| o.borrow_mut().take());
            // SAFETY: both were made by `menu` below and are closed only here.
            unsafe {
                let _ = DestroyMenu(self.menu);
                let _ = DestroyWindow(self.window);
            }
        }
    }

    pub fn menu(frame: &eframe::Frame, files: &[PathBuf]) -> Result<(), String> {
        const FIRST: u32 = 1;
        const LAST: u32 = 0x7FFF;
        let text = |e: windows::core::Error| e.message().to_string();

        let main = window(frame)?;
        let menu = menu_for(main, files)?;
        // SAFETY: called on the thread of the window. All handles are checked or closed by
        // `Popup`; the structures live until the calls return.
        unsafe {
            let class = w!("WedjatMenuOwner");
            // Fails harmlessly when the class is known from an earlier menu.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(owner),
                lpszClassName: class,
                ..Default::default()
            });
            let window = CreateWindowExW(
                Default::default(),
                class,
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(main),
                None,
                None,
                None,
            )
            .map_err(text)?;
            let popup = Popup {
                window,
                menu: CreatePopupMenu().map_err(text)?,
            };
            let more = if GetAsyncKeyState(i32::from(VK_SHIFT.0)) < 0 {
                CMF_EXTENDEDVERBS
            } else {
                CMF_NORMAL
            };
            menu.QueryContextMenu(popup.menu, 0, FIRST, LAST, more)
                .ok()
                .map_err(text)?;
            OPEN.with(|o| *o.borrow_mut() = Some(menu.clone()));

            let mut at = POINT::default();
            GetCursorPos(&mut at).map_err(text)?;
            // Otherwise the menu would stay open after a click elsewhere.
            let _ = SetForegroundWindow(popup.window);
            let flags = (TPM_RETURNCMD | TPM_RIGHTBUTTON).0;
            let chosen = TrackPopupMenuEx(popup.menu, flags, at.x, at.y, popup.window, None).0;
            let _ = PostMessageW(Some(popup.window), WM_NULL, WPARAM(0), LPARAM(0));
            let Some(command) = u32::try_from(chosen)
                .ok()
                .and_then(|c| c.checked_sub(FIRST))
            else {
                return Ok(());
            };
            if chosen == 0 {
                return Ok(());
            }
            let _ = SetForegroundWindow(main);
            menu.InvokeCommand(&CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd: main,
                // A number in place of a name: the position of the entry.
                lpVerb: PCSTR(command as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            })
            .map_err(text)
        }
    }
}
