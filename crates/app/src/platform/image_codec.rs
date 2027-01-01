// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Full-resolution system codecs for the batch worker. The caller checks
//! dimensions before invoking the pixel reader on the same thread.
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::supports;
#[cfg(windows)]
mod windows;

use image::{DynamicImage, metadata::Orientation};
use std::{fs::File, io, path::Path};

type Dims = (u32, u32);

pub(crate) struct Photo {
    pub(crate) dims: Dims,
    pub(crate) orientation: Orientation,
    pub(crate) read: Box<dyn FnOnce() -> io::Result<DynamicImage>>,
}

impl Photo {
    fn new(
        dims: Dims,
        orientation: Orientation,
        read: impl FnOnce() -> io::Result<DynamicImage> + 'static,
    ) -> io::Result<Self> {
        let (w, h) = dims;
        if w == 0 || h == 0 || w > 32768 || h > 32768 || u64::from(w) * u64::from(h) > 64_000_000 {
            return Err(invalid());
        }
        Ok(Self {
            dims,
            orientation,
            read: Box::new(read),
        })
    }
}
fn invalid() -> io::Error {
    io::Error::other(t!("batch.image_error").into_owned())
}

pub(crate) fn open(path: &Path) -> io::Result<Photo> {
    if let Some(ext) = path.extension().and_then(|s| s.to_str())
        && matches!(ext.to_ascii_lowercase().as_str(), "heic" | "heif" | "avif")
    {
        use std::io::Read;
        let mut header = [0; 128];
        let n = File::open(path)?.read(&mut header)?;
        if !matches_brand(&header[..n], ext.eq_ignore_ascii_case("avif")) {
            return Err(invalid());
        }
    }

    #[cfg(target_os = "macos")]
    return macos::open(path);
    #[cfg(windows)]
    windows::open(path)
}

pub(crate) fn writable(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    return macos::writable(path);
    #[cfg(windows)]
    {
        let ext = path.extension().unwrap_or_default();
        (ext.eq_ignore_ascii_case("heic") || ext.eq_ignore_ascii_case("heif"))
            && windows::writable()
    }
}

pub(crate) fn encode(file: &File, path: &Path, rgba: &image::RgbaImage) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    return macos::encode(file, path, rgba);
    #[cfg(windows)]
    {
        let ext = path.extension().unwrap_or_default();
        if !ext.eq_ignore_ascii_case("heic") && !ext.eq_ignore_ascii_case("heif") {
            return Err(invalid());
        }
        windows::encode(file, rgba)
    }
}
// HEIF and AVIF share a container. Never re-encode a mislabeled file as
// the other format, or flatten an image sequence into a single still.
fn matches_brand(bytes: &[u8], avif: bool) -> bool {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if len < 16 {
        return false;
    }
    let (compatible, _) = bytes[16..bytes.len().min(len)].as_chunks::<4>();
    let mut brands =
        std::iter::once(&bytes[8..12]).chain(compatible.iter().map(<[u8; 4]>::as_slice));
    if brands
        .clone()
        .any(|b| matches!(b, b"avis" | b"msf1" | b"hevc" | b"hevx"))
    {
        return false;
    }
    if brands.clone().any(|b| b == b"avif") {
        return avif;
    }
    !avif && brands.any(|b| matches!(b, b"heic" | b"heix" | b"heis" | b"heim"))
}
#[cfg(target_os = "macos")]
fn straight_rgba(mut image: image::RgbaImage) -> DynamicImage {
    for pixel in image.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for c in &mut pixel.0[..3] {
                *c = u8::try_from((u16::from(*c) * 255 + alpha / 2) / alpha).unwrap_or(255);
            }
        }
    }
    DynamicImage::ImageRgba8(image)
}
