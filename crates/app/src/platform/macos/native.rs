//! Native bridge. AppKit consumes the borrowed buffers synchronously.
use std::ffi::{CString, c_char};
use std::path::{Path, PathBuf};

use arke_core::thumbs::Thumbnail;
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSFileManager, NSVolumeEnumerationOptions};

pub(crate) fn folder_access(automatic: bool) {
    // SAFETY: AppKit creates the window asynchronously on the main queue.
    unsafe { arke_folder_access(automatic, rust_i18n::locale().starts_with("de")) }
}

unsafe extern "C" {
    fn arke_folder_access(automatic: bool, german: bool);
    fn arke_local_volume(path: *const c_char) -> bool;
    fn arke_icon(name: *const c_char, by_type: bool, side: u32, pixels: *mut u8) -> bool;
    fn arke_preview(paths: *const *const c_char, count: usize) -> bool;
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
