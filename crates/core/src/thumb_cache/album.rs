// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! PhotoView folder database integration, modified 2027-01-01. No image
//! database for videos, folder icons, virtual paths or photo-wall metadata.
use super::{ThumbCache, ThumbKey, Thumbnail, encode, folder};
use crate::filetype::{FileKind, kind_for_extension};

fn photo(key: &ThumbKey) -> Option<folder::Key<'_>> {
    let ext = key.path.extension()?.to_str()?.to_ascii_lowercase();
    if kind_for_extension(&ext) != FileKind::Image || !(1..=512).contains(&key.px) {
        return None;
    }
    // The high bit distinguishes provider pictures in Arke's memory cache.
    folder::Key::new(&key.path, key.size & !(1 << 63), key.modified?)
}

fn cached(bytes: &[u8], pixels: u32) -> Option<Thumbnail> {
    use image::ImageFormat::{Jpeg, Png, WebP};
    let format = image::guess_format(bytes).ok()?;
    if !matches!(format, Jpeg | Png | WebP) {
        return None;
    }
    let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let (w, h) = reader.into_dimensions().ok()?;
    if w.max(h) > 512 {
        return None;
    }
    crate::thumbs::decode_photo(bytes, pixels)
        .ok()
        .map(|p| p.image)
}

impl ThumbCache {
    /// Share a database per photo folder with PhotoView. Everything else stays in RAM.
    pub fn photo_folders(memory_budget: usize) -> Self {
        Self {
            folders: true,
            ..Self::new(memory_budget, None)
        }
    }

    /// Reconcile a completed listing or just the former names of moved/deleted
    /// pictures. Called off the UI thread, never for a memory-only cache.
    pub fn prune_photos(&self, dir: &std::path::Path, removed: Option<&[&str]>) {
        if self.folders {
            let _ = folder::prune(dir, removed);
        }
    }

    pub(super) fn load_folder(
        &self,
        key: &ThumbKey,
        source: impl FnOnce() -> Option<Thumbnail>,
    ) -> Option<Thumbnail> {
        let photo = photo(key);
        let hit = photo.as_ref().and_then(|entry| self.requests.read(entry));
        let mut generated = false;
        let thumb = if let Some((px, data)) = &hit
            && *px >= key.px
            && let Some(thumb) = cached(data, key.px)
        {
            if *px == key.px {
                self.memory.lock().insert(key.clone(), data.as_slice().into());
                return Some(thumb);
            }
            thumb
        } else if let Some(thumb) = source() {
            generated = true;
            thumb
        } else {
            // A smaller preview is still useful if the original codec is unavailable.
            cached(&hit?.1, key.px)?
        };
        if let Some(bytes) = encode(&thumb) {
            let bytes: std::sync::Arc<[u8]> = bytes.into();
            if generated && let Some(photo) = photo {
                self.requests.write(&photo, key.px, std::sync::Arc::clone(&bytes));
            }
            self.memory.lock().insert(key.clone(), bytes);
        }
        Some(thumb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn folders_share_only_images_and_reject_stale_records() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join(".photoview.db");
        let make = |name| {
            let path = temp.path().join(name);
            fs::write(&path, b"photo").unwrap();
            ThumbKey {
                modified: path.metadata().unwrap().modified().ok(),
                path,
                size: 5,
                px: 192,
            }
        };
        let cache = ThumbCache::photo_folders(0);
        let source = || Some(Thumbnail {
            width: 192,
            height: 128,
            rgba: [255, 0, 0, 127].repeat(192 * 128),
        });
        cache.load(&make("clip.mp4"), source).unwrap();
        assert!(!db.exists());
        let mut key = make("Bild 1.DNG");
        cache.load(&key, source).unwrap();
        assert!(db.exists());
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 3);
        let second = ThumbCache::photo_folders(0);
        key.px = 96;
        let loaded = second.load(&key, || None).unwrap();
        assert_eq!((loaded.width, loaded.height), (96, 64));
        fs::write(&key.path, b"changed").unwrap();
        key.size = 7;
        assert!(second.load(&key, || None).is_none());
        let database = folder::Key::new(&key.path, 5, key.modified.unwrap()).unwrap();
        second.prune_photos(temp.path(), Some(&["Bild 1.DNG"]));
        assert!(database.read().is_some(), "a hidden or restored file still exists");
        fs::remove_file(&key.path).unwrap();
        second.prune_photos(temp.path(), None);
        assert!(database.read().is_none());
        let another = make("other.png");
        second.load(&another, source).unwrap();
        fs::rename(&another.path, temp.path().join("new.png")).unwrap();
        second.prune_photos(temp.path(), Some(&["other.png"]));
        assert!(second.load(&another, || None).is_none());
    }
}
