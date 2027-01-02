// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GitLab Windows builds use a signed, single-file feed per architecture and channel.
//! No URLs or local paths are accepted from the network.

use crate::build_info::Channel;
use crate::update::{Release, UpdateError, Version};
use crate::update_sig::{SigError, verify_with};

const REGISTRY: &str = "https://gitlab.tomcom.de/api/v4/projects/665/packages/generic";
const STABLE: &str = include_str!("../../../packaging/windows/stable.pub");
const NIGHTLY: &str = include_str!("../../../packaging/windows/nightly.pub");

fn source(channel: Channel) -> (&'static str, &'static str) {
    match channel {
        Channel::Nightly => ("nightly", NIGHTLY.trim()),
        Channel::Stable | Channel::Rc => ("stable", STABLE.trim()),
    }
}

/// Also used when rechecking a download left over from an earlier session.
pub(crate) fn verify(
    data: &[u8],
    signature: &str,
    asset: &str,
    version: &str,
) -> Result<(), SigError> {
    let channel = Version::parse(version).ok_or(SigError::Mismatch)?.channel();
    verify_with(&[source(channel).1], data, signature, asset, version)
}

pub(crate) fn check(channel: Channel, current: &Version) -> Result<Option<Release>, UpdateError> {
    let (kind, key) = source(channel);
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let package = format!("arke-windows-{kind}-{arch}");
    let url = format!("{REGISTRY}/{package}-feed/1.0.0/latest.txt");
    let feed = crate::platform::http::get_text(&url, &["Cache-Control: no-cache"])?;
    parse(
        &feed,
        &package,
        key,
        current,
        &crate::update::asset_suffix(),
    )
}

fn parse(
    feed: &str,
    package: &str,
    key: &str,
    current: &Version,
    suffix: &str,
) -> Result<Option<Release>, UpdateError> {
    let bad = || UpdateError::BadSignature;
    let (line, signature) = feed.split_once('\n').ok_or_else(bad)?;
    if line.len() > 128 {
        return Err(bad());
    }
    let fields = line.split(' ').collect::<Vec<_>>();
    let [version, build, portable, setup] = fields.as_slice() else {
        return Err(bad());
    };
    verify_with(&[key], line.as_bytes(), signature, package, version).map_err(|_| bad())?;
    let number = Version::parse(version).ok_or_else(bad)?;
    let build = build.parse::<u64>().map_err(|_| bad())?;
    if !version
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        || !package.starts_with(&format!("arke-windows-{}-", source(number.channel()).0))
        || number.channel() == Channel::Rc
        || (number.channel() == Channel::Nightly
            && !version.ends_with(&format!("-nightly.{build}")))
        || build == 0
    {
        return Err(bad());
    }
    if number <= *current {
        return Ok(None);
    }
    let size = if suffix.ends_with("-setup.exe") {
        setup
    } else {
        portable
    };
    let exe_name = format!("arke-{version}{suffix}");
    let exe_url = format!("{REGISTRY}/{package}/0.0.{build}/{exe_name}");
    Ok(Some(Release {
        version: (*version).to_owned(),
        sig_url: format!("{exe_url}.minisig"),
        exe_url,
        exe_name,
        size: size.parse().map_err(|_| bad())?,
        notes: String::new(),
        page: "https://gitlab.tomcom.de/paule/Arke/-/packages".into(),
    }))
}

/// Recheck the origin and both asset names before opening a file or making a request.
pub(crate) fn valid_source(release: &Release, suffix: &str) -> bool {
    let Some(version) = Version::parse(&release.version) else {
        return false;
    };
    let kind = source(version.channel()).0;
    let arch = if suffix.starts_with("-arm64") {
        "arm64"
    } else {
        "x64"
    };
    let prefix = format!("{REGISTRY}/arke-windows-{kind}-{arch}/0.0.");
    let Some((build, asset)) = release
        .exe_url
        .strip_prefix(&prefix)
        .and_then(|s| s.split_once('/'))
    else {
        return false;
    };
    build.parse::<u64>().is_ok_and(|n| n > 0)
        && release
            .version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        && asset == format!("arke-{}{suffix}", release.version)
        && asset == release.exe_name
        && release.sig_url == format!("{}.minisig", release.exe_url)
}

/// WinRust's hourly task may prepare an update while the per-user app is closed.
/// Only the running app decides when to install. Never take residency or ask for UAC here.
#[cfg(windows)]
pub(crate) fn prefetch() -> std::process::ExitCode {
    if !crate::build_info::GITLAB_WINDOWS
        || arke_platform::windows::elevation::is_elevated()
        || !crate::update::installed_by_setup()
        || crate::instance::resident_exists()
        || crate::platform::sys::connection_metered()
    {
        return std::process::ExitCode::SUCCESS;
    }
    let _ = crate::platform::sys::set_thread_background_priority();
    match stage() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[cfg(windows)]
fn stage() -> Result<(), UpdateError> {
    use crate::{instance, paths, update};
    use std::fs;
    let Some(path) = paths::settings_file() else {
        return Ok(());
    };
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let Some(settings) = preferences(&bytes) else {
        return Ok(());
    };
    let Some(release) = update::check(settings.update_channel())? else {
        return Ok(());
    };
    let dir = update::updates_dir().ok_or(UpdateError::NoUpdatesDir)?;
    let target = dir.join(&release.exe_name);
    if target.exists()
        || dir.join(format!("{}.failed", release.exe_name)).exists()
        || instance::resident_exists()
    {
        return Ok(());
    }
    fs::create_dir_all(&dir)?;
    // Isolate the partial download from an interactive launch. The complete file is
    // exposed last and Arke checks the signature again before accepting it.
    let temp = tempfile::tempdir_in(&dir)?;
    let file = update::download_to(temp.path(), &release, &mut |_, _| true)?;
    if !instance::resident_exists() && !target.exists() && fs::read(path)? == bytes {
        fs::rename(
            update::signature_path(&file),
            update::signature_path(&target),
        )?;
        fs::rename(file, target)?;
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn preferences(bytes: &[u8]) -> Option<crate::settings::Settings> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    // The full settings reader recovers malformed values with defaults. A helper
    // without UI should only act on an explicit, readable preference.
    if !value.get("update_auto")?.as_bool()? {
        return None;
    }
    serde_json::from_value(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update_sig::tests::TestKey;

    #[test]
    fn prefetch_requires_a_readable_opt_in() {
        for text in [
            b"{}".as_slice(),
            br#"{"update_auto":false}"#,
            br#"{"update_auto":"yes"}"#,
            b"{",
        ] {
            assert!(preferences(text).is_none());
        }
        let settings =
            preferences(br#"{"update_auto":true,"update_channel_choice":"nightly"}"#).unwrap();
        assert_eq!(settings.update_channel(), Channel::Nightly);
    }

    #[test]
    fn signed_feed_binds_channel_architecture_and_build() {
        let key = TestKey::new();
        let package = "arke-windows-nightly-arm64";
        let version = "0.16.0-nightly.23";
        let line = format!("{version} 23 120 90");
        let feed = format!("{line}\n{}", key.sign(line.as_bytes(), package, version));
        let current = Version::parse("0.16.0-nightly.9").unwrap();
        let public = key.public();
        let setup = parse(&feed, package, &public, &current, "-arm64-setup.exe")
            .unwrap()
            .unwrap();
        assert_eq!(setup.size, 90);
        let suffix = "-arm64-setup.exe";
        assert!(valid_source(&setup, suffix));
        assert!(!valid_source(&setup, "-setup.exe"));
        let mut other = setup.clone();
        other.sig_url = "https://example.org/signature".into();
        assert!(!valid_source(&other, suffix));
        other.exe_url = setup.exe_url.replace("gitlab.tomcom.de", "example.org");
        other.sig_url = format!("{}.minisig", other.exe_url);
        assert!(!valid_source(&other, suffix));
        assert!(setup.exe_url.ends_with(
            "/arke-windows-nightly-arm64/0.0.23/arke-0.16.0-nightly.23-arm64-setup.exe"
        ));
        assert_eq!(
            parse(&feed, package, &public, &current, "-arm64.exe")
                .unwrap()
                .unwrap()
                .size,
            120
        );
        assert!(
            parse(
                &feed,
                package,
                &public,
                &Version::parse(version).unwrap(),
                "-arm64.exe"
            )
            .unwrap()
            .is_none()
        );
        assert!(
            parse(
                &feed.replace(" 23 ", " 24 "),
                package,
                &public,
                &current,
                ".exe"
            )
            .is_err()
        );
        assert!(parse(&feed, "arke-windows-nightly-x64", &public, &current, ".exe").is_err());
        assert!(
            parse(
                &feed,
                "arke-windows-stable-arm64",
                &public,
                &current,
                ".exe"
            )
            .is_err()
        );
        assert!(parse(&feed, package, STABLE.trim(), &current, ".exe").is_err());
    }
}
