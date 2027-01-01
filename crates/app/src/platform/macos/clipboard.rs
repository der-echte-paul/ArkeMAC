//! Finder exchanges one public.file-url per item. Cut is local to this pasteboard generation.
use crate::shell::{ClipboardFiles, ShellError};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardWriting};
use objc2_foundation::{NSArray, NSURL, ns_string};
use parking_lot::Mutex;
use std::io;

static CUT: Mutex<Option<isize>> = Mutex::new(None);

fn failed() -> ShellError {
    io::Error::other("NSPasteboard").into()
}

fn write(board: &NSPasteboard, files: &ClipboardFiles) -> Result<u32, ShellError> {
    let mut objects: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = Vec::new();
    for path in &files.paths {
        let url = NSURL::from_file_path(path).ok_or_else(failed)?;
        let item = NSPasteboardItem::new();
        if !item.setString_forType(
            &*url.absoluteString().ok_or_else(failed)?,
            ns_string!("public.file-url"),
        ) {
            return Err(failed());
        }
        objects.push(ProtocolObject::from_retained(item));
    }
    let mut cut = CUT.lock();
    board.clearContents();
    if !board.writeObjects(&NSArray::from_retained_slice(&objects)) {
        return Err(failed());
    }
    let seq = board.changeCount();
    *cut = files.cut.then_some(seq);
    Ok(seq as u32)
}

fn read(board: &NSPasteboard) -> Result<Option<(ClipboardFiles, u32)>, ShellError> {
    let seq = board.changeCount();
    let Some(items) = board.pasteboardItems() else {
        return Ok(None);
    };
    let mut paths = Vec::new();
    for item in items.iter() {
        let Some(text) = item.stringForType(ns_string!("public.file-url")) else {
            continue;
        };
        let url = NSURL::URLWithString(&text).ok_or_else(failed)?;
        if !url.isFileURL()
            || url
                .host()
                .is_some_and(|host| !host.is_empty() && host.to_string() != "localhost")
        {
            return Err(failed());
        }
        let path = url.to_file_path().ok_or_else(failed)?;
        if !path.is_absolute() || path.file_name().is_none() {
            return Err(failed());
        }
        paths.push(path);
    }
    if paths.is_empty() {
        return Ok(None);
    }
    let cut = *CUT.lock() == Some(seq);
    if board.changeCount() != seq {
        return Err(failed());
    }
    Ok(Some((ClipboardFiles { paths, cut }, seq as u32)))
}

pub(crate) fn set(files: &ClipboardFiles) -> Result<u32, ShellError> {
    autoreleasepool(|_| write(&NSPasteboard::generalPasteboard(), files))
}
pub(crate) fn get() -> Result<Option<(ClipboardFiles, u32)>, ShellError> {
    autoreleasepool(|_| read(&NSPasteboard::generalPasteboard()))
}
pub(crate) fn set_text(text: &str) -> Result<(), ShellError> {
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        let mut cut = CUT.lock();
        *cut = None;
        board.clearContents();
        if board.setString_forType(
            &objc2_foundation::NSString::from_str(text),
            ns_string!("public.utf8-plain-text"),
        ) {
            Ok(())
        } else {
            Err(failed())
        }
    })
}

pub(crate) fn seq() -> u32 {
    autoreleasepool(|_| NSPasteboard::generalPasteboard().changeCount() as u32)
}
pub(crate) fn clear(seq: u32) {
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        if board.changeCount() as u32 == seq {
            board.clearContents();
        }
    });
}
pub(crate) fn has_files() -> bool {
    autoreleasepool(|_| {
        NSPasteboard::generalPasteboard()
            .availableTypeFromArray(&NSArray::from_slice(&[ns_string!("public.file-url")]))
            .is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_pasteboard_round_trip() {
        autoreleasepool(|_| {
            let board = NSPasteboard::pasteboardWithUniqueName();
            let files = ClipboardFiles {
                paths: vec!["/tmp/A #1".into(), "/tmp/文.txt".into()],
                cut: true,
            };
            let seq = write(&board, &files).unwrap();
            assert_eq!(read(&board).unwrap(), Some((files, seq)));
            board.clearContents();
            assert!(read(&board).unwrap().is_none());
        });
    }
}
