// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! System SMB volumes. Never infer a mount point from the share's name.
use std::ffi::{CStr, CString, c_char, c_void};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use parking_lot::RwLock;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

use crate::platform::DriveEvent;
use crate::shell::{Place, PlaceKind, ShellError};

unsafe extern "C" {
    fn arke_smb_mounts(
        context: *mut c_void,
        visit: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char),
    );
    fn arke_smb_mount(address: *const c_char, path: *mut c_char, capacity: usize) -> i32;
    fn arke_smb_unmount(path: *const c_char, message: *mut c_char, capacity: usize) -> bool;
    fn arke_watch_volumes(changed: extern "C" fn());
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Address {
    server: String,
    share: String,
    below: PathBuf,
}

impl Address {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_matches('"').trim();
        let url = text
            .get(..6)
            .is_some_and(|s| s.eq_ignore_ascii_case("smb://"));
        if url && text[6..].starts_with(['/', '\\']) {
            return None;
        }
        let (server, share, below) = arke_core::net::smb_parts(text)?;
        // Only a host (optionally with a port), never userinfo, options or credentials.
        let (host, port) = if server.starts_with('[') {
            let (ip, rest) = server.strip_prefix('[')?.split_once(']')?;
            ip.parse::<std::net::Ipv6Addr>().ok()?;
            (
                ip,
                if rest.is_empty() {
                    None
                } else {
                    Some(rest.strip_prefix(':')?)
                },
            )
        } else {
            let (host, port) = server
                .split_once(':')
                .map_or((server.as_str(), None), |(h, p)| (h, Some(p)));
            if !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
            {
                return None;
            }
            (host, port)
        };
        if host.trim_matches('.').is_empty()
            || port.is_some_and(|p| {
                !p.bytes().all(|b| b.is_ascii_digit()) || p.parse::<u16>().unwrap_or(0) == 0
            })
        {
            return None;
        }
        let component = |s: String| {
            let name = if url {
                percent_decode_str(&s).decode_utf8().ok()?.into_owned()
            } else {
                s
            };
            // A decoded segment must stay a single normal path component.
            (!matches!(name.as_str(), "" | "." | "..") && !name.contains(['/', '\\', '\0']))
                .then_some(name)
        };
        Some(Self {
            server: server.to_ascii_lowercase(),
            share: component(share)?,
            below: below
                .into_iter()
                .map(component)
                .collect::<Option<PathBuf>>()?,
        })
    }

    pub(crate) fn url(&self) -> PathBuf {
        const SAFE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
            .remove(b'-')
            .remove(b'.')
            .remove(b'_')
            .remove(b'~');
        format!(
            "smb://{}/{}",
            self.server,
            utf8_percent_encode(&self.share, SAFE)
        )
        .into()
    }

    pub(crate) fn label(&self) -> String {
        t!(
            "net.location_name",
            share = &self.share,
            server = &self.server
        )
        .into_owned()
    }

    pub(crate) fn same_share(&self, other: &Self) -> bool {
        self.server == other.server && self.share.eq_ignore_ascii_case(&other.share)
    }

    fn folder(&self, mounts: &[Mount]) -> Option<PathBuf> {
        mounts
            .iter()
            .find(|m| self.same_share(&m.address))
            .map(|m| m.root.join(&self.below))
    }
}

struct Mount {
    address: Address,
    root: PathBuf,
}

impl Mount {
    // The kernel spells the source //DOMAIN;user@server/share. Drop userinfo
    // before parsing, including when a share itself contains an @.
    fn parse(source: &str, root: &Path) -> Option<Self> {
        let (authority, share) = source.strip_prefix("//")?.split_once('/')?;
        let server = authority.rsplit('@').next()?;
        if server.is_empty() || !root.is_absolute() || root.parent().is_none() {
            return None;
        }
        let address = Address::parse(&format!("smb://{server}/{share}"))?;
        if !address.below.as_os_str().is_empty() {
            return None;
        }
        Some(Self {
            address,
            root: root.into(),
        })
    }
}

fn mounts() -> Vec<Mount> {
    unsafe extern "C" fn visit(context: *mut c_void, source: *const c_char, root: *const c_char) {
        // SAFETY: arke_smb_mounts calls synchronously, with two NUL-terminated
        // statfs fields and the exclusive pointer to our vector.
        let (out, source, root) = unsafe {
            (
                &mut *context.cast::<Vec<Mount>>(),
                CStr::from_ptr(source),
                CStr::from_ptr(root),
            )
        };
        let path = Path::new(std::ffi::OsStr::from_bytes(root.to_bytes()));
        if let Ok(source) = source.to_str()
            && let Some(mount) = Mount::parse(source, path)
        {
            out.push(mount);
        }
    }
    let mut result = Vec::new();
    // SAFETY: visit does not retain any of the borrowed pointers.
    unsafe { arke_smb_mounts(std::ptr::from_mut(&mut result).cast(), visit) };
    result
}

// Sidebar layout only reads this snapshot. Connect and disconnect always
// consult the current kernel table on their own workers.
static LISTED: RwLock<Vec<Mount>> = RwLock::new(Vec::new());

pub(crate) fn places() -> Vec<Place> {
    let volumes = mounts();
    let places = volumes
        .iter()
        .map(|m| Place {
            path: m.root.clone(),
            label: m.address.label(),
            kind: PlaceKind::Drive {
                remote: true,
                space: None,
            },
        })
        .collect();
    *LISTED.write() = volumes;
    places
}

pub(crate) fn listed(address: &Address) -> Option<PathBuf> {
    address.folder(&LISTED.read())
}

/// Read the address before unmounting removes the volume from the snapshot.
pub(crate) fn listed_address(root: &Path) -> Option<Address> {
    LISTED
        .read()
        .iter()
        .find(|m| m.root == root)
        .map(|m| m.address.clone())
}

/// Give a fake shell's volume the address that macOS normally supplies.
#[cfg(test)]
pub(crate) fn test_mount(source: &str, root: &Path) -> impl Drop {
    struct Listed(PathBuf);
    impl Drop for Listed {
        fn drop(&mut self) {
            LISTED.write().retain(|m| m.root != self.0);
        }
    }
    LISTED.write().push(Mount::parse(source, root).unwrap());
    Listed(root.into())
}

pub(super) fn drives() -> impl Iterator<Item = (PathBuf, u32)> {
    mounts().into_iter().map(|m| (m.root, 4))
}

pub(crate) fn watch() -> flume::Receiver<DriveEvent> {
    static EVENTS: OnceLock<flume::Sender<DriveEvent>> = OnceLock::new();
    extern "C" fn changed() {
        if let Some(tx) = EVENTS.get() {
            let _ = tx.try_send(DriveEvent::Changed);
        }
    }
    let (tx, rx) = flume::bounded(1);
    if EVENTS.set(tx).is_ok() {
        // SAFETY: called at startup on the main thread, with a static callback.
        unsafe { arke_watch_volumes(changed) };
    }
    rx
}

/// None means the user cancelled the system prompt.
pub(crate) type Mounter = fn(&Address) -> io::Result<Option<PathBuf>>;

pub(crate) fn connect(address: &Address) -> io::Result<Option<PathBuf>> {
    if let Some(folder) = address.folder(&mounts()) {
        return Ok(Some(folder));
    }
    let url = CString::new(address.url().as_os_str().as_bytes())?;
    let mut path = [0; 4096];
    // SAFETY: the string and output buffer live until the synchronous call returns.
    let status = unsafe { arke_smb_mount(url.as_ptr(), path.as_mut_ptr(), path.len()) };
    match status {
        0 => {
            // SAFETY: success guarantees a NUL-terminated filesystem path.
            let bytes = unsafe { CStr::from_ptr(path.as_ptr()) }.to_bytes();
            Ok(Some(
                Path::new(std::ffi::OsStr::from_bytes(bytes)).join(&address.below),
            ))
        }
        -128 => Ok(None),
        code if code > 0 => address
            .folder(&mounts())
            .map(Some)
            .ok_or_else(|| io::Error::from_raw_os_error(code)),
        code => Err(io::Error::other(format!(
            "{} (NetFS {code})",
            t!("net.failed")
        ))),
    }
}

pub(crate) fn disconnect(root: &Path) -> Result<(), ShellError> {
    if !mounts().iter().any(|m| m.root == root) {
        return Err(ShellError::Unsupported);
    }
    let path = CString::new(root.as_os_str().as_bytes()).map_err(io::Error::from)?;
    let mut message = [0; 4096];
    // SAFETY: synchronous, NUL-terminated path, writable output of the given size.
    if unsafe { arke_smb_unmount(path.as_ptr(), message.as_mut_ptr(), message.len()) } {
        return Ok(());
    }
    // SAFETY: on failure the bridge writes a NUL-terminated description.
    let error = unsafe { CStr::from_ptr(message.as_ptr()) }.to_string_lossy();
    Err(io::Error::other(error.into_owned()).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_keeps_only_the_share_in_the_saved_url() {
        let address = Address::parse("SMB://NAS/My%20Files/Gr%C3%BCn/2026").unwrap();
        assert_eq!(address.url(), Path::new("smb://nas/My%20Files"));
        assert_eq!(address.below, Path::new("Grün/2026"));
        assert_eq!(
            address,
            Address::parse(r"\\nas\My Files\Grün\2026").unwrap()
        );
        assert_eq!(
            Address::parse(r"\\nas\100%20").unwrap().url(),
            Path::new("smb://nas/100%2520")
        );
        assert!(Address::parse("smb://[::1]:445/Public").is_some());
    }

    #[test]
    fn refuses_credentials_and_path_escapes() {
        for invalid in [
            "smb://nas",
            "smb:///nas/share",
            "smb://user:pw@nas/docs",
            "smb://a%40nas/docs",
            "smb://nas/..",
            "smb://nas/share/%2e%2e",
            "smb://nas/share/a%2fb",
            "smb://nas/share/%00",
            "smb://nas/share/%5Croot",
            "smb://nas:0/docs",
            "smb://nas:+445/docs",
        ] {
            assert!(Address::parse(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn existing_volume_matches_server_and_share_not_mount_name() {
        let mounts = [
            Mount::parse("//me@other/media", Path::new("/Volumes/media")).unwrap(),
            Mount::parse("//DOMAIN;me@NAS/Media", Path::new("/Volumes/media-1")).unwrap(),
        ];
        let address = Address::parse("smb://nas/media/Films").unwrap();
        assert_eq!(
            address.folder(&mounts).unwrap(),
            Path::new("/Volumes/media-1/Films")
        );
        assert_eq!(mounts[1].address.url(), Path::new("smb://nas/Media"));
        assert!(
            Address::parse("smb://nas/photos")
                .unwrap()
                .folder(&mounts)
                .is_none()
        );
        assert!(Mount::parse("//nas/share/other", Path::new("/Volumes/other")).is_none());
    }

    #[test]
    fn disconnect_rejects_non_smb_paths() {
        assert!(matches!(
            disconnect(Path::new("/")),
            Err(ShellError::Unsupported)
        ));
    }
}
