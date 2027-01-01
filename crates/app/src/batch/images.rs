// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Decode one file at a time. Re-encoding removes EXIF, so apply orientation first.
//! Write to a sibling temporary file and publish only a complete, new copy.
use super::{Row, Target};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, imageops::FilterType,
    metadata::Orientation,
};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Mode {
    #[default]
    Fit,
    Fill,
    Stretch,
}
#[derive(Clone, Copy)]
pub(super) struct Size {
    pub width: u32,
    pub height: u32,
    pub mode: Mode,
    pub shrink: bool,
}

type Dims = (u32, u32);
const PIXELS: u64 = 48_000_000;
pub(super) fn supported(path: &Path) -> bool {
    matches!(
        ImageFormat::from_path(path),
        Ok(ImageFormat::Jpeg
            | ImageFormat::Png
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Tiff)
    )
}

fn invalid() -> io::Error {
    io::Error::other(t!("batch.image_error").into_owned())
}

fn decoder(path: &Path) -> io::Result<(impl ImageDecoder, Orientation, Dims)> {
    if !supported(path) || !path.symlink_metadata()?.is_file() {
        return Err(invalid());
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    limits.max_alloc = Some(384 << 20);
    // Inspect the same decoder for preview and export. A still frame from
    // an animation would be misleading even as a successful preview.
    let mut decoder: Box<dyn ImageDecoder> = match ImageFormat::from_path(path)
        .map_err(|_err| invalid())?
    {
        ImageFormat::Png => {
            let png = image::codecs::png::PngDecoder::with_limits(
                BufReader::new(File::open(path)?),
                limits,
            )
            .map_err(|_err| invalid())?;
            if png.is_apng().map_err(|_err| invalid())? {
                return Err(invalid());
            }
            Box::new(png)
        }
        ImageFormat::WebP => {
            let mut webp = image::codecs::webp::WebPDecoder::new(BufReader::new(File::open(path)?))
                .map_err(|_err| invalid())?;
            if webp.has_animation() {
                return Err(invalid());
            }
            webp.set_limits(limits).map_err(|_err| invalid())?;
            Box::new(webp)
        }
        _ => {
            let mut reader = ImageReader::open(path)?;
            reader.limits(limits);
            Box::new(reader.into_decoder().map_err(|_err| invalid())?)
        }
    };
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > PIXELS || decoder.total_bytes() > 256 << 20
    {
        return Err(invalid());
    }
    let orientation = decoder.orientation().map_err(|_err| invalid())?;
    let dims = match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (h, w),
        _ => (w, h),
    };
    Ok((decoder, orientation, dims))
}

fn scaled(value: u32, n: u32, d: u32) -> u32 {
    ((value * n + d / 2) / d).max(1)
}

impl Size {
    pub(super) fn valid(self) -> bool {
        (1..=16384).contains(&self.width)
            && (1..=16384).contains(&self.height)
            && u64::from(self.width) * u64::from(self.height) <= PIXELS
    }
    pub(super) fn dimensions(self, (w, h): Dims) -> Dims {
        let (mut x, mut y) = (self.width, self.height);
        if self.mode == Mode::Fit {
            if x * h <= y * w {
                y = scaled(h, x, w);
            } else {
                x = scaled(w, y, h);
            }
        }
        if self.shrink && (x > w || y > h) {
            if self.mode == Mode::Fill {
                if w * y <= h * x {
                    y = scaled(y, w, x);
                    x = w;
                } else {
                    x = scaled(x, h, y);
                    y = h;
                }
            } else {
                x = x.min(w);
                y = y.min(h);
            }
        }
        (x, y)
    }

    pub(super) fn preview(
        self,
        targets: &[Target],
        skip: &HashSet<usize>,
    ) -> Result<Vec<Row>, String> {
        if !self.valid() {
            return Err(t!("batch.bounds").into_owned());
        }
        let mut names = HashSet::new();
        Ok(targets
            .iter()
            .enumerate()
            .map(|(i, (path, _))| {
                if skip.contains(&i) {
                    return Row::default();
                }
                let Ok((_, _, (w, h))) = decoder(path) else {
                    return Row::error(t!("batch.image_error").into_owned());
                };
                let (x, y) = self.dimensions((w, h));
                if (x, y) == (w, h) {
                    return Row {
                        note: format!("{w} × {h}"),
                        ..Row::default()
                    };
                }
                let Some(stem) = path.file_stem().and_then(|v| v.to_str()) else {
                    return Row::invalid();
                };
                let ext = path.extension().unwrap_or_default().to_string_lossy();
                let name = format!("{stem} ({x}x{y}).{ext}");
                if arke_core::path::validate_file_name(&name).is_err() {
                    return Row::invalid();
                }
                let dest = path.with_file_name(&name);
                let mut row = Row::change(name);
                row.note = format!("{w} × {h} → {x} × {y}");
                if !matches!(dest.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound)
                    || !names.insert(arke_core::path::key(&dest).to_lowercase())
                {
                    row.conflict();
                }
                row
            })
            .collect())
    }

    pub(super) fn write(self, path: &Path, name: &str) -> io::Result<()> {
        if !self.valid() || arke_core::path::validate_file_name(name).is_err() {
            return Err(invalid());
        }
        let format = ImageFormat::from_path(path).map_err(|_err| invalid())?;
        let (reader, orientation, dims) = decoder(path)?;
        let (x, y) = self.dimensions(dims);
        if !name.ends_with(&format!(
            " ({x}x{y}).{}",
            path.extension().unwrap_or_default().to_string_lossy()
        )) {
            return Err(invalid()); // Dimensions changed since preview.
        }
        let mut picture = DynamicImage::from_decoder(reader).map_err(|_err| invalid())?;
        picture.apply_orientation(orientation);
        // Crop first to avoid an enormous intermediate raster for very wide panoramas.
        if self.mode == Mode::Fill {
            let (w, h) = dims;
            let (cw, ch) = if w * y > h * x {
                (scaled(h, x, y), h)
            } else {
                (w, scaled(w, y, x))
            };
            picture = picture.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch);
        }
        // The separable filter first builds an input-width × output-height buffer.
        if u64::from(picture.width()) * u64::from(y) > PIXELS {
            return Err(invalid());
        }
        let small = picture.resize_exact(x, y, FilterType::Lanczos3);
        let tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(invalid)?)?;
        {
            let mut writer = BufWriter::new(tmp.as_file());
            if format == ImageFormat::Jpeg {
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 90)
                    .encode_image(&small)
            } else {
                small.write_to(&mut writer, format)
            }
            .map_err(|_err| invalid())?;
            writer.flush()?;
        }
        tmp.persist_noclobber(path.with_file_name(name))
            .map_err(|e| e.error)?;
        Ok(())
    }
}
