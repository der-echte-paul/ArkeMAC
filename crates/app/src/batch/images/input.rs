// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Probe the real input to plan the result. Pixel buffers are allocated only
//! for export, and only after checking the source and output dimensions.
use super::{Dims, invalid, svg};
use image::{
    AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits,
    metadata::{LoopCount, Orientation},
};
use std::{
    fs::File,
    io::{self, BufReader},
    path::Path,
};

pub(super) enum Pixels {
    Vector(svg::Drawing),
    Still(Box<dyn FnOnce() -> io::Result<DynamicImage>>),
    Animation(image::Frames<'static>, LoopCount),
}

pub(super) struct Source {
    pub dims: Dims,
    pub orientation: Orientation,
    pub pixels: Pixels,
}

impl Source {
    pub(super) fn new((w, h): Dims, orientation: Orientation, pixels: Pixels) -> io::Result<Self> {
        if w == 0 || h == 0 || w > 32768 || h > 32768 || u64::from(w) * u64::from(h) > 64_000_000 {
            return Err(invalid());
        }
        let dims = match orientation {
            Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH => (h, w),
            _ => (w, h),
        };
        Ok(Self {
            dims,
            orientation,
            pixels,
        })
    }
    pub(super) fn still(
        dims: Dims,
        orientation: Orientation,
        read: impl FnOnce() -> io::Result<DynamicImage> + 'static,
    ) -> io::Result<Self> {
        Self::new(dims, orientation, Pixels::Still(Box::new(read)))
    }
    fn animation(
        dims: Dims,
        orientation: Orientation,
        reader: impl AnimationDecoder<'static>,
    ) -> io::Result<Self> {
        let loops = reader.loop_count();
        Self::new(
            dims,
            orientation,
            Pixels::Animation(reader.into_frames(), loops),
        )
    }
}

pub(super) fn open(path: &Path) -> io::Result<Source> {
    if !path.is_absolute() || !path.symlink_metadata()?.is_file() {
        return Err(invalid());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    limits.max_alloc = Some(384 << 20);
    let read = || File::open(path).map(BufReader::new);
    let mut decoder: Box<dyn ImageDecoder> = match ImageFormat::from_path(path) {
        Ok(ImageFormat::Png) => {
            let mut png = image::codecs::png::PngDecoder::with_limits(read()?, limits)
                .map_err(|_err| invalid())?;
            if png.is_apng().map_err(|_err| invalid())? {
                return Source::animation(
                    png.dimensions(),
                    png.orientation().map_err(|_err| invalid())?,
                    png.apng().map_err(|_err| invalid())?,
                );
            }
            Box::new(png)
        }
        Ok(ImageFormat::WebP) => {
            let mut webp =
                image::codecs::webp::WebPDecoder::new(read()?).map_err(|_err| invalid())?;
            webp.set_limits(limits).map_err(|_err| invalid())?;
            if webp.has_animation() {
                return Source::animation(
                    webp.dimensions(),
                    webp.orientation().map_err(|_err| invalid())?,
                    webp,
                );
            }
            Box::new(webp)
        }
        Ok(ImageFormat::Gif) => {
            let mut gif = image::codecs::gif::GifDecoder::new(read()?).map_err(|_err| invalid())?;
            gif.set_limits(limits).map_err(|_err| invalid())?;
            return Source::animation(gif.dimensions(), Orientation::NoTransforms, gif);
        }
        Ok(ImageFormat::Bmp | ImageFormat::Jpeg | ImageFormat::Tiff | ImageFormat::Ico) => {
            let mut reader = ImageReader::open(path)?;
            reader.limits(limits);
            Box::new(reader.into_decoder().map_err(|_err| invalid())?)
        }
        _ if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("svg")) =>
        {
            return svg::open(path);
        }
        _ => {
            #[cfg(any(target_os = "macos", windows))]
            {
                let photo = crate::platform::image_codec::open(path)?;
                return Source::still(photo.dims, photo.orientation, photo.read);
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            return Err(invalid());
        }
    };
    if decoder.total_bytes() > 256 << 20 {
        return Err(invalid());
    }
    Source::still(
        decoder.dimensions(),
        decoder.orientation().map_err(|_err| invalid())?,
        move || DynamicImage::from_decoder(decoder).map_err(|_err| invalid()),
    )
}
