//! AppKit tweaks that eframe/winit do not expose: raise the window above
//! Keynote's full-screen slideshow, let it live on every Space, make it
//! click-through, hide it from the Dock, and pin it to a screen's bottom edge.
//! Also turns the window into a panel that never takes focus, and reports the
//! cursor so the bar can accept clicks only over its button.

use anyhow::{Result, anyhow};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{ClassType, MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy, NSColor, NSEvent,
    NSPanel, NSRunningApplication, NSScreen, NSScreenSaverWindowLevel, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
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

extern "C-unwind" fn refuse(_this: &AnyObject, _cmd: Sel) -> Bool {
    Bool::NO
}

/// An `NSPanel` subclass that can never become key or main.
fn panel_class() -> Option<&'static AnyClass> {
    let name = c"TortoiseHarePanel";
    if let Some(cls) = AnyClass::get(name) {
        return Some(cls);
    }
    let mut builder = ClassBuilder::new(name, NSPanel::class())?;
    // SAFETY: both selectors take no arguments and return BOOL.
    unsafe {
        builder.add_method(
            sel!(canBecomeKeyWindow),
            refuse as extern "C-unwind" fn(_, _) -> _,
        );
        builder.add_method(
            sel!(canBecomeMainWindow),
            refuse as extern "C-unwind" fn(_, _) -> _,
        );
    }
    Some(builder.register())
}

/// Turn winit's window into a non-activating panel that never becomes key,
/// so a click on it neither activates this app nor takes keyboard focus from
/// Keynote. Returns false, leaving the window alone, if the swap is not safe.
///
/// This swaps the object's class at runtime (as Key-Value Observing does).
/// That is only sound when neither class adds instance variables to
/// `NSWindow`, which is checked first; winit's own subclass adds none and
/// only overrides the two methods the panel class overrides as well.
pub fn make_nonactivating(window: &NSWindow) -> bool {
    let base = NSWindow::class().instance_size();
    let current = window.class();
    if current.instance_size() != base || NSPanel::class().instance_size() != base {
        return false;
    }
    let Some(panel) = panel_class() else {
        return false;
    };
    // SAFETY: same instance size and no extra ivars on either side (checked
    // above), and the panel class is an `NSWindow` subclass, so every message
    // winit and AppKit send to this object is still understood.
    unsafe { AnyObject::set_class(window, panel) };
    window.setStyleMask(window.styleMask() | NSWindowStyleMask::NonactivatingPanel);
    true
}

/// The bar's view of the macOS window: where the cursor is, and how to give
/// focus back to Keynote if a click activated us anyway.
pub struct Host {
    window: Retained<NSWindow>,
    mtm: MainThreadMarker,
}

impl Host {
    pub fn new(window: Retained<NSWindow>, mtm: MainThreadMarker) -> Self {
        Self { window, mtm }
    }
}

impl crate::ui::Host for Host {
    fn cursor(&self) -> Option<egui::Pos2> {
        let mouse = NSEvent::mouseLocation();
        let f = self.window.frame();
        Some(crate::ui::window_point(
            (mouse.x, mouse.y),
            (f.origin.x, f.origin.y, f.size.height),
        ))
    }

    fn return_focus(&self) -> bool {
        let app = NSApplication::sharedApplication(self.mtm);
        if !app.isActive() {
            return false;
        }
        let keynote = NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &NSString::from_str("com.apple.iWork.Keynote"),
        );
        match keynote.firstObject() {
            Some(k) => {
                k.activateWithOptions(NSApplicationActivationOptions::empty());
            }
            None => app.deactivate(),
        }
        true
    }
}
