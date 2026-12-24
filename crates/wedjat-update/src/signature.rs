// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Checks OpenPGP signatures made with Wedjat's release key, and no others.
//!
//! This is on purpose not a general OpenPGP reader. It accepts one kind of signature: detached,
//! version 4, of a file as it is, by one Ed25519 key, with SHA-256 or SHA-512. Everything else is
//! refused.

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256, Sha512};

/// The public part of the release key, whose fingerprint is
/// `CF08 1BC7 6573 C725 96D4  0EB9 7B4B 1E5C 8BA9 F599` (see `docs/release-signing-key.asc`).
pub const RELEASE_KEY: [u8; 32] = [
    0x9d, 0x3c, 0x8f, 0xa2, 0x63, 0x22, 0xb1, 0x15, 0x41, 0xbf, 0x98, 0x0d, 0xc1, 0x0e, 0xfc, 0x9c,
    0xbe, 0x25, 0xf7, 0xc7, 0x77, 0x22, 0x8c, 0x22, 0x7b, 0x93, 0xac, 0x9a, 0xd1, 0xbe, 0xce, 0x5c,
];

const NO_SIGNATURE: &str = "the signature cannot be read";

/// Whether `armored` is a valid signature of `data` by `key`.
pub fn verify(data: &[u8], armored: &str, key: &[u8; 32]) -> Result<(), String> {
    let raw = unarmor(armored).ok_or(NO_SIGNATURE)?;
    let s = parse(&raw).ok_or(NO_SIGNATURE)?;
    // What was signed: the file, the first part of the signature itself, and the size of that.
    let size = u32::try_from(s.hashed.len()).map_err(|_| NO_SIGNATURE)?;
    let parts = [data, s.hashed, &[4, 0xFF], &size.to_be_bytes()];
    let digest: Vec<u8> = match s.algorithm {
        8 => {
            let mut h = Sha256::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        }
        10 => {
            let mut h = Sha512::new();
            parts.iter().for_each(|p| h.update(p));
            h.finalize().to_vec()
        }
        _ => return Err("the signature uses an unknown digest".into()),
    };
    VerifyingKey::from_bytes(key)
        .and_then(|k| k.verify_strict(&digest, &Signature::from_bytes(&s.signature)))
        .map_err(|_| "the signature is not valid".to_string())
}

/// The bytes in an armored signature.
fn unarmor(text: &str) -> Option<Vec<u8>> {
    let mut lines = text.lines().map(str::trim_end);
    lines.find(|l| *l == "-----BEGIN PGP SIGNATURE-----")?;
    // Headers, then an empty line.
    lines.find(|l| l.is_empty())?;
    let mut body = String::new();
    loop {
        let line = lines.next()?;
        if line.starts_with('=') || line == "-----END PGP SIGNATURE-----" {
            break;
        }
        body.push_str(line);
    }
    from_base64(&body)
}

fn from_base64(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut held, mut bits) = (0u32, 0);
    for b in text.bytes() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(out)
}

struct Parsed<'a> {
    /// The digest's number.
    algorithm: u8,
    /// The part of the signature that is itself signed.
    hashed: &'a [u8],
    signature: [u8; 64],
}

fn take<'a>(rest: &mut &'a [u8], size: usize) -> Option<&'a [u8]> {
    let (a, b) = rest.split_at_checked(size)?;
    *rest = b;
    Some(a)
}

fn number(rest: &mut &[u8], bytes: usize) -> Option<usize> {
    let n = take(rest, bytes)?;
    Some(n.iter().fold(0, |sum, b| sum << 8 | usize::from(*b)))
}

fn parse(raw: &[u8]) -> Option<Parsed<'_>> {
    let mut rest = raw;
    // One packet of kind 2 (a signature), in the old or the new notation, and nothing else.
    let size = match number(&mut rest, 1)? {
        0x88 => number(&mut rest, 1)?,
        0x89 => number(&mut rest, 2)?,
        0xC2 => number(&mut rest, 1).filter(|n| *n < 192)?,
        _ => return None,
    };
    if rest.len() != size {
        return None;
    }
    let body = rest;
    // Version 4, of a binary file, by an EdDSA key (Ed25519 as GnuPG writes it).
    let [4, 0x00, 22, algorithm] = *take(&mut rest, 4)? else {
        return None;
    };
    let about = number(&mut rest, 2)?;
    take(&mut rest, about)?;
    let hashed = &body[..6 + about];
    // Remarks that are not signed, and the first two bytes of the digest.
    let remarks = number(&mut rest, 2)?;
    take(&mut rest, remarks + 2)?;
    let mut signature = [0; 64];
    for half in signature.as_chunks_mut::<32>().0 {
        // A number without its leading zeros.
        let bits = number(&mut rest, 2)?;
        let value = take(&mut rest, bits.div_ceil(8))?;
        let start = 32usize.checked_sub(value.len())?;
        half[start..].copy_from_slice(value);
    }
    rest.is_empty().then_some(Parsed {
        algorithm,
        hashed,
        signature,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMS: &[u8] = include_bytes!("../tests-data/SHA256SUMS");
    const SIGNATURE: &str = include_str!("../tests-data/SHA256SUMS.asc");

    #[test]
    fn the_key_is_the_published_one() {
        let text = include_str!("../../../docs/release-signing-key.asc");
        let text = text.replace("PUBLIC KEY BLOCK", "SIGNATURE");
        let raw = unarmor(&text).unwrap();
        // The curve Ed25519, then the key as a number of 263 bits that starts with 0x40.
        let curve = [0x09, 0x2B, 6, 1, 4, 1, 0xDA, 0x47, 0x0F, 1, 1, 7, 0x40];
        let at = raw.windows(curve.len()).position(|w| w == curve).unwrap() + curve.len();
        assert_eq!(raw[at..at + 32], RELEASE_KEY);
    }

    #[test]
    fn a_release_is_accepted() {
        verify(SUMS, SIGNATURE, &RELEASE_KEY).unwrap();
        // Line ends of another system don't matter in the signature.
        verify(SUMS, &SIGNATURE.replace('\n', "\r\n"), &RELEASE_KEY).unwrap();
    }

    #[test]
    fn any_change_is_refused() {
        // All places in the first line, then some of the others.
        for i in (0..110).step_by(3).chain((110..SUMS.len()).step_by(41)) {
            let mut changed = SUMS.to_vec();
            changed[i] ^= 1;
            assert!(verify(&changed, SIGNATURE, &RELEASE_KEY).is_err(), "{i}");
        }
        assert!(verify(&SUMS[1..], SIGNATURE, &RELEASE_KEY).is_err());
        let mut other = RELEASE_KEY;
        other[3] ^= 4;
        assert!(verify(SUMS, SIGNATURE, &other).is_err());
        // A bit of every byte of the signature, but for the parts that are not signed.
        let raw = unarmor(SIGNATURE).unwrap();
        let mut free = 0;
        for i in 0..raw.len() {
            let mut changed = raw.clone();
            changed[i] ^= 1 << (i % 8);
            let accepted = parse(&changed).is_some_and(|s| {
                let mut h = Sha512::new();
                h.update(SUMS);
                h.update(s.hashed);
                h.update([4, 0xFF]);
                h.update((s.hashed.len() as u32).to_be_bytes());
                s.algorithm == 10
                    && VerifyingKey::from_bytes(&RELEASE_KEY)
                        .unwrap()
                        .verify_strict(&h.finalize(), &Signature::from_bytes(&s.signature))
                        .is_ok()
            });
            free += usize::from(accepted);
        }
        // The key's number (10 bytes) and the digest's first two bytes only help to find the key.
        assert!(free <= 12 + 2, "{free}");
    }

    #[test]
    fn rubbish_is_refused() {
        for text in [
            "",
            "x",
            "-----BEGIN PGP SIGNATURE-----",
            "-----BEGIN PGP SIGNATURE-----\n\n",
        ] {
            assert!(verify(SUMS, text, &RELEASE_KEY).is_err());
        }
        let raw = unarmor(SIGNATURE).unwrap();
        for size in 0..raw.len() {
            assert!(parse(&raw[..size]).is_none());
        }
        let twice = [raw.clone(), raw].concat();
        assert!(parse(&twice).is_none());
    }
}
