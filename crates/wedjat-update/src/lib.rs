// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Mena Nabil Habib
//
// This file is part of Wedjat. Wedjat is free software: you can redistribute
// it and/or modify it under the terms of the GNU Affero General Public License
// version 3 as published by the Free Software Foundation. Wedjat is distributed
// WITHOUT ANY WARRANTY; see the LICENSE file for details.

//! Finds, downloads and verifies new versions of Wedjat.
//!
//! Nothing here runs by itself: the app asks its user first. A check reads the public list of
//! releases and sends nothing about the user, the computer or the searches. A downloaded file is
//! only handed on when the list of digests that names it has a valid signature by Wedjat's
//! release key; that the file came from the right address is not enough.

pub mod signature;

use semver::Version;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

const RELEASES: &str = "https://api.github.com/repos/MenaHabib/wedjat/releases?per_page=30";
const FILES: &str = "https://github.com/MenaHabib/wedjat/releases/download";
const PAGES: &str = "https://github.com/MenaHabib/wedjat/releases/tag";

/// The most that is read of the list of releases, and of the digests with their signature.
const MAX_LIST: u64 = 8 * 1024 * 1024;
const MAX_DIGESTS: u64 = 256 * 1024;
/// The largest installer that is accepted.
const MAX_INSTALLER: u64 = 512 * 1024 * 1024;

/// A version newer than the running one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The names of its files.
    files: Vec<String>,
}

impl Release {
    /// The page that describes it, with all its files.
    pub fn page(&self) -> String {
        format!("{PAGES}/v{}", self.version)
    }

    /// The Windows installer for this computer's kind of processor.
    fn installer(&self) -> String {
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        format!("wedjat-{}-windows-{arch}-setup.exe", self.version)
    }

    /// Whether the release has an installer that can be verified.
    pub fn has_installer(&self) -> bool {
        let has = |name: &str| self.files.iter().any(|f| f == name);
        has(&self.installer()) && has("SHA256SUMS") && has("SHA256SUMS.asc")
    }
}

#[derive(serde::Deserialize)]
struct Listed {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(serde::Deserialize)]
struct Asset {
    name: String,
}

/// The newest version in a list of releases that is newer than `current`. Trial versions, such
/// as `1.0.0-beta.2`, are only offered to users of trial versions.
fn newest(list: &str, current: &Version) -> Result<Option<Release>, String> {
    let listed: Vec<Listed> =
        serde_json::from_str(list).map_err(|_| "the list of versions cannot be read")?;
    Ok(listed
        .into_iter()
        .filter(|l| !l.draft)
        .filter_map(|l| {
            let version = Version::parse(l.tag_name.strip_prefix('v')?).ok()?;
            let wanted = version > *current
                && version.build.is_empty()
                && (version.pre.is_empty() || !current.pre.is_empty());
            wanted.then(|| Release {
                version,
                files: l.assets.into_iter().map(|a| a.name).collect(),
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version)))
}

/// Asks for a version newer than `current` (`None`: there is none).
pub fn check(current: &str) -> Result<Option<Release>, String> {
    let current = Version::parse(current).map_err(|e| e.to_string())?;
    let agent = agent(Duration::from_secs(30));
    let list = text(&agent, RELEASES, MAX_LIST)?;
    newest(&list, &current)
}

/// How far a download is.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicU64,
    /// 0 when not known.
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

/// Downloads the installer of `release` into `folder` and verifies it. The file is only kept,
/// and its path returned, when everything is right.
pub fn download(release: &Release, folder: &Path, progress: &Progress) -> Result<PathBuf, String> {
    let address = |name: &str| format!("{FILES}/v{}/{name}", release.version);
    let name = release.installer();
    let agent_ = agent(Duration::from_secs(30));
    let digests = text(&agent_, &address("SHA256SUMS"), MAX_DIGESTS)?;
    let signed = text(&agent_, &address("SHA256SUMS.asc"), MAX_DIGESTS)?;
    let wanted = signed_digest(&digests, &signed, &name, &signature::RELEASE_KEY)?;

    let mut answer = agent(Duration::from_secs(60 * 60))
        .get(&address(&name))
        .call()
        .map_err(|e| describe(&e))?;
    let size = answer.body().content_length().unwrap_or(0);
    progress.total.store(size, Ordering::Relaxed);
    let target = folder.join(&name);
    let mut body = answer.body_mut().as_reader();
    save(&mut body, &target, &wanted, progress).inspect_err(|_| {
        let _ = std::fs::remove_file(&target);
    })?;
    Ok(target)
}

/// The digest of the file `name` in a list of digests, if the list is signed with `key`. As the
/// names hold the version, an older release cannot be passed off as a new one.
fn signed_digest(
    digests: &str,
    signed: &str,
    name: &str,
    key: &[u8; 32],
) -> Result<String, String> {
    signature::verify(digests.as_bytes(), signed, key)
        .map_err(|e| format!("the new version was refused: {e}"))?;
    digests
        .lines()
        .filter_map(|l| l.split_once("  "))
        .find(|(digest, file)| *file == name && digest.len() == 64)
        .map(|(digest, _)| digest.to_ascii_lowercase())
        .ok_or_else(|| format!("the new version was refused: {name} is not signed"))
}

/// Writes what `from` gives to a new file, whose digest has to be `wanted`.
fn save(
    from: &mut dyn Read,
    target: &Path,
    wanted: &str,
    progress: &Progress,
) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("the download failed: {e}");
    let mut file = std::fs::File::create(target).map_err(failed)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let n = from.read(&mut buffer).map_err(failed)?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > MAX_INSTALLER {
            return Err("the new version was refused: the file is too large".into());
        }
        digest.update(&buffer[..n]);
        file.write_all(&buffer[..n]).map_err(failed)?;
        progress.done.store(done, Ordering::Relaxed);
    }
    file.sync_all().map_err(failed)?;
    let found: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if found != wanted {
        return Err("the new version was refused: the file is damaged or was changed".into());
    }
    Ok(())
}

fn agent(limit: Duration) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier);
    #[cfg(any(windows, target_os = "macos"))]
    let tls = tls.provider(ureq::tls::TlsProvider::NativeTls);
    #[cfg(not(any(windows, target_os = "macos")))]
    let tls = tls.unversioned_rustls_crypto_provider(std::sync::Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ));
    ureq::Agent::config_builder()
        .tls_config(tls.build())
        .https_only(true)
        .user_agent("Wedjat")
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(Some(limit))
        .build()
        .into()
}

fn text(agent: &ureq::Agent, address: &str, limit: u64) -> Result<String, String> {
    let mut answer = agent.get(address).call().map_err(|e| describe(&e))?;
    answer
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .map_err(|e| describe(&e))
}

fn describe(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(403 | 429) => {
            "GitHub does not answer more questions from this network for now; try again later"
                .into()
        }
        ureq::Error::StatusCode(n) => format!("GitHub answered with error {n}"),
        e => format!("GitHub could not be reached: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(tags: &[&str], current: &str) -> Option<String> {
        let list: Vec<_> = tags
            .iter()
            .map(|t| serde_json::json!({"tag_name": t, "draft": false, "assets": []}))
            .collect();
        let list = serde_json::to_string(&list).unwrap();
        newest(&list, &Version::parse(current).unwrap())
            .unwrap()
            .map(|r| r.version.to_string())
    }

    #[test]
    fn only_newer_versions_are_offered() {
        let all = ["v1.0.0-beta.2", "v1.0.0-beta.10", "v1.0.0-beta.9", "v0.9.0"];
        assert_eq!(offered(&all, "1.0.0-beta.2").unwrap(), "1.0.0-beta.10");
        assert_eq!(offered(&all, "1.0.0-beta.10"), None);
        assert_eq!(offered(&all, "1.0.0"), None);
        // A final version comes after its trial versions.
        let all = ["v1.0.0", "v1.1.0-beta.1", "v1.0.0-beta.3"];
        assert_eq!(offered(&all, "1.0.0-beta.3").unwrap(), "1.1.0-beta.1");
        // Users of a final version don't hear of trial versions.
        assert_eq!(offered(&all, "1.0.0"), None);
        assert_eq!(
            offered(&["v1.0.1", "v2.0.0-rc.1"], "1.0.0").unwrap(),
            "1.0.1"
        );
    }

    #[test]
    fn strange_lists_are_no_trouble() {
        for tag in [
            "1.0.0",
            "vv2.0.0",
            "v2",
            "v2.0.0/../x",
            "v2.0.0+x",
            "latest",
            "",
        ] {
            assert_eq!(offered(&[tag], "0.1.0"), None, "{tag}");
        }
        let v = Version::new(1, 0, 0);
        assert!(newest("{\"message\": \"no\"}", &v).is_err());
        assert_eq!(newest("[]", &v).unwrap(), None);
        let draft = r#"[{"tag_name": "v9.0.0", "draft": true}]"#;
        assert_eq!(newest(draft, &v).unwrap(), None);
    }

    #[test]
    fn digests_have_to_be_signed_and_of_the_right_version() {
        let digests = include_str!("../tests-data/SHA256SUMS");
        let signed = include_str!("../tests-data/SHA256SUMS.asc");
        let digest =
            |text: &str, name: &str| signed_digest(text, signed, name, &signature::RELEASE_KEY);
        let name = "wedjat-1.0.0-beta.1-windows-x64-setup.exe";
        assert!(
            digest(digests, name)
                .unwrap()
                .starts_with("f14df7b463faaac1")
        );
        // The same signed list offered as another version.
        let other = "wedjat-9.0.0-windows-x64-setup.exe";
        assert!(digest(digests, other).unwrap_err().contains("not signed"));
        let changed = digests.replace("f14df7", "f14df8");
        assert!(digest(&changed, name).unwrap_err().contains("not valid"));
    }

    /// Fetches a real release over the network: `cargo test -p wedjat-update -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn a_real_release_is_found_and_verified() {
        let found = check("1.0.0-beta.0").unwrap().expect("a newer version");
        assert!(found.version > Version::parse("1.0.0-beta.0").unwrap());
        assert!(found.has_installer());
        assert_eq!(check("9999.0.0").unwrap(), None);
        let dir = tempfile::tempdir().unwrap();
        let progress = Progress::default();
        let file = download(&found, dir.path(), &progress).unwrap();
        let size = std::fs::metadata(&file).unwrap().len();
        assert!(size > 10_000_000);
        assert_eq!(progress.done.load(Ordering::Relaxed), size);
        // A file that is not among the signed ones.
        let other = Release {
            version: Version::parse("1.0.0-beta.0").unwrap(),
            files: Vec::new(),
        };
        assert!(download(&other, dir.path(), &progress).is_err());
    }

    #[test]
    fn files_are_only_accepted_with_their_digest() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("setup.exe");
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let progress = Progress::default();
        save(&mut &b"abc"[..], &target, good, &progress).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"abc");
        assert_eq!(progress.done.load(Ordering::Relaxed), 3);
        let e = save(&mut &b"abd"[..], &target, good, &progress).unwrap_err();
        assert!(e.contains("changed"));
        progress.cancel.store(true, Ordering::Relaxed);
        assert!(save(&mut &b"abc"[..], &target, good, &progress).is_err());
    }
}
