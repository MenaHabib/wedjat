// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! File-hash search: each file's digests are compared with a list of wanted hashes.

use crate::text::{LineHit, TextMatch};
use sha2::Digest;
use std::collections::HashSet;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum HashAlgorithm {
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

impl HashAlgorithm {
    pub const ALL: [HashAlgorithm; 4] = [
        HashAlgorithm::Md5,
        HashAlgorithm::Sha1,
        HashAlgorithm::Sha256,
        HashAlgorithm::Sha512,
    ];

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().replace('-', "").as_str() {
            "md5" => Some(HashAlgorithm::Md5),
            "sha1" => Some(HashAlgorithm::Sha1),
            "sha256" => Some(HashAlgorithm::Sha256),
            "sha512" => Some(HashAlgorithm::Sha512),
            _ => None,
        }
    }

    /// Hex digest of `bytes`.
    pub fn digest_hex(self, bytes: &[u8]) -> String {
        match self {
            HashAlgorithm::Md5 => hex(md5::Md5::digest(bytes).as_slice()),
            HashAlgorithm::Sha1 => hex(sha1::Sha1::digest(bytes).as_slice()),
            HashAlgorithm::Sha256 => hex(sha2::Sha256::digest(bytes).as_slice()),
            HashAlgorithm::Sha512 => hex(sha2::Sha512::digest(bytes).as_slice()),
        }
    }
}

impl fmt::Display for HashAlgorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HashAlgorithm::Md5 => "MD5",
            HashAlgorithm::Sha1 => "SHA1",
            HashAlgorithm::Sha256 => "SHA256",
            HashAlgorithm::Sha512 => "SHA512",
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(char::from(DIGITS[usize::from(b >> 4)]));
        s.push(char::from(DIGITS[usize::from(b & 0xF)]));
    }
    s
}

enum State {
    Md5(md5::Md5),
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
    Sha512(Box<sha2::Sha512>),
}

impl State {
    fn new(a: HashAlgorithm) -> Self {
        match a {
            HashAlgorithm::Md5 => State::Md5(md5::Md5::new()),
            HashAlgorithm::Sha1 => State::Sha1(sha1::Sha1::new()),
            HashAlgorithm::Sha256 => State::Sha256(sha2::Sha256::new()),
            HashAlgorithm::Sha512 => State::Sha512(Box::new(sha2::Sha512::new())),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            State::Md5(h) => h.update(data),
            State::Sha1(h) => h.update(data),
            State::Sha256(h) => h.update(data),
            State::Sha512(h) => h.update(data),
        }
    }

    fn finish(self) -> String {
        match self {
            State::Md5(h) => hex(h.finalize().as_slice()),
            State::Sha1(h) => hex(h.finalize().as_slice()),
            State::Sha256(h) => hex(h.finalize().as_slice()),
            State::Sha512(h) => hex(h.finalize().as_slice()),
        }
    }
}

/// Digests being computed over data that comes in pieces.
pub struct Hasher(Vec<State>);

impl Hasher {
    pub fn update(&mut self, data: &[u8]) {
        self.0.iter_mut().for_each(|s| s.update(data));
    }
}

/// Matches files whose digest (for any configured algorithm) is in a wanted list.
#[derive(Debug, Clone)]
pub struct HashMatcher {
    wanted: HashSet<String>,
    algorithms: Vec<HashAlgorithm>,
}

impl HashMatcher {
    /// `list` holds hex digests separated by commas, whitespace or new lines.
    pub fn new(list: &str, algorithms: &[HashAlgorithm]) -> Result<Self, String> {
        let mut wanted = HashSet::new();
        for item in list.split(|c: char| c == ',' || c.is_whitespace()) {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            if !item.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("'{item}' is not a hexadecimal hash value"));
            }
            wanted.insert(item.to_ascii_lowercase());
        }
        if wanted.is_empty() {
            return Err("no hash values given".into());
        }
        if algorithms.is_empty() {
            return Err("no hash algorithms selected".into());
        }
        Ok(HashMatcher {
            wanted,
            algorithms: algorithms.to_vec(),
        })
    }

    /// Hashes `bytes` and reports the matching digests as lines (`SHA256: …`).
    pub fn find(&self, bytes: &[u8]) -> Option<TextMatch> {
        let mut h = self.hasher();
        h.update(bytes);
        self.find_hashed(h)
    }

    /// Starts hashing data that comes in pieces; see [`find_hashed`](Self::find_hashed).
    pub fn hasher(&self) -> Hasher {
        Hasher(self.algorithms.iter().map(|a| State::new(*a)).collect())
    }

    /// Reports the matching digests of the data given to `hasher`.
    pub fn find_hashed(&self, hasher: Hasher) -> Option<TextMatch> {
        let mut lines = Vec::new();
        for (i, (alg, state)) in self.algorithms.iter().zip(hasher.0).enumerate() {
            let digest = state.finish();
            if self.wanted.contains(&digest) {
                let prefix = format!("{alg}: ");
                let text = format!("{prefix}{digest}");
                lines.push(LineHit {
                    number: i as u64 + 1,
                    spans: vec![(prefix.len(), text.len())],
                    text,
                    before: Vec::new(),
                    after: Vec::new(),
                });
            }
        }
        if lines.is_empty() {
            return None;
        }
        Some(TextMatch {
            hit_count: lines.len() as u64,
            matched_lines: lines.len() as u64,
            lines,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_digests() {
        assert_eq!(
            HashAlgorithm::Md5.digest_hex(b"abc"),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            HashAlgorithm::Sha1.digest_hex(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            HashAlgorithm::Sha256.digest_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(
            HashAlgorithm::Sha512
                .digest_hex(b"abc")
                .starts_with("ddaf35a193617aba")
        );
    }

    #[test]
    fn matches_list() {
        let m = HashMatcher::new(
            "0000, 900150983CD24FB0D6963F7D28E17F72",
            &[HashAlgorithm::Md5, HashAlgorithm::Sha1],
        )
        .unwrap();
        let hit = m.find(b"abc").unwrap();
        assert_eq!(hit.lines[0].text, "MD5: 900150983cd24fb0d6963f7d28e17f72");
        assert!(m.find(b"abd").is_none());
        assert!(HashMatcher::new("zz", &[HashAlgorithm::Md5]).is_err());
        assert!(HashMatcher::new("  ", &[HashAlgorithm::Md5]).is_err());
    }
}
