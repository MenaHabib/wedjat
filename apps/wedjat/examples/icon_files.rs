// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Writes the icon files in `assets/icon` from the drawings in `src/icon.rs`. Run it after a
//! change of the drawings: `cargo run -p wedjat --example icon_files`.

#[allow(dead_code)]
#[path = "../src/icon.rs"]
mod icon;

use icon::{Tile, png, tile, tile_with_margin};

/// The picture of a Windows icon: PNG for the largest, and the older form for the others, which
/// every program can read.
fn ico_picture(size: usize) -> Result<Vec<u8>, String> {
    let pixels = tile(Tile::Night, size);
    if size >= 256 {
        return png(&pixels, size);
    }
    let mut out = Vec::new();
    // BITMAPINFOHEADER; the height counts the colours and the mask.
    for n in [40, size as u32, 2 * size as u32] {
        out.extend(n.to_le_bytes());
    }
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend([0; 24]);
    for row in pixels.chunks_exact(size * 4).rev() {
        for p in row.as_chunks::<4>().0 {
            out.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    // One bit per pixel, set where it is clear, in rows of whole 32-bit words.
    for row in pixels.chunks_exact(size * 4).rev() {
        let mut bits = vec![0u8; size.div_ceil(32) * 4];
        for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
            if p[3] == 0 {
                bits[x / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend(bits);
    }
    Ok(out)
}

fn ico() -> Result<Vec<u8>, String> {
    let sizes = [16, 20, 24, 32, 40, 48, 64, 96, 256];
    let pictures = sizes
        .iter()
        .map(|&s| ico_picture(s))
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::new();
    for n in [0, 1, sizes.len() as u16] {
        out.extend(n.to_le_bytes());
    }
    let mut at = 6 + 16 * sizes.len();
    for (size, data) in sizes.iter().zip(&pictures) {
        // 0 stands for 256.
        let side = u8::try_from(*size).unwrap_or(0);
        out.extend([side, side, 0, 0, 1, 0, 32, 0]);
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((at as u32).to_le_bytes());
        at += data.len();
    }
    out.extend(pictures.concat());
    Ok(out)
}

fn icns() -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    for (kind, size) in [
        (b"ic11", 32),
        (b"ic12", 64),
        (b"ic07", 128),
        (b"ic13", 256),
        (b"ic08", 256),
        (b"ic14", 512),
        (b"ic09", 512),
        (b"ic10", 1024),
    ] {
        let data = png(&tile_with_margin(Tile::Night, size), size)?;
        body.extend(kind);
        body.extend((data.len() as u32 + 8).to_be_bytes());
        body.extend(data);
    }
    let mut out = b"icns".to_vec();
    out.extend((body.len() as u32 + 8).to_be_bytes());
    out.extend(body);
    Ok(out)
}

fn main() -> Result<(), String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon");
    for (name, data) in [
        ("wedjat.ico", ico()?),
        ("wedjat.icns", icns()?),
        ("wedjat.png", png(&tile(Tile::Night, 256), 256)?),
        ("wedjat-window.png", png(&tile(Tile::Gold, 256), 256)?),
    ] {
        std::fs::write(dir.join(name), data).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}
