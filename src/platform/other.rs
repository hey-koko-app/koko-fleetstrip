//! What neither Linux nor Windows needs, but macOS does.

/// Keys for text fields come from the system.
pub fn edit_keys() {}

/// Nothing slows FleetStrip down while it has no window in front.
pub fn keep_awake() -> Option<Box<dyn std::any::Any>> {
    None
}

/// A screen saver is asked after when it matters (`screen_saver`).
pub fn watch_screen_saver() {}

/// Whether plugins may roam the computer's own screen: so far only on a Mac.
pub fn roams() -> bool {
    false
}

pub fn windows_on_screen() -> Vec<crate::roam::Window> {
    Vec::new()
}

pub fn pointer() -> (f32, f32) {
    (0.0, 0.0)
}

pub fn line_of(_pid: i32) -> Vec<i32> {
    Vec::new()
}

/// Has the thread that calls this run as soon as it has something to do.
pub fn be_on_time() {}

/// Says when the screen shows its next picture: nobody asks.
pub struct Beat;

impl Beat {
    pub fn new(_tick: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        None
    }

    pub fn run(&mut self, _on: bool) {}

    pub fn runs(&self) -> bool {
        false
    }
}

/// What roams the screen: nothing.
pub struct Figures;

impl Figures {
    pub fn new(_on_mouse: impl Fn(u64, crate::roam::Mouse, (f32, f32)) + 'static) -> Self {
        Self
    }

    pub fn hear_button(&mut self, _on_button: impl Fn(Option<(f32, f32)>) + 'static) {}

    pub fn area(&mut self) -> Option<crate::roam::Area> {
        None
    }

    pub fn show(&mut self, _changes: crate::roam::Changes) {}
}
