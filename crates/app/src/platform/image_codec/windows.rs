// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Use Windows Imaging Component decoders, including installed HEIF,
//! AV1 and camera extensions. Thumbnail providers are not full decoders.
use super::{Photo, invalid};
use crate::platform::windows::fileops::Com;
use image::{DynamicImage, metadata::Orientation};
use std::{io, path::Path};
use windows::Win32::{
    Foundation::GENERIC_READ,
    Graphics::Imaging::*,
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, StructuredStorage::PROPVARIANT},
};
use windows::core::{HSTRING, w};

pub(super) fn open(path: &Path) -> io::Result<Photo> {
    let com = Com::init().map_err(|_err| invalid())?;
    let path = HSTRING::from(path.as_os_str());
    // SAFETY: COM is initialized on the worker until all of these interfaces drop.
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(io::Error::other)?;
    // SAFETY: path stays alive for the call, the decoder opens the source read-only.
    let dec = unsafe {
        factory.CreateDecoderFromFilename(&path, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
    }
    .map_err(io::Error::other)?;
    // SAFETY: WIC returns an error when the requested first frame is absent.
    let frame = unsafe { dec.GetFrame(0) }.map_err(io::Error::other)?;
    let (mut width, mut height) = (0, 0);
    // SAFETY: both out parameters are valid u32s.
    unsafe { frame.GetSize(&raw mut width, &raw mut height) }.map_err(io::Error::other)?;
    let orientation = orientation(&frame);
    // Keep interfaces together so they are released before CoUninitialize,
    // even when preview drops the closure without reading any pixels.
    let worker = (factory, frame, dec, com);
    Photo::new((width, height), orientation, move || {
        let (factory, frame, _, _) = &worker;
        // SAFETY: the converter and frame belong to the same worker apartment.
        let converter = unsafe { factory.CreateFormatConverter() }.map_err(io::Error::other)?;
        // SAFETY: GUID selects straight, 8-bit RGBA with no palette.
        unsafe {
            converter.Initialize(
                frame,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )
        }
        .map_err(io::Error::other)?;
        let mut pixels = image::RgbaImage::new(width, height);
        // SAFETY: dimensions were checked before the closure was called. Null requests all rows.
        unsafe { converter.CopyPixels(std::ptr::null(), width * 4, pixels.as_mut()) }
            .map_err(io::Error::other)?;
        Ok(DynamicImage::ImageRgba8(pixels))
    })
}

fn orientation(frame: &IWICBitmapFrameDecode) -> Orientation {
    // SAFETY: the frame is live. A codec without EXIF can decline the query.
    if let Ok(reader) = unsafe { frame.GetMetadataQueryReader() } {
        for key in [
            w!("/ifd/{ushort=274}"),
            w!("/app1/ifd/{ushort=274}"),
            w!("/exif/ifd/{ushort=274}"),
        ] {
            let mut value = PROPVARIANT::default();
            // SAFETY: key is terminated and value is an initialized owned out parameter.
            if unsafe { reader.GetMetadataByName(key, &raw mut value) }.is_ok()
                && let Ok(v) = u16::try_from(&value)
                && let Some(o) = u8::try_from(v).ok().and_then(Orientation::from_exif)
            {
                return o;
            }
        }
    }
    Orientation::NoTransforms
}

// WIC may expose a HEIF reader without an encoder. Probe on the batch worker.
pub(super) fn writable() -> bool {
    let Ok(_com) = Com::init() else {
        return false;
    };
    heif_encoder().is_ok()
}

fn heif_encoder() -> io::Result<IWICBitmapEncoder> {
    // SAFETY: both callers keep COM initialized until after the encoder drops.
    unsafe { CoCreateInstance(&CLSID_WICHeifEncoder, None, CLSCTX_INPROC_SERVER) }
        .map_err(io::Error::other)
}

pub(super) fn encode(mut file: &std::fs::File, rgba: &image::RgbaImage) -> io::Result<()> {
    use std::io::Write;
    use windows::Win32::{System::Com::STREAM_SEEK_SET, UI::Shell::SHCreateMemStream};

    let _com = Com::init().map_err(|_err| invalid())?;
    let encoder = heif_encoder()?;
    // SAFETY: a new seekable memory stream lets WIC finalize the container
    // without opening or truncating the destination file.
    let stream = unsafe { SHCreateMemStream(None) }.ok_or_else(invalid)?;
    // SAFETY: encoder and stream are owned by this worker throughout encoding.
    unsafe { encoder.Initialize(&stream, WICBitmapEncoderNoCache) }.map_err(io::Error::other)?;
    let mut slot = None;
    // SAFETY: slot receives the new frame. No encoder options requested.
    unsafe { encoder.CreateNewFrame(&raw mut slot, std::ptr::null_mut()) }
        .map_err(io::Error::other)?;
    let frame = slot.ok_or_else(invalid)?;
    // SAFETY: this is a fresh frame, using the default HEVC settings.
    unsafe { frame.Initialize(None) }.map_err(io::Error::other)?;
    let (w, h) = rgba.dimensions();
    // SAFETY: both dimensions have passed the batch size checks.
    unsafe { frame.SetSize(w, h) }.map_err(io::Error::other)?;
    let mut format = GUID_WICPixelFormat32bppBGRA;
    // SAFETY: WIC writes the negotiated format into a live GUID.
    unsafe { frame.SetPixelFormat(&raw mut format) }.map_err(io::Error::other)?;
    // SAFETY: COM is initialized until after the bitmap and factory are dropped.
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(io::Error::other)?;
    // SAFETY: the source is exactly w*h*4 bytes and outlives all WIC calls.
    let bitmap = unsafe {
        factory.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppRGBA, w * 4, rgba.as_raw())
    }
    .map_err(io::Error::other)?;
    // SAFETY: the converter lives in the same apartment as bitmap and frame.
    let converter = unsafe { factory.CreateFormatConverter() }.map_err(io::Error::other)?;
    // SAFETY: convert to the actual pixel format requested by the HEIF encoder.
    unsafe {
        converter.Initialize(
            &bitmap,
            &raw const format,
            WICBitmapDitherTypeNone,
            None,
            0.,
            WICBitmapPaletteTypeCustom,
        )
    }
    .map_err(io::Error::other)?;
    // SAFETY: a null rectangle selects the full converted bitmap.
    unsafe { frame.WriteSource(&converter, std::ptr::null()) }.map_err(io::Error::other)?;
    // SAFETY: commit one frame and then its containing stream, exactly once.
    unsafe { frame.Commit() }.map_err(io::Error::other)?;
    // SAFETY: no more frames are added after this call.
    unsafe { encoder.Commit() }.map_err(io::Error::other)?;
    // SAFETY: stream is seekable and has been finalized.
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None) }.map_err(io::Error::other)?;
    let mut buffer = vec![0u8; 65536];
    let mut first = true;
    loop {
        let mut read = 0;
        // SAFETY: buffer has 65536 writable bytes and read is a valid out parameter.
        unsafe { stream.Read(buffer.as_mut_ptr().cast(), 65536, Some(&raw mut read)) }
            .ok()
            .map_err(io::Error::other)?;
        let chunk = &buffer[..read as usize];
        if first && !super::matches_brand(chunk, false) {
            return Err(invalid());
        }
        first = false;
        if chunk.is_empty() {
            return Ok(());
        }
        file.write_all(chunk)?;
    }
}
