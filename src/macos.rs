//! AppKit tweaks that eframe/winit do not expose: raise the window above
//! Keynote's full-screen slideshow, let it live on every Space, make it
//! click-through, hide it from the Dock, and pin it to a screen's bottom edge.

use anyhow::{Result, anyhow};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSColor, NSScreen, NSScreenSaverWindowLevel,
    NSView, NSWindow, NSWindowCollectionBehavior,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Geometry of one attached display, in AppKit points (origin bottom-left).
#[derive(Debug, Clone, Copy)]
pub struct ScreenFrame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub fn screens(mtm: MainThreadMarker) -> Vec<ScreenFrame> {
    NSScreen::screens(mtm)
        .iter()
        .map(|s| {
            let f = s.frame();
            ScreenFrame {
                x: f.origin.x,
                y: f.origin.y,
                width: f.size.width,
                height: f.size.height,
            }
        })
        .collect()
}

/// Resolve the `NSWindow` behind any raw-window-handle provider.
pub fn ns_window(handle: &impl HasWindowHandle) -> Result<Retained<NSWindow>> {
    let handle = handle
        .window_handle()
        .map_err(|e| anyhow!("window handle: {e}"))?;
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return Err(anyhow!("not an AppKit window"));
    };
    // SAFETY: winit hands us a live NSView pointer for this window, and we are
    // on the main thread (eframe's creation callback and `update` both are).
    let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    view.window().ok_or_else(|| anyhow!("NSView has no window"))
}

/// Hide from the Dock and Cmd-Tab; the overlay never wants focus.
pub fn hide_from_dock(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
}

/// Turn a plain borderless window into a full-screen-proof, click-through overlay.
pub fn make_overlay(window: &NSWindow) {
    window.setLevel(NSScreenSaverWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setIgnoresMouseEvents(true);
    window.setOpaque(false);
    window.setHasShadow(false);
    window.setHidesOnDeactivate(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
}

/// Stretch the window across the bottom `height` points of `screen`.
pub fn pin_to_bottom(window: &NSWindow, screen: ScreenFrame, height: f64) {
    let frame = NSRect::new(
        NSPoint::new(screen.x, screen.y),
        NSSize::new(screen.width, height),
    );
    window.setFrame_display(frame, true);
    window.orderFrontRegardless();
}
