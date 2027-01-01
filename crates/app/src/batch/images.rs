// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Decode one file at a time. Re-encoding removes EXIF, so apply orientation first.
//! Write to a sibling temporary file and publish only a complete, new copy.
use super::{Row, Target};
mod input;
mod output;
mod svg;

use image::{DynamicImage, imageops::FilterType};
use input::Source;
#[cfg(test)]
mod tests;
use std::collections::HashSet;
use std::io;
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
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    if matches!(
        ext.as_str(),
        "jpg"
            | "jpeg"
            | "jfif"
            | "png"
            | "apng"
            | "bmp"
            | "gif"
            | "webp"
            | "tif"
            | "tiff"
            | "ico"
            | "svg"
    ) {
        return true;
    }
    #[cfg(any(windows, target_os = "macos"))]
    if arke_core::filetype::is_shell_image_extension(&ext)
        || arke_core::raw::is_raw_extension(&ext)
        || matches!(
            ext.as_str(),
            "psd" | "cur" | "jp2" | "jxr" | "wdp" | "hdp" | "dds"
        )
    {
        return true;
    }
    #[cfg(target_os = "macos")]
    return crate::platform::image_codec::supports(&ext);
    #[cfg(not(target_os = "macos"))]
    false
}

fn invalid() -> io::Error {
    io::Error::other(t!("batch.image_error").into_owned())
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
                if !output::writable(path) {
                    return Row::error(t!("batch.no_encoder").into_owned());
                }
                let Ok(source) = input::open(path) else {
                    return Row::error(t!("batch.image_error").into_owned());
                };
                let (w, h) = source.dims;
                let (x, y) = self.dimensions((w, h));
                if (x, y) == (w, h) {
                    return Row {
                        note: format!("{w} × {h}"),
                        ..Row::default()
                    };
                }
                let Some(name) = output::name(path, (x, y)) else {
                    return Row::invalid();
                };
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
        let source = input::open(path)?;
        if !output::writable(path)
            || output::name(path, self.dimensions(source.dims)).as_deref() != Some(name)
        {
            return Err(invalid());
        }
        let tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(invalid)?)?;
        output::write(tmp.as_file(), path, source, self)?;
        tmp.persist_noclobber(path.with_file_name(name))
            .map_err(|e| e.error)?;
        Ok(())
    }

    fn resize(self, mut picture: DynamicImage, (x, y): Dims) -> io::Result<DynamicImage> {
        let dims = (picture.width(), picture.height());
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
        Ok(picture.resize_exact(x, y, FilterType::Lanczos3))
    }
}
