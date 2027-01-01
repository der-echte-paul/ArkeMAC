//! Native bridge. AppKit consumes the borrowed buffers synchronously.
use crate::shell::TypeApp;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};

use arke_core::thumbs::Thumbnail;
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSFileManager, NSVolumeEnumerationOptions};

pub(crate) fn folder_access(automatic: bool) {
    // SAFETY: AppKit creates the window asynchronously on the main queue.
    unsafe { arke_folder_access(automatic, rust_i18n::locale().starts_with("de")) }
}

unsafe extern "C" {
    fn arke_archive_default(extension: *const c_char, apply: bool) -> bool;
    fn arke_folder_access(automatic: bool, german: bool);
    fn arke_local_volume(path: *const c_char) -> bool;
    fn arke_read_only_volume(path: *const c_char) -> bool;
    fn arke_icon(name: *const c_char, by_type: bool, side: u32, pixels: *mut u8) -> bool;
    fn arke_preview(paths: *const *const c_char, count: usize) -> bool;
}

/// Read or explicitly request an archive association. May wait for a macOS prompt.
pub(crate) fn archive_default(extension: &str, apply: bool) -> bool {
    let Ok(extension) = CString::new(extension) else {
        return false;
    };
    // SAFETY: the string stays alive until the synchronous worker call returns.
    unsafe { arke_archive_default(extension.as_ptr(), apply) }
}

pub(crate) fn mount_points() -> Vec<PathBuf> {
    autoreleasepool(|_| {
        let mut points = vec![PathBuf::from("/")];
        if let Some(volumes) = NSFileManager::defaultManager()
            .mountedVolumeURLsIncludingResourceValuesForKeys_options(
                None,
                NSVolumeEnumerationOptions::empty(),
            )
        {
            points.extend(volumes.iter().filter_map(|u| u.to_file_path()));
        }
        points
    })
}

pub(crate) fn local(path: &Path) -> bool {
    CString::new(path.as_os_str().as_encoded_bytes()).is_ok_and(|name| {
        // SAFETY: name is NUL-terminated and lives through statfs.
        unsafe { arke_local_volume(name.as_ptr()) }
    })
}

pub(super) fn read_only_volume(path: &Path) -> bool {
    CString::new(path.as_os_str().as_encoded_bytes()).is_ok_and(|name| {
        // SAFETY: name is NUL-terminated and lives through statfs.
        unsafe { arke_read_only_volume(name.as_ptr()) }
    })
}

pub(crate) fn icon(name: &str, by_type: bool, px: u32) -> Option<Thumbnail> {
    let name = CString::new(name).ok()?;
    let side = if px == 0 {
        crate::media::SYSTEM_ICON_SIZE
    } else {
        px.min(256)
    };
    let mut rgba = vec![0; side as usize * side as usize * 4];
    // SAFETY: name is UTF-8 and NUL-terminated; rgba owns exactly side² RGBA pixels.
    if !unsafe { arke_icon(name.as_ptr(), by_type, side, rgba.as_mut_ptr()) } {
        return None;
    }
    // Core Graphics writes premultiplied RGBA. Arke expects straight alpha.
    for pixel in rgba.chunks_exact_mut(4) {
        let a = u32::from(pixel[3]);
        if a != 0 && a != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Some(Thumbnail {
        width: side,
        height: side,
        rgba,
    })
}

pub(crate) fn preview(paths: &[PathBuf]) -> bool {
    let Some(names) = paths
        .iter()
        .map(|p| CString::new(p.to_str()?).ok())
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let pointers: Vec<_> = names.iter().map(|s| s.as_ptr()).collect();
    // SAFETY: the array and strings live until the native controller has copied the URLs.
    unsafe { arke_preview(pointers.as_ptr(), pointers.len()) }
}

type AppVisitor = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char);

unsafe extern "C" {
    fn arke_type_apps(file: *const c_char, context: *mut c_void, visit: AppVisitor);
    fn arke_default_app(file: *const c_char, context: *mut c_void, visit: AppVisitor);
    fn arke_choose_app(
        file: *const c_char,
        german: bool,
        default_only: bool,
        context: *mut c_void,
        visit: AppVisitor,
    ) -> bool;
}

unsafe extern "C" fn collect_app(context: *mut c_void, path: *const c_char, name: *const c_char) {
    // SAFETY: visitApp borrows two NUL-terminated UTF-8 strings and calls us
    // synchronously with the unique vector passed to the native function.
    let (apps, path, name) = unsafe {
        (
            &mut *context.cast::<Vec<TypeApp>>(),
            CStr::from_ptr(path),
            CStr::from_ptr(name),
        )
    };
    if let (Ok(id), Ok(name)) = (path.to_str(), name.to_str()) {
        apps.push(TypeApp {
            id: id.into(),
            name: name.into(),
            icon: None,
        });
    }
}

pub(crate) fn type_apps(path: &Path, px: u32) -> Vec<TypeApp> {
    let mut apps = Vec::<TypeApp>::new();
    if let Some(file) = path.to_str().and_then(|s| CString::new(s).ok()) {
        // SAFETY: neither the vector nor the file name is retained.
        unsafe { arke_type_apps(file.as_ptr(), (&raw mut apps).cast(), collect_app) };
        for app in &mut apps {
            app.icon = icon(&app.id, false, px);
        }
    }
    apps
}

pub(crate) fn default_app(path: &Path) -> Option<String> {
    let file = CString::new(path.to_str()?).ok()?;
    let mut apps = Vec::<TypeApp>::new();
    // SAFETY: the name and vector are borrowed only during this call.
    unsafe { arke_default_app(file.as_ptr(), (&raw mut apps).cast(), collect_app) };
    apps.pop().map(|app| app.name)
}

pub(crate) fn choose_app(
    path: &Path,
    default_only: bool,
) -> Result<Option<String>, crate::shell::ShellError> {
    use crate::shell::ShellError;
    let file = path
        .to_str()
        .and_then(|s| CString::new(s).ok())
        .ok_or(ShellError::Unsupported)?;
    let mut apps = Vec::<TypeApp>::new();
    // SAFETY: the panel finishes and the callback returns before the vector is read.
    let supported = unsafe {
        arke_choose_app(
            file.as_ptr(),
            rust_i18n::locale().starts_with("de"),
            default_only,
            (&raw mut apps).cast(),
            collect_app,
        )
    };
    if !supported {
        return Err(ShellError::Unsupported);
    }
    Ok(apps.pop().map(|app| app.id))
}

#[cfg(test)]
mod tests {
    #[test]
    fn mac_open_with_registered_apps() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["Bild mit Ä.PNG", "document.pdf", "notes.txt"] {
            let path = dir.path().join(name);
            std::fs::write(&path, []).unwrap();
            let apps = super::type_apps(&path, 32);
            assert!(!apps.is_empty(), "{name}");
            assert!(super::default_app(&path).is_some_and(|name| !name.is_empty()));
            assert!(
                apps.iter()
                    .all(|a| !a.name.is_empty() && std::path::Path::new(&a.id).is_absolute())
            );
            assert!(apps.iter().any(|a| a.icon.is_some()));
        }
    }
}
