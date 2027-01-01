// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The name shown in the preview and the encoder must always agree.
use super::{Dims, Size, Source, input::Pixels, invalid};
use image::{
    DynamicImage, ImageFormat,
    metadata::{LoopCount, Orientation},
};
use std::{
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
};

pub(super) fn writable(path: &Path) -> bool {
    if matches!(
        ImageFormat::from_path(path),
        Ok(ImageFormat::Jpeg
            | ImageFormat::Bmp
            | ImageFormat::Tiff
            | ImageFormat::Gif
            | ImageFormat::Png
            | ImageFormat::WebP
            | ImageFormat::Ico)
    ) {
        return true;
    }
    let ext = path.extension().unwrap_or_default();
    if ext.eq_ignore_ascii_case("svg") {
        return true;
    }
    #[cfg(windows)]
    if ext.eq_ignore_ascii_case("avif") {
        return true;
    }
    #[cfg(any(windows, target_os = "macos"))]
    return crate::platform::image_codec::writable(path);
    #[cfg(not(any(windows, target_os = "macos")))]
    false
}

pub(super) fn name(path: &Path, (x, y): Dims) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("ico") && (x > 256 || y > 256) {
        return None;
    }
    Some(format!("{stem} ({x}x{y}).{ext}"))
}

pub(super) fn write(file: &File, path: &Path, source: Source, size: Size) -> io::Result<()> {
    let dims = size.dimensions(source.dims);
    let mut writer = BufWriter::new(file);
    match source.pixels {
        Pixels::Vector(svg) => writer.write_all(svg.resize(size.mode, dims).as_bytes())?,
        Pixels::Still(read) => {
            let mut picture = read()?;
            picture.apply_orientation(source.orientation);
            if (picture.width(), picture.height()) != source.dims {
                return Err(invalid());
            }
            let small = size.resize(picture, dims)?;
            match ImageFormat::from_path(path) {
                Ok(ImageFormat::Jpeg) => {
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 90)
                        .encode_image(&small)
                }
                Ok(
                    format @ (ImageFormat::Png
                    | ImageFormat::Tiff
                    | ImageFormat::Bmp
                    | ImageFormat::Ico
                    | ImageFormat::WebP),
                ) => small.write_to(&mut writer, format),
                #[cfg(windows)]
                Ok(ImageFormat::Avif) => small.write_to(&mut writer, ImageFormat::Avif),
                #[cfg(any(windows, target_os = "macos"))]
                _ => return crate::platform::image_codec::encode(file, path, &small.into_rgba8()),
                #[cfg(not(any(windows, target_os = "macos")))]
                _ => return Err(invalid()),
            }
            .map_err(|_err| invalid())?;
        }
        Pixels::Animation(frames, loops) => {
            let mut animation = Animation {
                frames,
                loops,
                dims,
                orientation: source.orientation,
                size,
            };
            match ImageFormat::from_path(path) {
                Ok(ImageFormat::Gif) => animation.gif(&mut writer)?,
                Ok(ImageFormat::Png) => animation.png(path, &mut writer)?,
                Ok(ImageFormat::WebP) => animation.webp(&mut writer)?,
                _ => return Err(invalid()),
            }
        }
    }
    writer.flush()
}

mod webp;

struct Animation {
    frames: image::Frames<'static>,
    loops: LoopCount,
    dims: Dims,
    orientation: Orientation,
    size: Size,
}

impl Animation {
    fn next_image(&mut self) -> io::Result<Option<image::Frame>> {
        let Some(frame) = self.frames.next() else {
            return Ok(None);
        };
        let frame = frame.map_err(|_err| invalid())?;
        let delay = frame.delay();
        let mut picture = DynamicImage::ImageRgba8(frame.into_buffer());
        picture.apply_orientation(self.orientation);
        let small = self.size.resize(picture, self.dims)?.into_rgba8();
        Ok(Some(image::Frame::from_parts(small, 0, 0, delay)))
    }

    fn gif(&mut self, out: &mut impl Write) -> io::Result<()> {
        use image::codecs::gif::{GifEncoder, Repeat};
        let mut writer = GifEncoder::new(out);
        let repeat = match self.loops {
            LoopCount::Infinite => Repeat::Infinite,
            LoopCount::Finite(n) => {
                Repeat::Finite(u16::try_from(n.get()).map_err(|_err| invalid())?)
            }
        };
        writer.set_repeat(repeat).map_err(|_err| invalid())?;
        let mut any = false;
        while let Some(frame) = self.next_image()? {
            writer.encode_frame(frame).map_err(|_err| invalid())?;
            any = true;
        }
        any.then_some(()).ok_or_else(invalid)
    }

    fn png(&mut self, path: &Path, out: &mut impl Write) -> io::Result<()> {
        // Read the APNG frame count from acTL without decompressing every
        // frame twice or buffering the entire animation in memory.
        let reader = png::Decoder::new(io::BufReader::new(File::open(path)?))
            .read_info()
            .map_err(|_err| invalid())?;
        let count = reader
            .info()
            .animation_control
            .as_ref()
            .ok_or_else(invalid)?
            .num_frames;
        drop(reader);
        let mut encoder = png::Encoder::new(out, self.dims.0, self.dims.1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let plays = match self.loops {
            LoopCount::Infinite => 0,
            LoopCount::Finite(n) => n.get(),
        };
        encoder
            .set_animated(count, plays)
            .map_err(io::Error::other)?;
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        let mut written = 0;
        while let Some(frame) = self.next_image()? {
            let (n, d) = frame.delay().numer_denom_ms();
            let ms = n.div_ceil(d);
            let (num, den) = if let Ok(v) = u16::try_from(ms) {
                (v, 1000)
            } else {
                (
                    u16::try_from(ms.div_ceil(1000)).map_err(|_err| invalid())?,
                    1,
                )
            };
            writer.set_frame_delay(num, den).map_err(io::Error::other)?;
            writer
                .write_image_data(frame.buffer())
                .map_err(io::Error::other)?;
            written += 1;
        }
        if written != count || count == 0 {
            return Err(invalid());
        }
        writer.finish().map_err(io::Error::other)
    }
}
