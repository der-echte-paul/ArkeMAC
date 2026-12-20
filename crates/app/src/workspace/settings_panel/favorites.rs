//! Edit the sidebar's existing folder pins, including folders below the tiles.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AnyElement, Context, PathPromptOptions, div, prelude::*};
use rust_i18n::t;

use super::{
    Page, SettingsPanel,
    rows::{card, group, set, text_button},
};
use crate::assets::Icon;
use crate::components::{IconButton, IconButtonSize, Switch};
use crate::settings::{Settings, SidebarSection};
use crate::shell::{KnownFolder, Place, PlaceKind};
use crate::workspace::{sidebar, tooltip};

fn folders(s: &Settings, places: &[Place]) -> Vec<PathBuf> {
    let mut paths = s.tiles(places);
    paths.extend(s.pinned.iter().filter(|p| !s.is_favorite_file(p)).cloned());
    paths
}

// Swap the folders in their existing slots, keeping file pins and the tile count intact.
fn move_folder(s: &mut Settings, places: &[Place], path: &Path, up: bool) {
    let mut paths = folders(s, places);
    let Some(from) = paths.iter().position(|p| p == path) else {
        return;
    };
    let Some(to) = from
        .checked_add_signed(if up { -1 } else { 1 })
        .filter(|&i| i < paths.len())
    else {
        return;
    };
    paths.swap(from, to);
    let list = paths.split_off(s.tiles(places).len());
    s.favorites = Some(paths);
    let files = &s.favorite_files;
    for (slot, folder) in s.pinned.iter_mut().filter(|p| !files.contains(p)).zip(list) {
        *slot = folder;
    }
}

fn add(s: &mut Settings, places: &[Place], path: &Path) {
    s.pin(path, places);
    s.set_hidden(SidebarSection::Favorites, false);
}

fn picker(places: Arc<[Place]>) -> AnyElement {
    text_button(
        "add-favorite-folder",
        t!("settings.add_favorite_folder"),
        move |_, _, cx| {
            let selection = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: true,
                prompt: None,
            });
            let places = Arc::clone(&places);
            cx.spawn(async move |cx| {
                if let Ok(Ok(Some(paths))) = selection.await {
                    cx.update(|cx| {
                        set(cx, |s| {
                            for path in paths {
                                add(s, &places, &path);
                            }
                        })
                    });
                }
            })
            .detach();
        },
    )
}

pub(super) fn editor(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let places = p
        .panel
        .workspace
        .read_with(cx, |ws, cx| Arc::clone(&ws.active_view().read(cx).places))
        .unwrap_or_default();
    let mut paths = folders(p.s, &places);
    let count = paths.len();
    let defaults: Vec<_> = places
        .iter()
        .filter(|p| matches!(p.kind, PlaceKind::Folder(k) if k != KnownFolder::Profile))
        .map(|p| &p.path)
        .collect();
    for path in &defaults {
        if !paths.contains(path) {
            paths.push((*path).clone());
        }
    }
    let mut rows = Vec::new();
    for (i, (path, label, icon)) in sidebar::named_favorites(p.s, &places, paths)
        .into_iter()
        .enumerate()
    {
        let standard = defaults.contains(&&path);
        let mut controls = div().flex().items_center().gap(crate::theme::s_4());
        if i < count {
            for up in [true, false] {
                let (id, title) = if up {
                    ("favorite-up", t!("layout.move_up"))
                } else {
                    ("favorite-down", t!("layout.move_down"))
                };
                let places = Arc::clone(&places);
                let path = path.clone();
                controls = controls.child(
                    IconButton::new((id, i), Icon::ArrowUp, title.to_string())
                        .selector(format!("{id}-{i}"))
                        .size(IconButtonSize::Compact)
                        .quiet()
                        .key_stop()
                        .tooltip(tooltip(title.into_owned()))
                        .turn(if up { 0. } else { std::f32::consts::PI })
                        .disabled(if up { i == 0 } else { i + 1 == count })
                        .on_click(move |_, _, cx| set(cx, |s| move_folder(s, &places, &path, up))),
                );
            }
        }
        let desc = (!standard).then(|| path.display().to_string().into());
        let places = Arc::clone(&places);
        controls = if standard {
            controls.child(
                Switch::new(
                    gpui::SharedString::from(format!("favorite-folder-{}", path.display())),
                    i < count,
                )
                .key_stop()
                .label(label.clone())
                .on_toggle(move |on, _, cx| {
                    set(cx, |s| {
                        if on {
                            add(s, &places, &path);
                        } else {
                            s.unpin(&path, &places);
                        }
                    })
                }),
            )
        } else {
            controls.child(
                IconButton::new(
                    ("favorite-remove", i),
                    Icon::Close,
                    t!("sidebar.remove_favorite").into_owned(),
                )
                .key_stop()
                .quiet()
                .selector(format!("favorite-remove-{i}"))
                .tooltip(tooltip(t!("sidebar.remove_favorite").into_owned()))
                .on_click(move |_, _, cx| set(cx, |s| s.unpin(&path, &places))),
            )
        };
        rows.push(card(icon, label, desc, controls.into_any_element()));
    }
    rows.push(card(
        Icon::Folder,
        t!("settings.folders"),
        None,
        picker(places),
    ));
    group(Some(t!("sidebar.favorites")), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_cross_tile_boundary_without_displacing_files() {
        let mut s = Settings::default();
        let a = PathBuf::from("/Applications");
        let b = PathBuf::from("/work");
        let file = PathBuf::from("/notes.txt");
        s.favorites = Some(vec![a.clone()]);
        s.pin_file(&file);
        s.pinned.push(b.clone());
        move_folder(&mut s, &[], &b, true);
        assert_eq!(s.tiles(&[]), [b.clone()]);
        assert_eq!(s.pinned, [file.clone(), a.clone()]);
        move_folder(&mut s, &[], &b, false);
        assert_eq!(folders(&s, &[]), [a.clone(), b.clone()]);
        s.set_favorites_in_list(true, &[]);
        move_folder(&mut s, &[], &a, false);
        assert!(s.favorites_in_list());
        assert_eq!(s.pinned, [b, file, a]);
    }

    #[test]
    fn add_reveals_favorites_and_avoids_duplicates() {
        let mut s = Settings::default();
        let path = Path::new("/work");
        s.set_hidden(SidebarSection::Favorites, true);
        add(&mut s, &[], path);
        add(&mut s, &[], path);
        assert!(!s.is_hidden(SidebarSection::Favorites));
        assert_eq!(folders(&s, &[]), [path]);
    }
}
