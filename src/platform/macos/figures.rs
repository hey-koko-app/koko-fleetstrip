//! What roams the screen on macOS: for each figure a small window with nothing but
//! its picture in it, above other windows and on every Space, but not over an app that has
//! a Space to itself. A click goes through it to what is under it, unless the pointer is on
//! the figure. Here is also where the windows of all apps and the pointer are, which
//! takes no leave of the user.

use super::cf::{self, Cf};
use super::floating::{at_once, image};
use crate::render::Rect;
use crate::roam::{Area, Figure, Mouse, Window};
use core_foundation_sys::base::CFTypeRef;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSColorSpace, NSEvent, NSFloatingWindowLevel, NSPanel, NSResponder, NSScreen, NSView, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CFType};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_foundation::{NSObject, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, kCAGravityResize};
use std::collections::HashMap;
use std::rc::Rc;

// MARK: What is on the screen

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFTypeRef;
    fn CGEventCreate(source: *const std::ffi::c_void) -> CFTypeRef;
    fn CGEventGetLocation(event: CFTypeRef) -> Point;
}

/// The windows on the screen that are on show now, without those of the desktop.
const ON_SCREEN: u32 = 1 | 1 << 4;
/// Windows smaller than this are none to stand on: tool tips and the like.
const SMALLEST: (f32, f32) = (100.0, 60.0);

/// The ordinary windows of all apps on the screen, the one in front first, in
/// points from the main screen's top left corner.
pub fn windows_on_screen() -> Vec<Window> {
    // SAFETY: the array returned is owned by Cf; its items are borrowed from it.
    let Some(all) = Cf::owned(unsafe { CGWindowListCopyWindowInfo(ON_SCREEN, 0) }) else { return Vec::new() };
    let window = |w: CFTypeRef| {
        let number = |key| cf::to_i64(cf::get(w, key));
        if number("kCGWindowLayer")? != 0 || cf::to_f64(cf::get(w, "kCGWindowAlpha")).is_some_and(|a| a < 0.05) {
            return None;
        }
        let bounds = cf::get(w, "kCGWindowBounds");
        let side = |key| cf::to_f64(cf::get(bounds, key)).map(|v| v as f32);
        let rect = Rect::new(side("X")?, side("Y")?, side("Width")?, side("Height")?);
        let id = number("kCGWindowNumber")? as u32;
        (rect.w >= SMALLEST.0 && rect.h >= SMALLEST.1).then_some(Window { id, pid: number("kCGWindowOwnerPID")? as i32, rect })
    };
    cf::items(all.ptr()).into_iter().filter_map(window).collect()
}

/// Where the pointer is, in points from the main screen's top left corner.
pub fn pointer() -> (f32, f32) {
    // SAFETY: an event of no source is made with what holds now; it is owned by Cf.
    unsafe { Cf::owned(CGEventCreate(std::ptr::null())).map_or((0.0, 0.0), |e| {
        let p = CGEventGetLocation(e.ptr());
        (p.x as f32, p.y as f32)
    }) }
}

// MARK: The windows of the figures

/// What the mouse does to which figure, and where on the screen.
type OnMouse = Rc<dyn Fn(u64, Mouse, (f32, f32))>;

struct Ivars {
    id: u64,
    on_mouse: OnMouse,
}

define_class!(
    // SAFETY: NSView has no subclassing requirements, and FigureView does not implement Drop.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct FigureView;

    impl FigureView {
        /// The app in front stays there, and the click counts all the same.
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            self.says(Mouse::Down);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, _event: &NSEvent) {
            self.says(Mouse::Drag);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            self.says(Mouse::Up);
        }
    }
);

impl FigureView {
    fn new(mtm: MainThreadMarker, id: u64, on_mouse: OnMouse) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars { id, on_mouse });
        // SAFETY: the designated initializer of NSView.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// Where the pointer is now, not where it was in the window as the event came about: that moves along.
    fn says(&self, what: Mouse) {
        let p = NSEvent::mouseLocation();
        (self.ivars().on_mouse)(self.ivars().id, what, (p.x as f32, (main_height(self.mtm()) - p.y) as f32));
    }
}

/// The height of the main screen, from whose lower left corner AppKit counts.
fn main_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm).firstObject().map_or(0.0, |s| s.frame().size.height)
}

struct One {
    window: Retained<NSPanel>,
    layer: Retained<CALayer>,
}

/// The figures on the screen.
pub struct Figures {
    mtm: MainThreadMarker,
    on_mouse: OnMouse,
    space: Option<CFRetained<CGColorSpace>>,
    all: HashMap<u64, One>,
}

impl Figures {
    /// `on_mouse` hears what the mouse does to one. To be made on the main thread, where AppKit runs.
    pub fn new(on_mouse: impl Fn(u64, Mouse, (f32, f32)) + 'static) -> Self {
        let mtm = MainThreadMarker::new().expect("figures live on the main thread");
        // SAFETY: reading an immutable CoreGraphics constant.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        Self { mtm, on_mouse: Rc::new(on_mouse), space, all: HashMap::new() }
    }

    /// The main screen, which has the menu bar.
    pub fn area(&self) -> Option<Area> {
        let screen = NSScreen::screens(self.mtm).firstObject()?;
        let (all, free) = (screen.frame(), screen.visibleFrame());
        let top = all.size.height - free.origin.y - free.size.height;
        Some(Area {
            free: Rect::new(free.origin.x as f32, top as f32, free.size.width as f32, free.size.height as f32),
            screen: (all.size.width as f32, all.size.height as f32),
            scale: screen.backingScaleFactor() as f32,
        })
    }

    fn create(&self, id: u64) -> One {
        let mtm = self.mtm;
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(NSPanel::alloc(mtm), NSRect::ZERO, style, NSBackingStoreType::Buffered, false);
        // SAFETY: kept in a Retained and only ordered out.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setLevel(NSFloatingWindowLevel);
        window.setFloatingPanel(true);
        window.setHidesOnDeactivate(false);
        window.setBecomesKeyOnlyIfNeeded(true);
        window.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::IgnoresCycle);
        window.setColorSpace(Some(&NSColorSpace::sRGBColorSpace()));
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(true);
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        let view = FigureView::new(mtm, id, self.on_mouse.clone());
        let (root, layer) = (CALayer::new(), CALayer::new());
        // SAFETY: a plain property of a layer we own.
        unsafe { layer.setContentsGravity(kCAGravityResize) };
        root.addSublayer(&layer);
        view.setLayer(Some(&root));
        view.setWantsLayer(true);
        window.setContentView(Some(&view));
        One { window, layer }
    }

    /// Shows a figure as it is now.
    pub fn show(&mut self, f: Figure) {
        let height = main_height(self.mtm);
        if !self.all.contains_key(&f.id) {
            let one = self.create(f.id);
            self.all.insert(f.id, one);
        }
        let Some(one) = self.all.get(&f.id) else { return };
        let (x, top) = ((f.at.0 + f.reach.x) as f64, (f.at.1 + f.reach.y) as f64);
        let (w, h) = (f.reach.w as f64, f.reach.h as f64);
        let frame = NSRect::new(NSPoint::new(x, height - top - h), NSSize::new(w, h));
        at_once(|| {
            let now = one.window.frame();
            if now.size != frame.size {
                one.window.setFrame_display(frame, false);
            } else if now.origin != frame.origin {
                one.window.setFrameOrigin(frame.origin);
            }
            let Some(p) = f.picture else { return };
            let Some(picture) = self.space.as_ref().and_then(|s| image(s, p.rgba, p.width, p.height, false)) else { return };
            // A layer's places are counted from its lower left corner.
            let at = NSPoint::new((p.rect.x - f.reach.x) as f64, (f.reach.max_y() - p.rect.max_y()) as f64);
            one.layer.setFrame(NSRect::new(at, NSSize::new(p.rect.w as f64, p.rect.h as f64)));
            let object: &AnyObject = AsRef::<CFType>::as_ref(&*picture).as_ref();
            // SAFETY: a CGImage is what a layer's contents take.
            unsafe { one.layer.setContents(Some(object)) };
        });
        one.window.setIgnoresMouseEvents(!f.solid);
        if !one.window.isVisible() {
            one.window.orderFrontRegardless();
        }
    }

    /// Takes one off the screen.
    pub fn remove(&mut self, id: u64) {
        if let Some(one) = self.all.remove(&id) {
            one.window.orderOut(None);
        }
    }
}
