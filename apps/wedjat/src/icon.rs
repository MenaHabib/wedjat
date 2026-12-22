// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Wedjat's icon: a pixel-art Eye of Horus.
//!
//! The eye is drawn three times by hand, for different sizes. A drawing is only ever enlarged by
//! whole steps, and never scaled down, so that its pixels stay sharp. Inside the app the eye is
//! shown on its own; icons outside it have a tile behind the eye.

use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Vec2};

/// 16 pixels wide, for the smallest sizes.
const EYE_16: &[&str] = &[
    "....#######.....",
    "..##.......##...",
    ".#...........##.",
    "....######......",
    "..##......##....",
    ".#....###...#...",
    "#.....###...####",
    ".#....###...#...",
    "..##......##....",
    "....######......",
    "....##.#...##...",
    "....##..#..#.#..",
    "....#....#...#..",
    "....#.....###...",
];

/// 24 pixels wide.
const EYE_24: &[&str] = &[
    "........#######.........",
    ".....####.....####......",
    "...###...........###....",
    "..##...............###..",
    ".##..................##.",
    "........................",
    ".......########.........",
    ".....###......###.......",
    "...###...###....###.....",
    "..##....#####.....##....",
    ".##.....#####......#####",
    ".##.....#####......#####",
    "..##....#####.....##....",
    "...###...###....###.....",
    ".....###......###.......",
    "......##########........",
    "......###.##............",
    "......###..##....###....",
    ".......##...##..#..##...",
    ".......##....##.##..#...",
    ".......#......##...##...",
    ".......#.......#####....",
];

/// 32 pixels wide, with the most detail.
const EYE_32: &[&str] = &[
    ".............######.............",
    "........###############.........",
    "......#######.....########......",
    "....#####..............#####....",
    "...###...................#####..",
    "..###......................####.",
    ".###.........................##.",
    ".##.....###########.............",
    "......###############...........",
    "....####....###...#####.........",
    "...###.....#####.....###........",
    "..###......#####......#########.",
    ".###.......#####.......########.",
    ".##........#####......###.......",
    ".####.......###......###........",
    "...####............###..........",
    ".....################...........",
    ".......############.............",
    "........####.##.........####....",
    "........####..##.......######...",
    "........####..###......##...##..",
    ".........###...##......##...##..",
    ".........##.....##......##..##..",
    ".........##......###.......###..",
    ".........##.......###.....###...",
    ".........#.........#########....",
    ".....................#####......",
];

const EYES: [&[&str]; 3] = [EYE_16, EYE_24, EYE_32];

/// A drawing and how many times to enlarge it, for an eye up to `pixels` wide: the most
/// detailed one that is not much smaller than the largest possible.
fn best(pixels: usize) -> (&'static [&'static str], usize) {
    let width = |eye: &[&str]| pixels / eye[0].len() * eye[0].len();
    let widest = EYES.iter().map(|e| width(e)).max().unwrap_or(0);
    let eye = EYES
        .into_iter()
        .rev()
        .find(|e| width(e) > 0 && width(e) * 4 >= widest * 3)
        .unwrap_or(EYE_16);
    (eye, (pixels / eye[0].len()).max(1))
}

/// The runs of pixels of a drawing: column, row, length.
fn runs(eye: &'static [&'static str]) -> impl Iterator<Item = (usize, usize, usize)> {
    eye.iter().enumerate().flat_map(|(y, row)| {
        let mut x = 0;
        row.as_bytes()
            .chunk_by(|a, b| a == b)
            .filter_map(move |run| {
                let from = x;
                x += run.len();
                (run[0] == b'#').then_some((from, y, run.len()))
            })
    })
}

/// Shows the eye, about `size` points wide.
pub fn eye(ui: &mut egui::Ui, size: f32, color: Color32) -> egui::Response {
    let scale = ui.ctx().pixels_per_point();
    let (eye, k) = best((size * scale).round() as usize);
    let step = k as f32 / scale;
    let drawn = Vec2::new(eye[0].len() as f32, eye.len() as f32) * step;
    let (rect, response) = ui.allocate_exact_size(drawn.max(Vec2::new(size, 0.0)), Sense::hover());
    // On whole pixels of the screen; a mesh has no softened edges.
    let snap = |v: f32| (v * scale).round() / scale;
    let from = rect.center() - drawn / 2.0;
    let from = Pos2::new(snap(from.x), snap(from.y));
    let mut mesh = egui::Mesh::default();
    for (x, y, len) in runs(eye) {
        mesh.add_colored_rect(
            Rect::from_min_size(
                from + Vec2::new(x as f32, y as f32) * step,
                Vec2::new(len as f32, 1.0) * step,
            ),
            color,
        );
    }
    ui.painter().add(mesh);
    response
}

/// The eye on a tile, for places outside the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    /// The application: gold on night blue. Windows and macOS read it from a file (see
    /// `examples/icon_files.rs`).
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    Night,
    /// The running app's window: dark on gold, easy to find on a taskbar.
    Gold,
}

/// A square icon as RGBA pixels, row by row.
pub fn tile(kind: Tile, size: usize) -> Vec<u8> {
    const GOLD: [u8; 4] = [224, 168, 37, 255];
    let (fill, edge, ink) = match kind {
        Tile::Night => ([22, 32, 56, 255], GOLD, GOLD),
        Tile::Gold => (GOLD, [150, 102, 4, 255], [27, 24, 20, 255]),
    };
    let (eye, k) = best((size * 4 / 5).max(16));
    // The smallest icon has no room for an edge.
    let has_edge = size >= 20;
    let corner = match size / k {
        0..20 => 1,
        20..30 => 2,
        _ => 3,
    };
    let mut out = vec![0; size * size * 4];
    let mut put = |x: usize, y: usize, c: [u8; 4]| {
        if x < size && y < size {
            out[(y * size + x) * 4..][..4].copy_from_slice(&c);
        }
    };
    for y in 0..size {
        for x in 0..size {
            let dx = x.min(size - 1 - x) / k;
            let dy = y.min(size - 1 - y) / k;
            if dx + dy >= corner {
                let at_edge = dx == 0 || dy == 0 || dx + dy == corner;
                put(x, y, if has_edge && at_edge { edge } else { fill });
            }
        }
    }
    let left = size.saturating_sub(eye[0].len() * k) / 2;
    let top = size.saturating_sub(eye.len() * k) / 2;
    for (x, y, len) in runs(eye) {
        for py in 0..k {
            for px in 0..len * k {
                put(left + x * k + px, top + y * k + py, ink);
            }
        }
    }
    out
}

/// A tile with the clear margin that icons have on macOS.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn tile_with_margin(kind: Tile, size: usize) -> Vec<u8> {
    let inner = size * 13 / 16;
    let margin = (size - inner) / 2;
    let small = tile(kind, inner);
    let mut out = vec![0; size * size * 4];
    for (y, row) in small.chunks_exact(inner * 4).enumerate() {
        out[((y + margin) * size + margin) * 4..][..inner * 4].copy_from_slice(row);
    }
    out
}

/// RGBA pixels of a square picture as a PNG file.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn png(pixels: &[u8], size: usize) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(
            pixels,
            size as u32,
            size as u32,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The icon of the window, which taskbars and docks show while Wedjat runs.
pub fn window() -> egui::IconData {
    #[cfg(windows)]
    {
        // See `set_window_icons`.
        egui::IconData::default()
    }
    #[cfg(target_os = "macos")]
    {
        egui::IconData {
            rgba: tile_with_margin(Tile::Gold, 512),
            width: 512,
            height: 512,
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        egui::IconData {
            rgba: tile(Tile::Gold, 64),
            width: 64,
            height: 64,
        }
    }
}

/// Gives the window its icons in the exact sizes Windows asks for: scaling one picture to them
/// would blur its pixels.
#[cfg(windows)]
pub fn set_window_icons(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, SM_CXICON, SM_CXSMICON,
        SendMessageW, WM_SETICON,
    };
    let Ok(handle) = cc.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let window = handle.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
        // SAFETY: `window` is this app's open window; the calls only read numbers.
        #[allow(unsafe_code)]
        let size = unsafe { GetSystemMetricsForDpi(metric, GetDpiForWindow(window)) };
        let Ok(pixels) = usize::try_from(size) else {
            continue;
        };
        if !(16..=512).contains(&pixels) {
            continue;
        }
        let Ok(data) = png(&tile(Tile::Gold, pixels), pixels) else {
            continue;
        };
        // SAFETY: `data` is a complete PNG picture of the given length, which the first call
        // copies. The window uses the icon until the app ends, so it is never destroyed.
        #[allow(unsafe_code)]
        unsafe {
            let icon = CreateIconFromResourceEx(
                data.as_ptr(),
                data.len() as u32,
                1,
                0x0003_0000,
                size,
                size,
                LR_DEFAULTCOLOR,
            );
            if !icon.is_null() {
                SendMessageW(window, WM_SETICON, which as usize, icon as isize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_are_complete() {
        for (eye, width) in EYES.into_iter().zip([16, 24, 32]) {
            assert!(eye.iter().all(|r| r.len() == width));
        }
    }

    #[test]
    fn drawings_are_never_scaled_down() {
        for (pixels, width, k) in [
            (16, 16, 1),
            (25, 24, 1),
            (32, 32, 1),
            (51, 24, 2),
            (64, 32, 2),
        ] {
            let (eye, times) = best(pixels);
            assert_eq!((eye[0].len(), times), (width, k), "{pixels}");
        }
    }

    #[test]
    fn tiles_of_every_size() {
        for size in 16..=256 {
            for kind in [Tile::Night, Tile::Gold] {
                let t = tile(kind, size);
                assert_eq!(t.len(), size * size * 4);
                assert_eq!(t[3], 0, "clear corner at {size}");
                assert_eq!(t[(size / 2 * size + size / 2) * 4 + 3], 255);
            }
        }
        assert_eq!(tile_with_margin(Tile::Night, 128).len(), 128 * 128 * 4);
    }
}
