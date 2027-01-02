// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! GPUI tests: network drives Windows remembers but that aren't connected (#1972, #2453). They are
//! listed as such without asking their server; opening or expanding one connects it, and when that
//! fails the reason is shown.

use std::sync::atomic::AtomicUsize;

use super::screen::Screen;
use super::*;

const Z: &str = r"Z:\";
/// As a screen reader reads the drive while it is connected.
const NAME: &str = "Films (Z:)";

/// The network where `Z:` is mapped to a share its server doesn't have any more.
#[derive(Default)]
struct ShareGone {
    /// Times a drive was to be connected.
    asked: AtomicUsize,
}

impl ShareGone {
    fn error() -> std::io::Error {
        const BAD_NET_NAME: i32 = 67;
        std::io::Error::from_raw_os_error(BAD_NET_NAME)
    }

    /// What the user is told of it.
    fn reason() -> String {
        arke_core::net::describe(&Self::error(), true).0
    }
}

impl arke_core::net::NetProbe for ShareGone {
    fn unc(&self, path: &Path) -> Option<PathBuf> {
        path.starts_with(Z).then(|| PathBuf::from(r"\\nas\films"))
    }
    fn reach(&self, _server: &str) -> arke_core::net::Reach {
        arke_core::net::Reach::Up
    }
    fn reconnect(&self, path: &Path) -> Option<std::io::Result<()>> {
        assert!(!arke_core::fs::is_ui_thread(), "connected on the UI thread");
        path.starts_with(Z).then(|| {
            self.asked.fetch_add(1, Ordering::SeqCst);
            Err(Self::error())
        })
    }
}

struct Window<'a> {
    fs: Arc<FakeFs>,
    shell: Arc<FakeShell>,
    probe: Arc<ShareGone>,
    ws: Entity<Workspace>,
    view: Entity<Explorer>,
    cx: &'a mut VisualTestContext,
}

/// A window on `C:\t` whose sidebar lists `Z:`, not connected, and has drawn it as such.
fn window(cx: &mut TestAppContext) -> Window<'_> {
    let fs = FakeFs::new();
    fs.insert_many(r"C:\t", 1);
    let shell = Arc::new(FakeShell::default());
    shell.extra_places.lock().push(Place {
        label: NAME.to_owned(),
        path: PathBuf::from(Z),
        kind: PlaceKind::Drive {
            remote: true,
            // As it was the last time it was connected.
            space: Some((1 << 30, 2 << 30)),
        },
    });
    shell.unconnected_drives.lock().push(PathBuf::from(Z));
    let probe = Arc::new(ShareGone::default());
    *shell.net_probe.lock() = Some(Arc::clone(&probe) as Arc<dyn arke_core::net::NetProbe>);
    let (ws, cx) = setup_workspace_with(cx, Arc::clone(&fs), Arc::clone(&shell), r"C:\t");
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(r"C:\t"));
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    wait_for_mark(cx, true);
    Window {
        fs,
        shell,
        probe,
        ws,
        view,
        cx,
    }
}

/// Waits until a drive is drawn with the mark of one that isn't connected, or none is.
fn wait_for_mark(cx: &mut VisualTestContext, marked: bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        cx.run_until_parked();
        if cx.debug_bounds("drive-badge Unconnected").is_some() == marked {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "marked: {marked} expected, known as unconnected: {}",
            crate::drive_looks::is_unconnected(Path::new(Z))
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn unconnected_name() -> String {
    format!("{NAME}, {}", t!("sidebar.drive_unconnected"))
}

/// The control with `role` labelled `name` is shown.
fn reads(cx: &mut VisualTestContext, role: &str, name: &str) -> bool {
    screen::connect(cx);
    Screen::read(cx).with_role(role).any(|n| n.label() == name)
}

/// The sidebar, Home and the collapsed sidebar all say so, without the space it had the last time,
/// and nothing asks its server; once it is connected they say so no longer.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_drive_that_isnt_connected_is_listed_as_such(cx: &mut TestAppContext) {
    let Window {
        shell, probe, cx, ..
    } = window(cx);
    let unconnected = unconnected_name();
    assert!(reads(cx, "TreeItem", &unconnected), "the sidebar");
    assert!(cx.debug_bounds("drive usage bar").is_none(), "no space");
    open_home(cx, false);
    assert!(reads(cx, "Button", &unconnected), "Home, with no space");
    assert_eq!(probe.asked.load(Ordering::SeqCst), 0, "only listed");

    // Connected by another program: the list is read again.
    shell.unconnected_drives.lock().clear();
    cx.cx.update(crate::workspace::reload_places_everywhere);
    wait_for_mark(cx, false);
    assert!(reads(cx, "TreeItem", NAME), "the sidebar");
    assert!(!reads(cx, "Button", &unconnected), "Home");

    shell.unconnected_drives.lock().push(PathBuf::from(Z));
    // From outside the window, as a drive's news comes: a window being updated is passed over.
    cx.cx.update(|cx| {
        crate::workspace::reload_places_everywhere(cx);
        crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.sidebar_collapsed = true, cx);
        });
    });
    // Home, which is still shown, has the mark.
    wait_for_mark(cx, true);
    let button: &'static str = format!("rail {unconnected}").leak();
    assert!(cx.debug_bounds(button).is_some(), "the column of icons");
}

/// #3029: a mapped drive whose server goes away while Arke runs is marked once the user comes back
/// to Arke, and stays marked when the list is read again, until it answers. One whose connection
/// Windows only let go for not being used isn't.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_drive_whose_server_goes_away_is_marked(cx: &mut TestAppContext) {
    fn come_back(cx: &mut VisualTestContext) {
        cx.deactivate_window();
        cx.run_until_parked();
        cx.update(|window, _| window.activate_window());
    }
    let Window { shell, cx, .. } = window(cx);
    let z = PathBuf::from(Z);
    let space = (z.clone(), (1 << 30, 2 << 30));
    shell.unconnected_drives.lock().clear();
    shell.disk_free.lock().push(space.clone());
    cx.cx.update(crate::workspace::reload_places_everywhere);
    wait_for_mark(cx, false);

    // Idle: it still answers.
    shell.lost_connections.lock().push(z);
    let answered = shell.disk_free.lock().len();
    come_back(cx);
    std::thread::sleep(Duration::from_millis(200));
    wait_for_mark(cx, false);

    shell.disk_free.lock().truncate(answered - 1);
    come_back(cx);
    wait_for_mark(cx, true);
    cx.cx.update(crate::workspace::reload_places_everywhere);
    std::thread::sleep(Duration::from_millis(200));
    wait_for_mark(cx, true);
    assert!(reads(cx, "TreeItem", &unconnected_name()), "the sidebar");

    shell.lost_connections.lock().clear();
    shell.disk_free.lock().push(space);
    come_back(cx);
    wait_for_mark(cx, false);
}

/// Expanding it in the sidebar connects it; it closes again when that fails, with its arrow, and
/// the pane says why over the folder it shows.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_drive_that_cant_be_connected_closes_and_says_why(cx: &mut TestAppContext) {
    let Window {
        probe,
        ws,
        view,
        cx,
        ..
    } = window(cx);
    let reason = ShareGone::reason();
    click_drawn(cx, r"chev-0-Z:\");
    wait_until(cx, &view, "the reason", |v| {
        v.error.as_deref().is_some_and(|e| e.contains(&reason))
    });
    assert_eq!(probe.asked.load(Ordering::SeqCst), 1);
    assert!(view.update(cx, |v, _| loaded(r"C:\t")(v)), "stays");
    ws.update(cx, |ws, cx| {
        let sidebar = ws.sidebar().read(cx);
        let z = Path::new(Z);
        assert!(!sidebar.tree().is_open(z, false));
        assert!(!sidebar.tree().is_leaf(z), "it can be expanded again");
    });
}

/// Opening it says why it can't be connected, not that the disk in it can't be read: the disk is
/// not here to be asked about.
#[gpui::test]
#[cfg_attr(not(windows), ignore = "Windows drive letters")]
fn a_drive_that_cant_be_connected_isnt_taken_for_a_broken_disk(cx: &mut TestAppContext) {
    let Window {
        fs,
        shell,
        view,
        cx,
        ..
    } = window(cx);
    shell
        .broken_drives
        .lock()
        .push((PathBuf::from(Z), crate::shell::DriveFault::Unformatted));
    let listed = fs.listings_of(Path::new(r"C:\t"));
    let reason = ShareGone::reason();
    view.update(cx, |v, cx| v.navigate(PathBuf::from(Z), NavKind::New, cx));
    wait_until(cx, &view, "the reason", |v| {
        v.error.as_deref().is_some_and(|e| e.contains(&reason))
    });
    // Listed again only after the answer about the drive.
    wait_shell_in(cx, "the folder shown is listed again", || {
        fs.listings_of(Path::new(r"C:\t")) > listed
    });
    assert!(view.update(cx, |v, _| v.failed.is_none()), "no other page");
}

/// Three states of the same drive letter: mapped, released, or reassigned.
struct MappingProbe {
    target: parking_lot::Mutex<Option<PathBuf>>,
    restores: AtomicUsize,
}

impl arke_core::net::NetProbe for MappingProbe {
    fn unc(&self, path: &Path) -> Option<PathBuf> {
        if path != Path::new(Z) {
            return None;
        }
        assert!(!arke_core::fs::is_ui_thread());
        self.target.lock().clone()
    }

    fn reach(&self, _: &str) -> arke_core::net::Reach {
        arke_core::net::Reach::Up
    }

    fn reconnect(&self, path: &Path) -> Option<std::io::Result<()>> {
        assert!(!arke_core::fs::is_ui_thread());
        assert_eq!(path, Path::new(Z));
        self.restores.fetch_add(1, Ordering::SeqCst);
        Some(Ok(()))
    }
}

#[gpui::test]
fn windows_mapping_buttons_save_disconnect_restore_and_remove(cx: &mut TestAppContext) {
    use crate::settings::Settings;
    const SHARE: &str = r"\\nas\films";
    let fs = FakeFs::new();
    let start = if cfg!(windows) { r"C:\start" } else { "/start" };
    fs.insert_dir(start, vec![file("item", 1)]);
    let shell = Arc::new(FakeShell::default());
    let drive = Place {
        label: NAME.to_owned(),
        path: Z.into(),
        kind: PlaceKind::Drive {
            remote: true,
            space: None,
        },
    };
    shell.extra_places.lock().push(drive.clone());
    let probe = Arc::new(MappingProbe {
        target: parking_lot::Mutex::new(Some(SHARE.into())),
        restores: AtomicUsize::new(0),
    });
    *shell.net_probe.lock() = Some(Arc::clone(&probe) as Arc<dyn arke_core::net::NetProbe>);
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), start);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "start", loaded(start));
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    screen::connect(cx);
    let eject = r"eject-Z:\";
    let reconnect = r"reconnect-\\nas\films";
    super::kit::draw_until(cx, "disconnect button", |cx| {
        crate::drive_looks::mapping(Path::new(Z)).is_some() && cx.debug_bounds(eject).is_some()
    });
    let position = cx.debug_bounds(eject).unwrap().center();

    // The local snapshot must not be trusted after a drive was reassigned.
    *probe.target.lock() = Some(r"\\other\private".into());
    click_drawn(cx, eject);
    wait_until(cx, &view, "letter busy", |v| {
        v.notice
            .text
            .as_ref()
            .is_some_and(|s| s.contains(&*t!("net.letter_used")))
    });
    assert!(shell.net_disconnects.lock().is_empty());
    *probe.target.lock() = Some(SHARE.into());

    // A nonpersistent Windows mapping disappears entirely after disconnect.
    shell.extra_places.lock().clear();
    click_drawn(cx, eject);
    super::kit::draw_until(cx, "temporary share", |cx| {
        cx.debug_bounds(reconnect).is_some()
    });
    assert_eq!(*shell.net_disconnects.lock(), [PathBuf::from(Z)]);
    assert!(shell.net_forgotten.lock().is_empty());
    assert!(settings(cx).windows_drives.is_empty());
    assert_eq!(cx.debug_bounds(reconnect).unwrap().center(), position);
    *probe.target.lock() = None;
    let label = format!(
        "sidebar {} (Z:)",
        crate::place_names::share_label(Path::new(SHARE))
    );
    side_menus::right_click(cx, &label);
    side_menus::pick(cx, &t!("sidebar.save_share"));
    let saved: Settings =
        serde_json::from_str(&serde_json::to_string(&settings(cx)).unwrap()).unwrap();
    assert_eq!(saved.windows_drives.get(Path::new(SHARE)), Some(&'Z'));
    super::kit::change(cx, |s| s.windows_drives.clear());
    assert!(cx.debug_bounds(reconnect).is_none());
    super::kit::change(cx, |s| *s = saved);

    // Recreate a missing mapping using its original share and drive letter.
    shell.extra_places.lock().push(drive);
    click_drawn(cx, reconnect);
    wait_until(cx, &view, "remapped", |v| v.places.len() == 2);
    let requests = shell.net_connects.lock().clone();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].share, Path::new(SHARE));
    assert_eq!(requests[0].drive, Some('Z'));
    assert!(requests[0].credentials.is_none());
    *probe.target.lock() = Some(SHARE.into());
    shell.unconnected_drives.lock().push(Z.into());
    ws.update(cx, |ws, cx| ws.reload_all_places(cx));
    let restore = r"reconnect-Z:\";
    super::kit::draw_until(cx, "remembered mapping", |cx| {
        cx.debug_bounds(restore).is_some()
    });
    assert!(cx.debug_bounds(reconnect).is_none());
    shell.unconnected_drives.lock().clear();
    click_drawn(cx, restore);
    super::kit::draw_until(cx, "restored", |cx| cx.debug_bounds(eject).is_some());
    assert_eq!(probe.restores.load(Ordering::SeqCst), 1);
    assert_eq!(shell.net_connects.lock().len(), 1);
    assert!(view.read_with(cx, |v, _| loaded(start)(v)));

    check_permanent_removal(cx, &shell, &view, reconnect);
}

fn check_permanent_removal(
    cx: &mut VisualTestContext,
    shell: &FakeShell,
    view: &Entity<Explorer>,
    reconnect: &'static str,
) {
    let row = "sidebar Films (Z:)";
    side_menus::right_click(cx, row);
    assert!(
        !side_menus::labels(cx)
            .unwrap()
            .contains(&t!("sidebar.save_share").to_string())
    );
    side_menus::pick(cx, &t!("sidebar.remove_drive"));
    cx.cx.simulate_prompt_answer(&t!("confirm.cancel"));
    cx.run_until_parked();
    assert!(shell.net_forgotten.lock().is_empty());
    assert_eq!(settings(cx).windows_drives.len(), 1);
    side_menus::right_click(cx, row);
    side_menus::pick(cx, &t!("sidebar.remove_drive"));
    shell.extra_places.lock().clear();
    cx.cx.simulate_prompt_answer(&t!("sidebar.remove_drive"));
    wait_until(cx, view, "removed", |v| v.places.len() == 1);
    assert_eq!(*shell.net_forgotten.lock(), [PathBuf::from(Z)]);
    assert!(settings(cx).windows_drives.is_empty());
    assert!(cx.debug_bounds(reconnect).is_none());
}
