//! Settings › Permissions. Rendering (including settings search) reads snapshots only.
use super::{
    Page, SettingsPanel,
    rows::{card, group},
};
use crate::{assets::Icon, components::Button, platform::permissions};
use gpui::{AnyElement, Context, prelude::*};
use rust_i18n::t;
use std::io::ErrorKind;

const FOLDERS: [(&str, &str, &str); 6] = [
    ("check-desktop", "Schreibtisch", "Desktop"),
    ("check-documents", "Dokumente", "Documents"),
    ("check-downloads", "Downloads", "Downloads"),
    ("check-pictures", "Bilder", "Pictures"),
    ("check-music", "Musik", "Music"),
    ("check-movies", "Filme", "Movies"),
];

fn status(result: Result<(), ErrorKind>, de: bool) -> &'static str {
    match (result, de) {
        (Ok(()), true) => "Lesbar",
        (Ok(()), false) => "Readable",
        (Err(ErrorKind::PermissionDenied), true) => "Kein Lesezugriff",
        (Err(ErrorKind::PermissionDenied), false) => "Access denied",
        (Err(ErrorKind::NotFound), true) => "Nicht gefunden",
        (Err(ErrorKind::NotFound), false) => "Not found",
        (Err(_), true) => "Lesen fehlgeschlagen",
        (Err(_), false) => "Read failed",
    }
}

impl SettingsPanel {
    fn check_folders(&mut self, mut indices: std::ops::Range<usize>, cx: &mut Context<Self>) {
        if self.checking_folder.is_some() {
            return;
        }
        let Some(mut index) = indices.next() else {
            return;
        };
        self.checking_folder = Some(index);
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                // A denial is a result for this folder. Continue with the next
                // only after macOS has finished the current request.
                #[cfg(not(test))]
                cx.background_spawn(async move { permissions::check(index) })
                    .await;
                let next = indices.next();
                if this
                    .update(cx, |panel, cx| {
                        #[cfg(test)]
                        panel.checked_folders_for_test.push(index);
                        panel.checking_folder = next;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                let Some(i) = next else { break };
                index = i;
            }
        })
        .detach();
    }
}

pub(super) fn overview(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let de = rust_i18n::locale().starts_with("de");
    let busy = p.panel.checking_folder;
    let all = Button::new("check-all", if de { "Alle prüfen" } else { "Check all" })
        .selector("check-all")
        .in_row()
        .key_stop()
        .disabled(busy.is_some())
        .on_click(cx.listener(|panel, _, _, cx| panel.check_folders(0..FOLDERS.len(), cx)));
    let note = if de {
        "Letzter bekannter Lesezugriff. macOS kann für jeden Ordner einzeln um Erlaubnis fragen."
    } else {
        "Last known read access. macOS may ask for permission separately for each folder."
    };
    let mut rows = vec![card(
        Icon::Lock,
        t!("settings.mac_folder_access"),
        Some(note.into()),
        all.into_any_element(),
    )];
    rows.extend(
        FOLDERS
            .into_iter()
            .enumerate()
            .map(|(index, (id, german, english))| {
                let name = if de { german } else { english };
                let (desc, icon) = if busy == Some(index) {
                    (
                        if de {
                            "Prüfung läuft …"
                        } else {
                            "Checking…"
                        }
                        .to_owned(),
                        Icon::Folder,
                    )
                } else if let Some((result, date)) = permissions::last_check(index) {
                    (
                        format!("{} · {date}", status(result, de)),
                        match result {
                            Ok(()) => Icon::Check,
                            Err(ErrorKind::PermissionDenied) => Icon::Lock,
                            _ => Icon::Folder,
                        },
                    )
                } else {
                    (
                        if de { "Nicht geprüft" } else { "Not checked" }.to_owned(),
                        Icon::Folder,
                    )
                };
                let button = Button::new(id, if de { "Prüfen" } else { "Check" })
                    .selector(id)
                    .in_row()
                    .key_stop()
                    .disabled(busy.is_some())
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.check_folders(index..index + 1, cx)
                    }));
                card(icon, name, Some(desc.into()), button.into_any_element())
            }),
    );
    group(None, rows)
}

fn open_button(id: &'static str, full: bool, de: bool) -> AnyElement {
    Button::new(id, if de { "Öffnen …" } else { "Open…" })
        .selector(id)
        .in_row()
        .key_stop()
        .on_click(move |_, _, _| permissions::open_privacy(full))
        .into_any_element()
}

pub(super) fn privacy(_: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    let de = rust_i18n::locale().starts_with("de");
    let desc = if de {
        "Freigaben in den macOS-Systemeinstellungen ändern. Anschließend den Ordner erneut prüfen."
    } else {
        "Change permissions in System Settings, then check the folder again."
    };
    card(
        Icon::Folder,
        if de {
            "Dateien und Ordner"
        } else {
            "Files and Folders"
        },
        Some(desc.into()),
        open_button("privacy-folders", false, de),
    )
}

pub(super) fn full_disk(_: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    let de = rust_i18n::locale().starts_with("de");
    let desc = if de {
        "Status in macOS prüfen. Der Vollzugriff umfasst auch sensible Daten anderer Apps."
    } else {
        "Check the status in macOS. Full access includes sensitive data from other apps."
    };
    card(
        Icon::Lock,
        if de {
            "Festplattenvollzugriff (optional)"
        } else {
            "Full Disk Access (optional)"
        },
        Some(desc.into()),
        open_button("privacy-disk", true, de),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mac_permissions_distinguish_missing_and_denied() {
        assert_eq!(status(Ok(()), true), "Lesbar");
        assert_eq!(
            status(Err(ErrorKind::PermissionDenied), true),
            "Kein Lesezugriff"
        );
        assert_eq!(status(Err(ErrorKind::NotFound), true), "Nicht gefunden");
        assert_eq!(status(Err(ErrorKind::Other), true), "Lesen fehlgeschlagen");
    }
}
