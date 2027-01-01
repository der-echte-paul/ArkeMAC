//! Finder and other apps send file URLs before or after applicationDidFinishLaunching.
//! Never send an incoming document back to its default app (which may be Arke).
use std::time::Instant;

use arke_core::takeover::Target;
use gpui::{App, Application};
use objc2_foundation::{NSString, NSURL};

use crate::app_windows::{Asked, last_window, open_explorer_window};
use crate::explorer::{Services, enter};

type Document = (Target, Vec<String>);

pub(crate) fn document(text: &str) -> Option<Document> {
    let url = NSURL::URLWithString(&NSString::from_str(text))?;
    if !url.isFileURL()
        || url.host().is_some_and(|host| {
            let host = host.to_string();
            !host.is_empty() && !host.eq_ignore_ascii_case("localhost")
        })
    {
        return None;
    }
    let path = url.to_file_path()?;
    if !path.is_absolute() {
        return None;
    }
    if let Some(root) = enter::as_folder(&path) {
        return Some((Target::Folder(root), Vec::new()));
    }
    // macOS uses the same content type for x.tar.gz and x.gz. Reveal a plain
    // compressed file or a later volume of a split archive in its parent.
    Some((
        Target::Folder(path.parent()?.to_owned()),
        vec![path.file_name()?.to_str()?.into()],
    ))
}

pub(crate) fn listen(app: &Application) -> flume::Receiver<Document> {
    let (tx, rx) = flume::unbounded();
    app.on_open_urls(move |urls| {
        for url in urls {
            if let Some(asked) = document(&url) {
                let _ = tx.send(asked);
            }
        }
    });
    rx
}

pub(crate) fn follow(rx: flume::Receiver<Document>, services: Services, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok((target, select)) = rx.recv_async().await {
            let asked = Asked {
                target,
                select: select.into_iter().map(Into::into).collect(),
            };
            cx.update(|cx| {
                if let Some(host) = last_window(cx) {
                    let _ = host.update(cx, |ws, window, cx| {
                        ws.open_external(asked.target, asked.select, window, cx);
                        window.activate_window();
                    });
                } else {
                    open_explorer_window(cx, &services, Some(asked), None, Instant::now(), None);
                }
                cx.activate(true);
            });
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn mac_archive_urls_open_inside_the_archive() {
        for suffix in [
            "ZIP", "rar", "7z", "tar", "tgz", "tar.gz", "tar.bz2", "tar.xz", "tar.zst",
        ] {
            let asked = document(&format!("file:///tmp/100%25%20%23%2B.{suffix}")).unwrap();
            assert_eq!(
                asked.0,
                Target::Folder(PathBuf::from(format!("archive:///tmp/100% #+.{suffix}!")))
            );
            assert!(asked.1.is_empty());
        }
        assert!(document("https://example.com/a.zip").is_none());
        assert!(document("file://remote/tmp/a.zip").is_none());
    }

    #[test]
    fn mac_archive_shared_types_are_never_relaunched() {
        for file in ["log.gz", "log.bz2", "log.xz", "log.zst", "a.part2.rar"] {
            let asked = document(&format!("file:///tmp/{file}")).unwrap();
            assert_eq!(asked.0, Target::Folder("/tmp".into()));
            assert_eq!(asked.1, [file]);
        }
    }
}
