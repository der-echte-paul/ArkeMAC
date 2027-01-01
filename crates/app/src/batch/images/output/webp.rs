// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! Assemble full-canvas lossless WebP frames. Each image from the decoder is
//! already composited, so ANMF must replace rather than blend with its predecessor.
use super::{Animation, LoopCount, invalid};
use std::io::{self, Seek, SeekFrom, Write};

impl Animation {
    pub(super) fn webp(&mut self, out: &mut (impl Write + Seek)) -> io::Result<()> {
        let (w, h) = self.dims;
        let loops = match self.loops {
            LoopCount::Infinite => 0u16,
            LoopCount::Finite(n) => u16::try_from(n.get()).map_err(|_err| invalid())?,
        };
        out.write_all(b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x12\0\0\0")?;
        out.write_all(&(w - 1).to_le_bytes()[..3])?;
        out.write_all(&(h - 1).to_le_bytes()[..3])?;
        out.write_all(b"ANIM\x06\0\0\0\0\0\0\0")?;
        out.write_all(&loops.to_le_bytes())?;
        let mut any = false;
        while let Some(frame) = self.next_image()? {
            let mut encoded = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut encoded)
                .encode(frame.buffer(), w, h, image::ExtendedColorType::Rgba8)
                .map_err(|_err| invalid())?;
            if encoded.get(12..16) != Some(b"VP8L") {
                return Err(invalid());
            }
            let payload = &encoded[12..];
            let length = u32::try_from(payload.len() + 16).map_err(|_err| invalid())?;
            let (n, d) = frame.delay().numer_denom_ms();
            let ms = n.div_ceil(d);
            if ms > 0xff_ffff {
                return Err(invalid());
            }
            out.write_all(b"ANMF")?;
            out.write_all(&length.to_le_bytes())?;
            out.write_all(&[0; 6])?;
            out.write_all(&(w - 1).to_le_bytes()[..3])?;
            out.write_all(&(h - 1).to_le_bytes()[..3])?;
            out.write_all(&ms.to_le_bytes()[..3])?;
            out.write_all(&[2])?;
            out.write_all(payload)?;
            any = true;
        }
        if !any {
            return Err(invalid());
        }
        let length = u32::try_from(out.stream_position()? - 8).map_err(|_err| invalid())?;
        out.seek(SeekFrom::Start(4))?;
        out.write_all(&length.to_le_bytes())
    }
}
