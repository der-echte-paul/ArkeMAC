//! Native Arke menu. GPUI routes commands to the focused workspace first.
use std::time::Instant;

use gpui::{App, Entity, Menu, MenuItem};

use crate::app_windows::{last_window, open_explorer_window};
use crate::explorer::Services;
use crate::settings::SettingsStore;
use crate::workspace::{OpenSettings, Quit};

pub(crate) fn init(store: &Entity<SettingsStore>, services: &Services, cx: &mut App) {
    // When Arke stays running without a focused browser, there is no workspace
    // action handler. Bring back its last window or create one for Settings.
    let services = services.clone();
    cx.on_action(move |_: &OpenSettings, cx| {
        let services = services.clone();
        cx.defer(move |cx| {
            let host = last_window(cx)
                .or_else(|| open_explorer_window(cx, &services, None, None, Instant::now(), None));
            if let Some(host) = host {
                let _ = host.update(cx, |ws, window, cx| {
                    ws.open_settings(&OpenSettings, window, cx);
                    window.activate_window();
                });
                cx.activate(true);
            }
        });
    });
    cx.on_action(|_: &Quit, cx| crate::tray::quit(cx));

    // Menu titles and key equivalents are snapshots of the locale and keymap.
    let state = |store: &Entity<SettingsStore>, cx: &App| {
        let settings = &store.read(cx).settings;
        (
            settings.language,
            settings.shortcuts.get("open_settings").cloned(),
            settings.shortcuts.get("quit").cloned(),
        )
    };
    let mut previous = state(store, cx);
    install(cx);
    cx.observe(store, move |store, cx| {
        let current = state(&store, cx);
        if current != previous {
            previous = current;
            cx.defer(|cx| install(cx));
        }
    })
    .detach();
}

fn install(cx: &App) {
    cx.set_menus([Menu::new("Arke").items([
        MenuItem::action(format!("{}…", t!("settings.title")), OpenSettings),
        MenuItem::separator(),
        MenuItem::action(t!("cmd.quit").into_owned(), Quit),
    ])]);
    #[cfg(arke_sparkle)]
    crate::platform::sparkle::install_menu_item();
}
