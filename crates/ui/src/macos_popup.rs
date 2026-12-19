//! GPUI's Mac window bounds are relative to the top left of the owning screen.
//! AppKit uses global points measured from the bottom left.
use crate::popup::{InFront, Monitor, ScreenRect};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSPanel, NSScreen, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize};

fn window(number: isize) -> Option<Retained<NSWindow>> {
    NSApplication::sharedApplication(MainThreadMarker::new()?).windowWithWindowNumber(number)
}

fn screen() -> Option<Retained<NSScreen>> {
    let mtm = MainThreadMarker::new()?;
    NSApplication::sharedApplication(mtm)
        .mainWindow()
        .and_then(|w| w.screen())
        .or_else(|| NSScreen::mainScreen(mtm))
}

pub(crate) fn monitors() -> Vec<Monitor> {
    let Some(screen) = screen() else {
        return Vec::new();
    };
    let frame = screen.frame();
    let scale = screen.backingScaleFactor();
    let px = |v: f64| (v * scale).round() as i32;
    let rect = |r: NSRect| {
        ScreenRect::new(
            px(r.origin.x - frame.origin.x),
            px(frame.origin.y + frame.size.height - r.origin.y - r.size.height),
            px(r.size.width),
            px(r.size.height),
        )
    };
    vec![Monitor {
        bounds: rect(frame),
        work: rect(screen.visibleFrame()),
        scale: scale as f32,
    }]
}

pub(crate) fn move_popup(number: isize, rect: ScreenRect) {
    let (Some(window), Some(screen)) = (window(number), screen()) else {
        return;
    };
    // GPUI creates a titled NSPanel even with titlebar: None. Arke already
    // paints the rounded menu and shadow inside the transparent margins.
    if window.styleMask().contains(NSWindowStyleMask::Titled) {
        window.setStyleMask(NSWindowStyleMask::NonactivatingPanel);
        window.setHasShadow(false);
        // NonactivatingPanel alone still lets a click make the panel key.
        // Keep keyboard focus in the owner so its activation observer does
        // not dismiss the menu between mouse-down and mouse-up.
        if let Some(panel) = window.downcast_ref::<NSPanel>() {
            panel.setBecomesKeyOnlyIfNeeded(true);
        }
    }
    let frame = screen.frame();
    let pt = |v: i32| f64::from(v) / screen.backingScaleFactor();
    let origin = NSPoint::new(
        frame.origin.x + pt(rect.left),
        frame.origin.y + frame.size.height - pt(rect.bottom),
    );
    window.setFrame_display(
        NSRect::new(origin, NSSize::new(pt(rect.width()), pt(rect.height()))),
        true,
    );
    if !window.isVisible() {
        window.orderFront(None);
    }
}
pub(crate) fn pass_mouse_through(number: isize) {
    if let Some(window) = window(number) {
        window.setIgnoresMouseEvents(true);
    }
}
// PopupView handles presses on the shadow.
pub(crate) const fn set_hit_area(_: isize, _: ScreenRect) {}
pub(crate) fn whose_in_front(number: isize) -> InFront {
    if window(number).is_some_and(|w| w.isKeyWindow()) {
        InFront::This
    } else {
        InFront::Other
    }
}
pub(crate) const fn in_front() -> &'static str {
    "AppKit"
}
