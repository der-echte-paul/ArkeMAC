// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Local disks, including mounted images. SMB shares keep their own labels and actions.
use std::ffi::{CStr, CString, OsStr, c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use parking_lot::RwLock;

use crate::shell::{EjectError, Place, PlaceKind, ShellError};

unsafe extern "C" {
    fn arke_local_mounts(
        details: bool,
        context: *mut c_void,
        visit: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, u64, bool),
    ) -> bool;
    fn arke_eject_volume(
        path: *const c_char,
        id: u64,
        message: *mut c_char,
        capacity: usize,
    ) -> bool;
}

struct Volume {
    root: PathBuf,
    name: String,
    eject_id: Option<u64>,
}

fn mounts(details: bool) -> Option<Vec<Volume>> {
    unsafe extern "C" fn visit(
        context: *mut c_void,
        path: *const c_char,
        name: *const c_char,
        id: u64,
        ejectable: bool,
    ) {
        // SAFETY: the enumerator lends us two NUL-terminated strings and
        // the exclusive vector for this synchronous callback.
        let (out, path, name) = unsafe {
            (
                &mut *context.cast::<Vec<Volume>>(),
                CStr::from_ptr(path),
                CStr::from_ptr(name),
            )
        };
        out.push(Volume {
            root: OsStr::from_bytes(path.to_bytes()).into(),
            name: name.to_string_lossy().into_owned(),
            eject_id: ejectable.then_some(id),
        });
    }
    let mut volumes = Vec::new();
    // SAFETY: no pointer is retained after the enumeration.
    unsafe { arke_local_mounts(details, std::ptr::from_mut(&mut volumes).cast(), visit) }
        .then_some(volumes)
}

// Sidebar layout and menus must not query the filesystem.
static EJECTABLE: RwLock<Vec<(PathBuf, u64)>> = RwLock::new(Vec::new());

pub(super) fn places() -> Vec<Place> {
    let volumes = mounts(true).unwrap_or_else(|| {
        vec![Volume {
            root: "/".into(),
            name: "/".into(),
            eject_id: None,
        }]
    });
    let mut ejectable = Vec::new();
    let places = volumes
        .into_iter()
        .map(|volume| {
            if let Some(id) = volume.eject_id {
                ejectable.push((volume.root.clone(), id));
            }
            Place {
                label: volume.name,
                path: volume.root,
                kind: PlaceKind::Drive {
                    remote: false,
                    space: None,
                },
            }
        })
        .collect();
    *EJECTABLE.write() = ejectable;
    places
}

pub(in crate::platform) fn drives() -> Option<Vec<(PathBuf, u32)>> {
    let mut drives: Vec<_> = mounts(false)?.into_iter().map(|v| (v.root, 3)).collect();
    drives.extend(super::smb::drives());
    Some(drives)
}

fn eject_id(root: &Path) -> Option<u64> {
    EJECTABLE
        .read()
        .iter()
        .find(|(path, _)| path == root)
        .map(|&(_, id)| id)
}

pub(in crate::platform) fn is_ejectable(root: &Path) -> bool {
    eject_id(root).is_some()
}

pub(in crate::platform) fn eject(root: &Path) -> Result<(), ShellError> {
    let id = eject_id(root).ok_or(EjectError::NotFound)?;
    let path = CString::new(root.as_os_str().as_bytes()).map_err(|_| EjectError::NotDrive)?;
    let mut message = [0; 4096];
    // SAFETY: the path and writable error buffer live through the synchronous call.
    if unsafe { arke_eject_volume(path.as_ptr(), id, message.as_mut_ptr(), message.len()) } {
        return Ok(());
    }
    // SAFETY: the zeroed buffer stays empty or receives a NUL-terminated description.
    let reason = unsafe { CStr::from_ptr(message.as_ptr()) };
    if reason.is_empty() {
        return Err(EjectError::NotFound.into());
    }
    Err(EjectError::Shell(reason.to_string_lossy().into_owned()).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_volume_snapshot_keeps_the_startup_disk_and_excludes_system_mounts() {
        let root = Path::new("/");
        let disks = places();
        assert_eq!(disks.iter().filter(|p| p.path == root).count(), 1);
        for disk in disks {
            assert!(!disk.label.is_empty());
            assert!(disk.path == root || disk.path.parent() == Some(Path::new("/Volumes")));
            assert!(matches!(disk.kind, PlaceKind::Drive { remote: false, .. }));
        }
        assert!(!is_ejectable(root));
        assert!(!is_ejectable(Path::new("/Volumes")));
        assert!(drives().unwrap().contains(&(root.to_owned(), 3)));
    }
}
