//! What roams the screen on macOS: all figures are in one window without anything else in it,
//! as large as the main screen, above other windows and on every Space, but not over an app that has
//! a Space to itself. To move many of them takes one change of that then, and no window has to be moved, for
//! which the system takes its time. All clicks go through that window; while the pointer is on a figure,
//! a small one without anything in it is over that and hears of the mouse. Here is also where the
//! windows of all apps and the pointer are, which takes no leave of the user.

use super::cf::{self, Cf};
use super::floating::{at_once, image};
use crate::render::Rect;
use crate::roam::{Area, Changes, Mouse, Window};
use core_foundation_sys::base::CFTypeRef;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSColorSpace, NSEvent, NSEventMask, NSEventType, NSFloatingWindowLevel, NSPanel, NSResponder, NSScreen, NSView, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CFType};
use objc2_core_graphics::{CGColorSpace, CGImage, kCGColorSpaceSRGB};
use objc2_foundation::{NSObject, NSPoint, NSRect, NSSize};
use objc2_quartz_core::{CALayer, kCAGravityResize};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::{Duration, Instant};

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
    fn CGEventCreate(source: *const c_void) -> CFTypeRef;
    fn CGEventGetLocation(event: CFTypeRef) -> Point;
    fn CGMainDisplayID() -> u32;
}

type OnBeat = Box<dyn Fn() + Send + Sync>;
type Output = extern "C" fn(*mut c_void, *const c_void, *const c_void, u64, *mut u64, *mut c_void) -> i32;

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    fn CVDisplayLinkCreateWithCGDisplay(display: u32, link: *mut *mut c_void) -> i32;
    fn CVDisplayLinkSetOutputCallback(link: *mut c_void, output: Output, context: *mut c_void) -> i32;
    fn CVDisplayLinkStart(link: *mut c_void) -> i32;
    fn CVDisplayLinkStop(link: *mut c_void) -> i32;
    fn CVDisplayLinkRelease(link: *mut c_void);
}

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, below: i32) -> i32;
}

/// Has the thread that calls this run as soon as it has something to do, as the one for the windows does.
pub fn be_on_time() {
    const USER_INTERACTIVE: u32 = 0x21;
    // SAFETY: it changes the calling thread only.
    unsafe { pthread_set_qos_class_self_np(USER_INTERACTIVE, 0) };
}

/// Says when the main screen shows its next picture, on a thread of the system.
pub struct Beat {
    link: *mut c_void,
    /// What the link calls, which has to stay where it is for as long as that runs.
    _tick: Box<OnBeat>,
    runs: bool,
    /// Since when it runs for nothing.
    idle: Option<Instant>,
}

impl Beat {
    /// Does not run yet. None if the system does not say.
    pub fn new(tick: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        extern "C" fn output(_: *mut c_void, _: *const c_void, _: *const c_void, _: u64, _: *mut u64, context: *mut c_void) -> i32 {
            // SAFETY: the box made below, which outlives the link.
            let tick = unsafe { &*(context as *const OnBeat) };
            tick();
            0
        }
        let mut link = std::ptr::null_mut();
        let tick: Box<OnBeat> = Box::new(Box::new(tick));
        // SAFETY: the link is made here and owned by this; its context is the box kept with it.
        unsafe {
            if CVDisplayLinkCreateWithCGDisplay(CGMainDisplayID(), &mut link) != 0 || link.is_null() {
                return None;
            }
            CVDisplayLinkSetOutputCallback(link, output, &raw const *tick as *mut c_void);
        }
        Some(Self { link, _tick: tick, runs: false, idle: None })
    }

    /// Has it run while it is wanted, and a little longer: it may be again soon.
    pub fn run(&mut self, on: bool) {
        const LONGER: Duration = Duration::from_secs(1);
        if on {
            self.idle = None;
            if !self.runs {
                // SAFETY: a link of ours, as below.
                self.runs = unsafe { CVDisplayLinkStart(self.link) } == 0;
            }
        } else if self.runs && self.idle.get_or_insert_with(Instant::now).elapsed() > LONGER {
            unsafe { CVDisplayLinkStop(self.link) };
            (self.runs, self.idle) = (false, None);
        }
    }

    pub fn runs(&self) -> bool {
        self.runs
    }
}

impl Drop for Beat {
    fn drop(&mut self) {
        // SAFETY: once it is stopped, nothing calls the box any more.
        unsafe {
            CVDisplayLinkStop(self.link);
            CVDisplayLinkRelease(self.link);
        }
    }
}

/// The windows on the screen that are on show now, those of the desktop too.
const ON_SCREEN: u32 = 1;
/// The level of the widgets on the desktop, right above its icons, and how much smaller
/// one is on each side than its window.
const WIDGETS: i64 = -2_147_483_601;
const ROUND: f32 = 8.0;
/// Windows smaller than this are none to stand on: tool tips and the like.
const SMALLEST: (f32, f32) = (100.0, 60.0);

/// The ordinary windows of all apps on the screen, the one in front first, and the widgets on the
/// desktop, in points from the main screen's top left corner.
pub fn windows_on_screen() -> Vec<Window> {
    // SAFETY: the array returned is owned by Cf; its items are borrowed from it.
    let Some(all) = Cf::owned(unsafe { CGWindowListCopyWindowInfo(ON_SCREEN, 0) }) else { return Vec::new() };
    let window = |w: CFTypeRef| {
        let number = |key| cf::to_i64(cf::get(w, key));
        let widget = number("kCGWindowLayer")? == WIDGETS;
        if (number("kCGWindowLayer")? != 0 && !widget) || cf::to_f64(cf::get(w, "kCGWindowAlpha")).is_some_and(|a| a < 0.05) {
            return None;
        }
        let bounds = cf::get(w, "kCGWindowBounds");
        let side = |key| cf::to_f64(cf::get(bounds, key)).map(|v| v as f32);
        let rect = Rect::new(side("X")?, side("Y")?, side("Width")?, side("Height")?);
        let rect = if widget { rect.inset(ROUND, ROUND) } else { rect };
        let id = number("kCGWindowNumber")? as u32;
        (rect.w >= SMALLEST.0 && rect.h >= SMALLEST.1).then_some(Window { id, pid: number("kCGWindowOwnerPID")? as i32, rect, widget })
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
    /// The figure it is over.
    id: Cell<u64>,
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
    fn new(mtm: MainThreadMarker, on_mouse: OnMouse) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars { id: Cell::new(0), on_mouse });
        // SAFETY: the designated initializer of NSView.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// Where the pointer is now, not where it was in the window as the event came about: that moves along.
    fn says(&self, what: Mouse) {
        let p = NSEvent::mouseLocation();
        (self.ivars().on_mouse)(self.ivars().id.get(), what, (p.x as f32, (main_height(self.mtm()) - p.y) as f32));
    }
}

/// The height of the main screen, from whose lower left corner AppKit counts.
fn main_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm).firstObject().map_or(0.0, |s| s.frame().size.height)
}

/// A window without anything in it yet, which takes no clicks.
fn empty_window(mtm: MainThreadMarker) -> Retained<NSPanel> {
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
    window
}

/// The window all figures are in.
struct Sheet {
    window: Retained<NSPanel>,
    root: Retained<CALayer>,
}

/// The one that hears of the mouse, while that is on a figure.
struct Catcher {
    window: Retained<NSPanel>,
    view: Retained<FigureView>,
    shown: bool,
}

struct One {
    layer: Retained<CALayer>,
    /// The picture it shows.
    image: u32,
}

/// The figures on the screen.
pub struct Figures {
    mtm: MainThreadMarker,
    on_mouse: OnMouse,
    space: Option<CFRetained<CGColorSpace>>,
    sheet: Option<Sheet>,
    catcher: Option<Catcher>,
    all: HashMap<u64, One>,
    /// The pictures had, each with where it is from where its figure stands.
    images: HashMap<u32, (CFRetained<CGImage>, Rect)>,
    /// Hears of the mouse's button in other apps; the system tells of that while there are figures.
    on_button: Option<Rc<dyn Fn(Option<(f32, f32)>)>>,
    monitor: Option<Retained<AnyObject>>,
}

impl Figures {
    /// `on_mouse` hears what the mouse does to one. To be made on the main thread, where AppKit runs.
    pub fn new(on_mouse: impl Fn(u64, Mouse, (f32, f32)) + 'static) -> Self {
        let mtm = MainThreadMarker::new().expect("figures live on the main thread");
        // SAFETY: reading an immutable CoreGraphics constant.
        let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
        Self { mtm, on_mouse: Rc::new(on_mouse), space, sheet: None, catcher: None, all: HashMap::new(), images: HashMap::new(), on_button: None, monitor: None }
    }

    /// `on_button` hears where on the screen the mouse's button goes down in other apps, and None as it goes up again.
    pub fn hear_button(&mut self, on_button: impl Fn(Option<(f32, f32)>) + 'static) {
        self.on_button = Some(Rc::new(on_button));
    }

    /// Hears of the button, or no longer. Of the mouse, apps are told that without the user's leave.
    fn listen(&mut self, on: bool) {
        if !on {
            if let Some(m) = self.monitor.take() {
                // SAFETY: what the call below gave.
                unsafe { NSEvent::removeMonitor(&m) };
            }
            return;
        }
        let (Some(hear), mtm) = (self.on_button.clone(), self.mtm) else { return };
        let heard = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: an event of the system, there for as long as this runs.
            let down = unsafe { event.as_ref() }.r#type() == NSEventType::LeftMouseDown;
            let p = NSEvent::mouseLocation();
            hear(down.then(|| (p.x as f32, (main_height(mtm) - p.y) as f32)));
        });
        self.monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp, &heard);
    }

    /// The main screen, which has the menu bar.
    pub fn area(&mut self) -> Option<Area> {
        let screen = NSScreen::screens(self.mtm).firstObject()?;
        let (all, free) = (screen.frame(), screen.visibleFrame());
        if let Some(sheet) = self.sheet.as_ref().filter(|s| s.window.frame() != all) {
            sheet.window.setFrame_display(all, false);
        }
        let top = all.size.height - free.origin.y - free.size.height;
        Some(Area {
            free: Rect::new(free.origin.x as f32, top as f32, free.size.width as f32, free.size.height as f32),
            screen: (all.size.width as f32, all.size.height as f32),
            scale: screen.backingScaleFactor() as f32,
            dark: super::system_dark(),
        })
    }

    /// The window for all figures, as large as the main screen.
    fn sheet(&self) -> Option<Sheet> {
        let screen = NSScreen::screens(self.mtm).firstObject()?;
        let window = empty_window(self.mtm);
        window.setFrame_display(screen.frame(), false);
        let view = NSView::initWithFrame(NSView::alloc(self.mtm), NSRect::ZERO);
        let root = CALayer::new();
        view.setLayer(Some(&root));
        view.setWantsLayer(true);
        window.setContentView(Some(&view));
        Some(Sheet { window, root })
    }

    fn catcher(&self) -> Catcher {
        let window = empty_window(self.mtm);
        // As good as clear; where a window is quite clear, clicks may go through it whatever it says.
        window.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(0.5, 0.5, 0.5, 0.004)));
        let view = FigureView::new(self.mtm, self.on_mouse.clone());
        window.setContentView(Some(&view));
        window.setIgnoresMouseEvents(false);
        Catcher { window, view, shown: false }
    }

    /// Has all be as it is now.
    pub fn show(&mut self, changes: Changes) {
        let height = main_height(self.mtm);
        if self.sheet.is_none() && !changes.figures.is_empty() {
            self.sheet = self.sheet();
        }
        let space = self.space.clone();
        for p in changes.images {
            if let Some(picture) = space.as_ref().and_then(|s| image(s, p.rgba, p.width, p.height, false)) {
                self.images.insert(p.id, (picture, p.rect));
            }
        }
        // Where the mouse is heard of, if anywhere: known only if that figure is among these.
        let (mut on, mut off) = (None, self.catcher.as_ref().is_some_and(|c| changes.gone.contains(&c.view.ivars().id.get())));
        let Some(sheet) = &self.sheet else { return };
        at_once(|| {
            for id in &changes.gone {
                if let Some(one) = self.all.remove(id) {
                    one.layer.removeFromSuperlayer();
                }
            }
            for f in &changes.figures {
                let Some((picture, rect)) = self.images.get(&f.image) else { continue };
                let one = self.all.entry(f.id).or_insert_with(|| {
                    let layer = CALayer::new();
                    // SAFETY: a plain property of a layer we own.
                    unsafe { layer.setContentsGravity(kCAGravityResize) };
                    layer.setAnchorPoint(NSPoint::new(0.0, 0.0));
                    sheet.root.addSublayer(&layer);
                    One { layer, image: 0 }
                });
                if one.image != f.image {
                    one.image = f.image;
                    one.layer.setBounds(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(rect.w as f64, rect.h as f64)));
                    let object: &AnyObject = AsRef::<CFType>::as_ref(&**picture).as_ref();
                    // SAFETY: a CGImage is what a layer's contents take.
                    unsafe { one.layer.setContents(Some(object)) };
                }
                // A layer's places are counted from the lower left corner.
                let (x, y) = ((f.at.0 + rect.x) as f64, height - (f.at.1 + rect.max_y()) as f64);
                one.layer.setPosition(NSPoint::new(x, y));
                if f.solid {
                    on = Some((f.id, NSRect::new(NSPoint::new(x, y), NSSize::new(rect.w as f64, rect.h as f64))));
                } else {
                    off |= self.catcher.as_ref().is_some_and(|c| c.view.ivars().id.get() == f.id);
                }
            }
        });
        for id in &changes.dropped {
            self.images.remove(id);
        }
        let any = !self.all.is_empty();
        if any != sheet.window.isVisible() {
            if any { sheet.window.orderFrontRegardless() } else { sheet.window.orderOut(None) }
            self.listen(any);
        }
        match on {
            Some((id, frame)) => {
                if self.catcher.is_none() {
                    self.catcher = Some(self.catcher());
                }
                let Some(c) = &mut self.catcher else { return };
                c.view.ivars().id.set(id);
                c.window.setFrame_display(frame, false);
                if !std::mem::replace(&mut c.shown, true) {
                    c.window.orderFrontRegardless();
                }
            }
            None if off => {
                if let Some(c) = self.catcher.as_mut().filter(|c| c.shown) {
                    c.shown = false;
                    c.window.orderOut(None);
                }
            }
            None => {}
        }
    }
}
