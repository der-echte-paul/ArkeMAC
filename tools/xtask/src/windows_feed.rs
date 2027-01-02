// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Sign on the protected Mac runner. Never run a binary from the Windows job.

use std::env::var;
use std::fs;
use std::io::{Cursor, Write as _};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, ensure};
use minisign::{PublicKey, SecretKey, SignatureBox};

use super::{current_version, fmt_triple, parse_triple, root, trusted_comment};

const API: &str = "https://gitlab.tomcom.de/api/v4";
const PROJECT: &str = "665";

fn identity() -> Result<Option<(&'static str, String, u64)>> {
    if var("CI_COMMIT_REF_PROTECTED").as_deref() != Ok("true")
        || !matches!(
            var("CI_PIPELINE_SOURCE").as_deref(),
            Ok("push" | "web" | "schedule")
        )
        || var("CI_API_V4_URL").as_deref() != Ok(API)
        || var("CI_PROJECT_ID").as_deref() != Ok(PROJECT)
    {
        return Ok(None);
    }
    let build = var("CI_PIPELINE_IID")?.parse::<u64>()?;
    ensure!(build > 0, "Invalid pipeline IID");
    if let Some(tag) = var("CI_COMMIT_TAG").ok().filter(|v| !v.is_empty()) {
        let Some(version) = tag.strip_prefix('v') else {
            return Ok(None);
        };
        if !parse_triple(version).is_ok_and(|v| fmt_triple(v) == version) {
            return Ok(None);
        }
        return Ok(Some(("stable", version.to_owned(), build)));
    }
    if var("CI_COMMIT_BRANCH")
        .is_ok_and(|b| !b.is_empty() && Some(b) == var("CI_DEFAULT_BRANCH").ok())
    {
        let (major, minor, patch) = current_version()?;
        return Ok(Some((
            "nightly",
            format!("{major}.{minor}.{}-nightly.{build}", patch + 1),
            build,
        )));
    }
    Ok(None)
}

pub(super) fn version() -> Result<()> {
    match identity()? {
        Some((kind, version, _)) => println!("{kind} {version}"),
        None => println!("dev"),
    }
    Ok(())
}

fn signed(
    pk: &PublicKey,
    sk: &SecretKey,
    body: &[u8],
    name: &str,
    version: &str,
) -> Result<String> {
    let comment = trusted_comment(name, version);
    let sig = minisign::sign(Some(pk), sk, body, Some(&comment), Some("Arke Windows"))?;
    minisign::verify(pk, &sig, Cursor::new(body), true, false, false)?;
    Ok(sig.to_string())
}

fn installer_path(kind: &str, arch: &str) -> String {
    format!("installers/1.0.0/latest/{kind}/windows-{arch}/Arke-Setup.exe")
}

fn verified_line<'a>(pk: &PublicKey, feed: &'a str, name: &str) -> Result<&'a str> {
    let (line, signature) = feed.split_once('\n').context("Missing feed signature")?;
    let sig = SignatureBox::from_string(signature)?;
    minisign::verify(pk, &sig, Cursor::new(line), true, false, false)?;
    let old = line.split(' ').next().context("Missing version")?;
    ensure!(
        sig.trusted_comment()? == trusted_comment(name, old),
        "Wrong feed"
    );
    Ok(line)
}

fn check_previous(line: &str, version: &str, build: u64) -> Result<()> {
    let mut fields = line.split(' ');
    let old = fields.next().context("Missing version")?;
    let previous = fields.next().context("Missing build")?.parse::<u64>()?;
    let core = |v: &str| parse_triple(v.split('-').next().unwrap_or_default());
    let newer = if version.contains("-nightly.") {
        build > previous && core(version)? >= core(old)?
    } else {
        core(version)? > core(old)?
    };
    ensure!(newer, "Refusing to overwrite {old} with {version}");
    Ok(())
}

fn has_version(exe: &[u8], machine: u16, marker: &str) -> bool {
    // Inno Setup 6 pads FileDescription with UTF-16 spaces before the NUL.
    // Only the x86 setup bootstrapper uses this format, never the app itself.
    let setup = machine == 0x14c;
    let value = if setup {
        format!("FileDescription\0\0{marker}")
    } else {
        marker.to_owned()
    };
    if value.is_empty() {
        return true;
    }
    let wide: Vec<_> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
    exe.windows(wide.len()).enumerate().any(|(i, bytes)| {
        if bytes != wide {
            return false;
        }
        let mut tail = &exe[i + wide.len()..];
        if setup {
            while let Some(rest) = tail.strip_prefix(b" \0") {
                tail = rest;
            }
        }
        tail.starts_with(b"\0\0")
    })
}

fn validate(exe: &[u8], machine: u16, marker: &str) -> Result<()> {
    ensure!(
        exe.starts_with(b"MZ") && (64..=256 * 1024 * 1024).contains(&exe.len()),
        "Invalid Windows artifact"
    );
    let offset = u32::from_le_bytes(exe[60..64].try_into()?) as usize;
    ensure!(
        exe.get(offset..offset + 4) == Some(b"PE\0\0")
            && exe.get(offset + 4..offset + 6) == Some(&machine.to_le_bytes()),
        "Wrong Windows architecture"
    );
    ensure!(
        has_version(exe, machine, marker),
        "Missing Windows version resource: {marker}"
    );
    Ok(())
}

/// Only sends the job token to the fixed project, on PUT. Every download is anonymous.
fn request(path: &str, upload: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        "-sS",
        "--proto",
        "=https",
        "--connect-timeout",
        "15",
        "--max-time",
        "600",
        "-w",
        "%{http_code}",
    ]);
    let mut header = String::new();
    if let Some(data) = upload {
        let file = root().join("target/windows-upload");
        fs::write(&file, data)?;
        cmd.args(["-H", "@-", "--upload-file"]).arg(file);
        header = format!("JOB-TOKEN: {}\n", var("CI_JOB_TOKEN")?);
    } else {
        cmd.args(["--retry", "2", "-H", "Cache-Control: no-cache"]);
    }
    let mut child = cmd
        .arg(format!("{API}/projects/{PROJECT}/packages/generic/{path}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .context("curl stdin")?
        .write_all(header.as_bytes())?;
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success() && output.stdout.len() >= 3,
        "curl failed for {path}"
    );
    let mut body = output.stdout;
    let status = body.split_off(body.len() - 3);
    if upload.is_none() && status == b"404" {
        return Ok(None);
    }
    ensure!(
        status == if upload.is_some() { b"201" } else { b"200" },
        "{path}: HTTP {}",
        String::from_utf8_lossy(&status)
    );
    Ok(Some(body))
}

fn put(path: &str, data: &[u8]) -> Result<()> {
    request(path, Some(data))?;
    ensure!(
        request(path, None)?.as_deref() == Some(data),
        "Anonymous readback failed for {path}"
    );
    Ok(())
}

pub(super) fn publish(arch: &str) -> Result<()> {
    let (kind, version, build) = identity()?.context("Not a protected Arke release")?;
    let (suffix, machine) = match arch {
        "x64" => ("", 0x8664),
        "arm64" => ("-arm64", 0xaa64),
        _ => anyhow::bail!("Invalid Windows architecture"),
    };
    let keys = root().join("packaging/windows");
    let password = fs::read_to_string(var("ARKE_SPARKLE_UNLOCK_FILE")?)?;
    ensure!(!password.trim().is_empty(), "Missing signing password");
    let pk = PublicKey::from_base64(fs::read_to_string(keys.join(format!("{kind}.pub")))?.trim())?;
    let sk = SecretKey::from_file(
        keys.join(format!("{kind}.key.enc")),
        Some(password.trim_end().to_owned()),
    )?;
    let dist = root().join("dist");
    let portable = fs::read(dist.join(format!("arke{suffix}.exe")))?;
    let setup = fs::read(dist.join(format!("arke{suffix}-setup.exe")))?;
    validate(&portable, machine, &version)?;
    // Inno Setup 6's bootstrapper is x86 even when the payload is ARM64.
    validate(&setup, 0x14c, &format!("Arke setup {arch} {version}"))?;
    let package = format!("arke-windows-{kind}-{arch}");
    let latest = format!("{package}-feed/1.0.0/latest.txt");
    let installer = installer_path(kind, arch);
    let line = format!("{version} {build} {} {}", portable.len(), setup.len());
    if let Some(previous) = request(&latest, None)? {
        let old = verified_line(&pk, std::str::from_utf8(&previous)?, &package)?;
        // Retry only the last upload when the verified feed already points to this build.
        if old == line && request(&installer, None)?.as_deref() != Some(&setup) {
            let path = format!("{package}/0.0.{build}/arke-{version}{suffix}-setup.exe");
            ensure!(
                request(&path, None)?.as_deref() == Some(&setup),
                "Setup changed"
            );
            return put(&installer, &setup);
        }
        check_previous(old, &version, build)?;
    }
    for (extra, bytes) in [("", &portable), ("-setup", &setup)] {
        let asset = format!("arke-{version}{suffix}{extra}.exe");
        let path = format!("{package}/0.0.{build}/{asset}");
        let signature = signed(&pk, &sk, bytes, &asset, &version)?;
        if let Some(previous) = request(&path, None)? {
            ensure!(&previous == bytes, "Refusing to replace {asset}");
        } else {
            put(&path, bytes)?;
        }
        let sig_path = format!("{path}.minisig");
        if let Some(previous) = request(&sig_path, None)? {
            let sig = SignatureBox::from_string(std::str::from_utf8(&previous)?)?;
            minisign::verify(&pk, &sig, Cursor::new(bytes), true, false, false)?;
            ensure!(
                sig.trusted_comment()? == trusted_comment(&asset, &version),
                "Wrong signature"
            );
        } else {
            put(&sig_path, signature.as_bytes())?;
        }
    }
    let signature = signed(&pk, &sk, line.as_bytes(), &package, &version)?;
    put(&latest, format!("{line}\n{signature}").as_bytes())?;
    put(&installer, &setup)?;
    println!("Published {package} {version} and {installer}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use minisign::KeyPair;

    #[test]
    fn inno_description_allows_only_trailing_spaces_before_nul() {
        let marker = "Arke setup x64 0.15.3-nightly.17";
        let resource = |suffix: &str| {
            format!("FileDescription\0\0{marker}{suffix}")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        let padded = resource("                            \0");
        assert!(has_version(&padded, 0x14c, marker));
        assert!(has_version(&resource("\0"), 0x14c, marker));
        assert!(!has_version(&resource("  "), 0x14c, marker));
        assert!(!has_version(&resource("  x\0"), 0x14c, marker));
        assert!(!has_version(&padded, 0x14c, marker.trim_end_matches('7')));
        assert!(!has_version(&padded, 0x8664, marker));
    }

    #[test]
    fn only_a_newer_release_of_the_same_signed_package_can_replace_a_feed() {
        let KeyPair { pk, sk } = KeyPair::generate_unencrypted_keypair().unwrap();
        for (kind, old, next) in [
            ("nightly", "0.16.0-nightly.9", "0.16.0-nightly.10"),
            ("stable", "0.15.9", "0.15.10"),
        ] {
            let name = format!("arke-windows-{kind}-arm64");
            let line = format!("{old} 9 123 90");
            let signature = signed(&pk, &sk, line.as_bytes(), &name, old).unwrap();
            let feed = format!("{line}\n{signature}");
            let previous = verified_line(&pk, &feed, &name).unwrap();
            assert_eq!(previous, line);
            check_previous(previous, next, 10).unwrap();
            assert!(check_previous(previous, old, 9).is_err());
            assert!(check_previous(previous, "0.14.0", 11).is_err());
            assert!(verified_line(&pk, &feed.replace("123", "124"), &name).is_err());
            assert!(verified_line(&pk, &feed, &name.replace("arm64", "x64")).is_err());
        }
    }

    #[test]
    fn stable_installer_paths_are_independent_of_the_build() {
        assert_eq!(
            installer_path("stable", "x64"),
            "installers/1.0.0/latest/stable/windows-x64/Arke-Setup.exe"
        );
        assert_eq!(
            installer_path("nightly", "arm64"),
            "installers/1.0.0/latest/nightly/windows-arm64/Arke-Setup.exe"
        );
    }

    #[test]
    fn refuse_wrong_pe_type_or_version_before_signing() {
        let mut bytes = vec![0; 64];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60] = 64;
        bytes.extend_from_slice(b"PE\0\0\x64\xaa");
        bytes.extend(
            "0.15.3-nightly.17\0"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        validate(&bytes, 0xaa64, "0.15.3-nightly.17").unwrap();
        assert!(validate(&bytes, 0x8664, "0.15.3-nightly.17").is_err());
        assert!(validate(&bytes, 0xaa64, "0.15.3-nightly.1").is_err());
        assert!(validate(&bytes[..22], 0xaa64, "0.15.3-nightly.17").is_err());
    }
}
