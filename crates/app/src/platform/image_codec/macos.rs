// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! ImageIO handles full-size camera and modern photo formats. Decoding and
//! encoding are synchronous on the batch worker, never on the GPUI thread.
use super::{Dims, Photo, invalid, straight_rgba};
use image::metadata::Orientation;
use std::ffi::{CString, c_char};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

unsafe extern "C" {
    fn arke_image_extension(ext: *const c_char) -> bool;
    fn arke_image_read(path: *const c_char, info: *mut u32, rgba: *mut u8) -> bool;
    fn arke_image_can_encode(ext: *const c_char) -> bool;
    fn arke_image_encode(fd: i32, ext: *const c_char, rgba: *const u8, w: u32, h: u32) -> bool;
}

pub(crate) fn supports(ext: &str) -> bool {
    let Ok(s) = CString::new(ext) else {
        return false;
    };
    // SAFETY: the extension is NUL terminated and borrowed for this call.
    unsafe { arke_image_extension(s.as_ptr()) }
}

fn extension(path: &Path) -> Option<CString> {
    CString::new(path.extension()?.to_ascii_lowercase().as_bytes()).ok()
}

pub(super) fn writable(path: &Path) -> bool {
    let Some(ext) = extension(path) else {
        return false;
    };
    // SAFETY: the extension is NUL terminated and borrowed for this call.
    unsafe { arke_image_can_encode(ext.as_ptr()) }
}

pub(super) fn encode(file: &File, path: &Path, rgba: &image::RgbaImage) -> io::Result<()> {
    let ext = extension(path).ok_or_else(invalid)?;
    let (w, h) = rgba.dimensions();
    // SAFETY: the open temporary file and w*h*4 bytes outlive the synchronous encoder.
    let ok = unsafe { arke_image_encode(file.as_raw_fd(), ext.as_ptr(), rgba.as_ptr(), w, h) };
    ok.then_some(()).ok_or_else(invalid)
}

pub(super) fn open(path: &Path) -> io::Result<Photo> {
    let name = CString::new(path.as_os_str().as_bytes()).map_err(|_err| invalid())?;
    let mut info = [0u32; 3];
    // SAFETY: the metadata probe only writes the three u32s. The file name is terminated.
    if !unsafe { arke_image_read(name.as_ptr(), info.as_mut_ptr(), std::ptr::null_mut()) } {
        return Err(invalid());
    }
    let dims: Dims = (info[0], info[1]);
    let orientation = u8::try_from(info[2])
        .ok()
        .and_then(Orientation::from_exif)
        .unwrap_or(Orientation::NoTransforms);
    Photo::new(dims, orientation, move || {
        let mut pixels = image::RgbaImage::new(dims.0, dims.1);
        // SAFETY: dimensions are bounded and the native code checks that they
        // still match info before filling exactly width*height*4 bytes.
        if !unsafe { arke_image_read(name.as_ptr(), info.as_mut_ptr(), pixels.as_mut_ptr()) } {
            return Err(invalid());
        }
        Ok(straight_rgba(pixels))
    })
}
