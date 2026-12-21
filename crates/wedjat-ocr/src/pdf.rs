// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! The pictures scanned PDF pages are made of, in a form Tesseract can read: JPEG and
//! JPEG 2000 as they are, compressed pixel data as PNG, and fax-compressed (CCITT) black and
//! white scans wrapped in a TIFF file. JBIG2 pictures are not supported.

use lopdf::{Dictionary, Document, Object};
use std::io::Read;

/// A picture taken from a PDF page.
#[derive(Debug, Clone)]
pub struct PageImage {
    /// 1-based page number.
    pub page: u32,
    /// File type for Tesseract: `jpg`, `jp2`, `png` or `tif`.
    pub ext: &'static str,
    pub data: Vec<u8>,
}

/// Pictures smaller than this (in pixels, either side) are logos or decorations, not pages.
const MIN_SIDE: i64 = 200;

/// The page pictures of a PDF, page by page, up to `max_pages` pages.
pub fn page_images(bytes: &[u8], max_pages: usize) -> Result<Vec<PageImage>, String> {
    let doc = Document::load_mem(bytes).map_err(|e| format!("cannot read the PDF: {e}"))?;
    let mut out = Vec::new();
    for (number, page_id) in doc.get_pages().into_iter().take(max_pages) {
        let Ok(images) = doc.get_page_images(page_id) else {
            continue;
        };
        for img in images {
            if img.width < MIN_SIDE || img.height < MIN_SIDE {
                continue;
            }
            if let Some((ext, data)) = convert(&img) {
                out.push(PageImage {
                    page: number,
                    ext,
                    data,
                });
            }
        }
    }
    Ok(out)
}

fn param<'a>(dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    // DecodeParms is a dictionary, or an array with one entry per filter.
    let parms = dict.get(b"DecodeParms").or_else(|_| dict.get(b"DP")).ok()?;
    let d = match parms {
        Object::Dictionary(d) => d,
        Object::Array(a) => a.iter().rev().find_map(|o| o.as_dict().ok())?,
        _ => return None,
    };
    d.get(key).ok()
}

fn int_param(dict: &Dictionary, key: &[u8], default: i64) -> i64 {
    param(dict, key)
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(default)
}

fn convert(img: &lopdf::xobject::PdfImage<'_>) -> Option<(&'static str, Vec<u8>)> {
    let filters: Vec<String> = img.filters.clone().unwrap_or_default();
    let mut data = img.content.to_vec();
    let mut rest: &[String] = &filters;
    // Undo general-purpose compression first.
    while let Some(first) = rest.first() {
        if first == "FlateDecode" || first == "Fl" {
            data = inflate(&data)?;
            rest = &rest[1..];
        } else {
            break;
        }
    }
    let dict = img.origin_dict;
    if dict.get(b"ImageMask").ok().and_then(|o| o.as_bool().ok()) == Some(true) {
        return None;
    }
    match rest.first().map(String::as_str) {
        Some("DCTDecode" | "DCT") => Some(("jpg", data)),
        Some("JPXDecode") => Some(("jp2", data)),
        Some("CCITTFaxDecode" | "CCF") => {
            Some(("tif", ccitt_tiff(dict, img.width, img.height, &data)?))
        }
        None => raw_png(img, dict, data),
        _ => None,
    }
}

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

/// Reverses PNG row filters (PDF predictors 10–15).
fn unpredict(data: &[u8], row_bytes: usize, pixel_bytes: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    let mut prev = vec![0u8; row_bytes];
    for chunk in data.chunks(row_bytes + 1) {
        if chunk.len() < row_bytes + 1 {
            break;
        }
        let (kind, row) = (chunk[0], &chunk[1..]);
        let mut cur = row.to_vec();
        for i in 0..row_bytes {
            let left = if i >= pixel_bytes {
                cur[i - pixel_bytes]
            } else {
                0
            };
            let up = prev[i];
            let up_left = if i >= pixel_bytes {
                prev[i - pixel_bytes]
            } else {
                0
            };
            cur[i] = match kind {
                0 => cur[i],
                1 => cur[i].wrapping_add(left),
                2 => cur[i].wrapping_add(up),
                3 => cur[i].wrapping_add(((u16::from(left) + u16::from(up)) / 2) as u8),
                4 => {
                    let p = i16::from(left) + i16::from(up) - i16::from(up_left);
                    let (pa, pb, pc) = (
                        (p - i16::from(left)).abs(),
                        (p - i16::from(up)).abs(),
                        (p - i16::from(up_left)).abs(),
                    );
                    let pred = if pa <= pb && pa <= pc {
                        left
                    } else if pb <= pc {
                        up
                    } else {
                        up_left
                    };
                    cur[i].wrapping_add(pred)
                }
                _ => return None,
            };
        }
        out.extend_from_slice(&cur);
        prev = cur;
    }
    Some(out)
}

/// Uncompressed (or Flate-compressed) pixels as a PNG file.
fn raw_png(
    img: &lopdf::xobject::PdfImage<'_>,
    dict: &Dictionary,
    mut data: Vec<u8>,
) -> Option<(&'static str, Vec<u8>)> {
    let (w, h) = (
        u32::try_from(img.width).ok()?,
        u32::try_from(img.height).ok()?,
    );
    let bpc = img.bits_per_component.unwrap_or(8);
    let space = img.color_space.clone().unwrap_or_default();
    let components: usize = match space.as_str() {
        "DeviceRGB" | "CalRGB" => 3,
        "DeviceCMYK" => 4,
        "DeviceGray" | "CalGray" => 1,
        // ICC-based: guess from the amount of data.
        _ => {
            let pixels = (w as usize) * (h as usize);
            if bpc == 8 && data.len() >= pixels * 3 {
                3
            } else {
                1
            }
        }
    };
    let predictor = int_param(dict, b"Predictor", 1);
    let row_bytes = (w as usize * components * bpc as usize).div_ceil(8);
    if predictor >= 10 {
        data = unpredict(
            &data,
            row_bytes,
            (components * bpc as usize).div_ceil(8).max(1),
        )?;
    }
    let invert = dict
        .get(b"Decode")
        .ok()
        .and_then(|o| o.as_array().ok())
        .and_then(|a| a.first())
        .and_then(|o| {
            o.as_float()
                .ok()
                .or_else(|| o.as_i64().ok().map(|i| i as f32))
        })
        == Some(1.0);
    let png = match (bpc, components) {
        (8, 1) => {
            let mut px = data.get(..(w * h) as usize)?.to_vec();
            if invert {
                px.iter_mut().for_each(|p| *p = 255 - *p);
            }
            encode(image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(
                w, h, px,
            )?))
        }
        (8, 3) => {
            let px = data.get(..(w * h * 3) as usize)?.to_vec();
            encode(image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(
                w, h, px,
            )?))
        }
        (8, 4) => {
            let px: Vec<u8> = data
                .get(..(w * h * 4) as usize)?
                .chunks(4)
                .flat_map(|c| {
                    let k = 255 - u16::from(c[3]);
                    [c[0], c[1], c[2]].map(|v| ((255 - u16::from(v)) * k / 255) as u8)
                })
                .collect();
            encode(image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(
                w, h, px,
            )?))
        }
        (1, 1) => {
            let stride = (w as usize).div_ceil(8);
            let mut px = Vec::with_capacity((w * h) as usize);
            for y in 0..h as usize {
                let row = data.get(y * stride..(y + 1) * stride)?;
                for x in 0..w as usize {
                    let bit = (row[x / 8] >> (7 - (x % 8))) & 1;
                    // DeviceGray: 0 is black unless the Decode array inverts it.
                    let white = (bit == 1) != invert;
                    px.push(if white { 255 } else { 0 });
                }
            }
            encode(image::DynamicImage::ImageLuma8(image::GrayImage::from_raw(
                w, h, px,
            )?))
        }
        _ => None,
    }?;
    Some(("png", png))
}

fn encode(img: image::DynamicImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Wraps CCITT fax data in a minimal TIFF file.
fn ccitt_tiff(dict: &Dictionary, width: i64, height: i64, data: &[u8]) -> Option<Vec<u8>> {
    let k = int_param(dict, b"K", 0);
    let columns = int_param(dict, b"Columns", width);
    let rows = match int_param(dict, b"Rows", height) {
        r if r > 0 => r,
        _ => height,
    };
    let black_is_1 = param(dict, b"BlackIs1").and_then(|o| o.as_bool().ok()) == Some(true);
    let byte_align = param(dict, b"EncodedByteAlign").and_then(|o| o.as_bool().ok()) == Some(true);
    let (compression, t4_options): (u16, Option<u32>) = if k < 0 {
        (4, None)
    } else {
        let mut opts = if k > 0 { 1 } else { 0 };
        if byte_align {
            opts |= 4;
        }
        (3, Some(opts))
    };
    // The fax code describes white and black runs; TIFF readers draw them right with
    // "white is zero". The picture is shown inverted only when BlackIs1 and the Decode array
    // disagree.
    let decode_inverted = dict
        .get(b"Decode")
        .ok()
        .and_then(|o| o.as_array().ok())
        .and_then(|a| a.first())
        .and_then(|o| {
            o.as_i64()
                .ok()
                .map(|i| i as f32)
                .or_else(|| o.as_float().ok())
        })
        == Some(1.0);
    let photometric: u16 = if black_is_1 != decode_inverted { 1 } else { 0 };
    let w = u32::try_from(columns).ok()?;
    let h = u32::try_from(rows).ok()?;
    let len = u32::try_from(data.len()).ok()?;
    let mut entries: Vec<(u16, u16, u32)> = vec![
        (256, 4, w),
        (257, 4, h),
        (258, 3, 1),
        (259, 3, u32::from(compression)),
        (262, 3, u32::from(photometric)),
        (273, 4, 0), // strip offset, filled in below
        (277, 3, 1),
        (278, 4, h),
        (279, 4, len),
    ];
    if let Some(o) = t4_options {
        entries.push((292, 4, o));
    }
    let ifd_offset: u32 = 8;
    let ifd_len = 2 + entries.len() as u32 * 12 + 4;
    let data_offset = ifd_offset + ifd_len;
    for e in &mut entries {
        if e.0 == 273 {
            e.2 = data_offset;
        }
    }
    let mut out = Vec::with_capacity(data_offset as usize + data.len());
    out.extend_from_slice(b"II*\0");
    out.extend_from_slice(&ifd_offset.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (tag, ty, value) in &entries {
        out.extend_from_slice(&tag.to_le_bytes());
        out.extend_from_slice(&ty.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        if *ty == 3 {
            out.extend_from_slice(&(*value as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
        } else {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(data);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_predictor_rows() {
        // Two rows of 3 one-byte pixels: "Sub" then "Up".
        let data = [1, 10, 5, 5, 2, 1, 1, 1];
        assert_eq!(
            unpredict(&data, 3, 1).unwrap(),
            vec![10, 15, 20, 11, 16, 21]
        );
    }

    #[test]
    fn tiff_wrapper_layout() {
        let mut d = Dictionary::new();
        d.set(
            "DecodeParms",
            Object::Dictionary({
                let mut p = Dictionary::new();
                p.set("K", Object::Integer(-1));
                p.set("Columns", Object::Integer(1700));
                p
            }),
        );
        let t = ccitt_tiff(&d, 1700, 2200, &[1, 2, 3]).unwrap();
        assert_eq!(&t[..4], b"II*\0");
        assert_eq!(&t[t.len() - 3..], &[1, 2, 3]);
    }
}
