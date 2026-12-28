//! Sparkle stores preferences in the host app's NSUserDefaults.
unsafe extern "C" {
    fn arke_sparkle_install_menu_item(german: bool);
    fn arke_sparkle_started() -> bool;
    fn arke_sparkle_check();
    fn arke_sparkle_automatic() -> bool;
    fn arke_sparkle_set_automatic(enabled: bool);
}

pub(crate) fn install_menu_item() {
    // SAFETY: GPUI installs menus on the main thread.
    unsafe { arke_sparkle_install_menu_item(rust_i18n::locale().starts_with("de")) }
}

pub(crate) fn started() -> bool {
    // SAFETY: settings render on the main thread.
    unsafe { arke_sparkle_started() }
}

pub(crate) fn check() {
    // SAFETY: invoked from the settings button on the main thread.
    unsafe { arke_sparkle_check() }
}

pub(crate) fn automatic() -> bool {
    // SAFETY: settings render on the main thread.
    unsafe { arke_sparkle_automatic() }
}

pub(crate) fn set_automatic(enabled: bool) {
    // SAFETY: invoked from the settings switch on the main thread.
    unsafe { arke_sparkle_set_automatic(enabled) }
}
