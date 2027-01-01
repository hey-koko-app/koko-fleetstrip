//! Plugins on the computer's own screen: their pictures roam it, over the windows
//! there, whether there is a panel or not. They are the same programs as on the
//! strip and are told the same: the screen is their stage, and its windows are the cards.
//!
//! Each plugin's pictures are in a small window of their own, a figure, which goes where
//! they go; `platform::Figures` has those. All else is seen to here, on a thread of its own,
//! which has nothing to do while no plugin is turned on for the screen.
//!
//! Of the windows it is only known where they are, not what they show: that would
//! take the user's leave to record the screen.

use crate::i18n::Lang;
use crate::platform;
use crate::plugins::{self, Card, Heard, Host, Stage};
use crate::render::{self, Laid, Rect};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How often it is looked where the windows are, and while nothing of it all is seen.
const LOOK: Duration = Duration::from_millis(200);
const LOOK_AWAY: Duration = Duration::from_secs(1);
/// How often it is looked where the pointer is while it is near a figure, and how near that is, in points.
const POINT: Duration = Duration::from_millis(50);
const NEAR: f32 = 250.0;
/// How often it is looked which plugins are installed, and how much of the screen is free.
const PLUGINS: Duration = Duration::from_secs(5);
const AREA: Duration = Duration::from_secs(2);
/// The time between pictures while something moves: as many as most screens show.
const FRAME: Duration = Duration::from_micros(16_667);
/// A window that moved is nothing to stand on until it has stayed where it is for so long.
const STILL: Duration = Duration::from_millis(600);
/// The pointer resting for so long within so many points is where the user is at work, and this much round it.
const RESTS: Duration = Duration::from_millis(1500);
const ABOUT: f32 = 12.0;
const AT_WORK: (f32, f32) = (260.0, 170.0);

/// The mouse pressed on a figure and moved so far, in points, picks it up; less is a click.
const PICKS_UP: f32 = 4.0;
/// As near as this a figure comes to the edges of the screen, by its foot, while it is held.
const EDGE: f32 = 30.0;

/// How far the stage goes on below the free part of the screen: on the strip, too, the floor is
/// so far above the lower edge.
const BELOW: f32 = 14.0;
/// The edge of a window to stand on is a card so high; it has to be seen for this long.
const LEDGE: f32 = 4.0;
const SHORT: f32 = 120.0;
/// The window in front is kept clear if so much of the floor is beside it, in points.
const ROOM: f32 = 500.0;
/// About as high as anything that stands there, and how much of that height counts as in the way along
/// the lower edge of the window in front.
const TALL: f32 = 90.0;
const THIN: f32 = 32.0;
/// With so much room above a window, one can stand on it and call.
const ROOM_ABOVE: f32 = 120.0;
/// The lower edge of a window is the floor if it is no higher than this above that.
const LOW: f32 = 30.0;
/// The most cards there are.
const CARDS: usize = 60;

/// The main screen. All places on it are in points from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// The part of it that is free for windows: without the menu bar and the Dock.
    pub free: Rect,
    /// How large all of it is.
    pub screen: (f32, f32),
    /// Pixels per point.
    pub scale: f32,
}

/// A window on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub id: u32,
    /// The app it is of.
    pub pid: i32,
    pub rect: Rect,
}

/// What a plugin shows now, to be put into a small window of its own.
#[derive(Debug)]
pub struct Figure {
    /// Which it is: the number of the plugin's run.
    pub id: u64,
    /// Where it stands.
    pub at: (f32, f32),
    /// How much room round that point its window has, as a place from there. That hardly ever changes.
    pub reach: Rect,
    /// Its picture, if that is another one than before.
    pub picture: Option<Picture>,
    /// Whether the pointer is on it, and a click is for it: elsewhere in its window clicks are for what is under that.
    pub solid: bool,
}

/// A figure's picture: premultiplied RGBA.
#[derive(Debug)]
pub struct Picture {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Where it is, as a place from the point where the figure stands.
    pub rect: Rect,
}

/// What the app hears.
#[derive(Debug)]
pub enum Event {
    Figure(Figure),
    /// The figure of this ID is no longer seen.
    Gone(u64),
    /// How large the screen is should be said: `Roam::set_area`.
    Area,
    /// The session that replied last is to be opened.
    OpenReply,
}

enum Told {
    On(Vec<String>, Lang),
    Area(Option<Area>),
    /// Sessions of Claude Code and threads of Codex replied, by the processes they run in.
    Replied(Vec<i32>, Vec<i32>),
    Unread(usize),
    Mouse(u64, Mouse, (f32, f32)),
    Heard(u64, Heard),
    Stop,
}

/// What the mouse does to a figure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mouse {
    /// Its button goes down on it.
    Down,
    /// It moves with the button down since, wherever it is by now.
    Drag,
    Up,
}

/// What it takes to have plugins roam the screen; clones tell the same ones.
#[derive(Clone)]
pub struct Roam {
    tx: Sender<Told>,
}

impl Roam {
    /// `on_event` is called on another thread.
    pub fn start(on_event: impl Fn(Event) + Send + 'static) -> Self {
        Self::with(plugins::folder(), Box::new(System), on_event)
    }

    fn with(folder: Option<std::path::PathBuf>, eyes: Box<dyn Eyes>, on_event: impl Fn(Event) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let say = tx.clone();
        let run = move || {
            let host = Host::for_screen(folder, move |run, what| drop(say.send(Told::Heard(run, what))));
            Worker::new(host, eyes, Box::new(on_event)).run(&rx);
        };
        let _ = std::thread::Builder::new().name("roam".into()).spawn(run);
        Self { tx }
    }

    /// Has these plugins roam, and no others.
    pub fn set(&self, on: &[String], lang: Lang) {
        let _ = self.tx.send(Told::On(on.to_vec(), lang));
    }

    /// The main screen as it is now; None if there is none.
    pub fn set_area(&self, area: Option<Area>) {
        let _ = self.tx.send(Told::Area(area));
    }

    /// Sessions replied just now, by the processes they run in.
    pub fn replied(&self, claude: Vec<i32>, codex: Vec<i32>) {
        let _ = self.tx.send(Told::Replied(claude, codex));
    }

    /// How many of the sessions that replied were not looked at yet.
    pub fn set_unread(&self, unread: usize) {
        let _ = self.tx.send(Told::Unread(unread));
    }

    /// The mouse does something to the figure of this ID, at this point of the screen.
    pub fn mouse(&self, id: u64, what: Mouse, point: (f32, f32)) {
        let _ = self.tx.send(Told::Mouse(id, what, point));
    }

    /// Lets the plugins go.
    pub fn stop(&self) {
        let _ = self.tx.send(Told::Stop);
    }
}

/// What is seen of the screen.
trait Eyes: Send {
    /// The windows on it, the one in front first.
    fn windows(&self) -> Vec<Window>;
    fn pointer(&self) -> (f32, f32);
    /// Whether nobody sees it: it is locked, or a screen saver runs.
    fn away(&self) -> bool;
    /// A process and those that started it, among which is the app whose window it is in.
    fn line(&self, pid: i32) -> Vec<i32>;
}

struct System;

impl Eyes for System {
    fn windows(&self) -> Vec<Window> {
        platform::windows_on_screen()
    }

    fn pointer(&self) -> (f32, f32) {
        platform::pointer()
    }

    fn away(&self) -> bool {
        platform::screen_saver() || platform::screen_locked()
    }

    fn line(&self, pid: i32) -> Vec<i32> {
        platform::line_of(pid)
    }
}

// MARK: The stage

/// What there is on the screen for the plugins to know.
struct Scene<'a> {
    area: Area,
    windows: &'a [Window],
    /// The windows on their way.
    moving: &'a HashSet<u32>,
    /// The windows of apps in which a session replied last, by the widgets that show such.
    told: &'a [(u32, &'static str)],
    /// Where the user is at work.
    busy: Option<Rect>,
}

impl Scene<'_> {
    /// A place on the screen as one on the stage.
    fn local(&self, r: Rect) -> Rect {
        Rect::new(r.x - self.area.free.x, r.y - self.area.free.y, r.w, r.h)
    }

    /// The stage: a window of which all is seen is a card as it is, and each stretch of a window's upper and
    /// lower edge that is seen is a low one, to stand on. None while an app has the whole screen.
    fn stage(&self) -> Option<Stage> {
        let Area { free, screen, .. } = self.area;
        let whole = |r: &Rect| r.x <= 0.0 && r.y <= 0.0 && r.max_x() >= screen.0 && r.max_y() >= screen.1;
        if free.w < 200.0 || free.h < 200.0 || self.windows.iter().any(|w| whole(&w.rect)) {
            return None;
        }
        let all: Vec<Rect> = self.windows.iter().map(|w| self.local(w.rect)).collect();
        let mut cards = Vec::new();
        for (i, (w, r)) in self.windows.iter().zip(&all).enumerate().filter(|(_, (w, _))| !self.moving.contains(&w.id)) {
            let before = &all[..i];
            // What is seen of the window in the line at `y`, where it is long enough.
            let seen = |y: f32| {
                let over = before.iter().filter(|o| o.y <= y && o.max_y() > y).map(|o| (o.x, o.max_x()));
                let open = left_open((r.x.max(0.0), r.max_x().min(free.w)), over);
                open.into_iter().filter(|(from, to)| to - from >= SHORT).collect::<Vec<_>>()
            };
            let upper = if r.y > 0.0 && r.y < free.h { seen(r.y) } else { Vec::new() };
            // One near the floor is none of its own.
            let lower = if r.max_y() < free.h - LOW { seen(r.max_y() - 1.0) } else { Vec::new() };
            let name = self.told.iter().find(|(id, _)| *id == w.id).map(|(_, widget)| *widget);
            // Where a reply is called about: on top, if there is room.
            let on_top = r.y > ROOM_ABOVE && !upper.is_empty();
            let (above, below) = if on_top { (name, None) } else { (None, name) };
            let all_seen = r.y > 0.0 && r.y < free.h && r.x >= 0.0 && r.max_x() <= free.w && !before.iter().any(|o| overlap(o, r));
            if all_seen && name.is_none() {
                cards.push(card("window", r.x, r.y, r.w, r.h.min(free.h - r.y)));
            } else {
                cards.extend(upper.into_iter().map(|(from, to)| card(above.unwrap_or("window"), from, r.y, to - from, LEDGE)));
            }
            cards.extend(lower.into_iter().map(|(from, to)| card(below.unwrap_or("window"), from, r.max_y() - LEDGE, to - from, LEDGE)));
        }
        cards.truncate(CARDS);
        let place = |r: &Rect| [r.x, r.y, r.w, r.h].map(|v| v.round() as i32);
        Some(Stage {
            width: free.w as u32,
            height: (free.h + BELOW) as u32,
            cards,
            texts: self.busy.iter().map(|r| place(&self.local(*r))).collect(),
            marks: all.first().map(|r| self.kept_clear(r)).unwrap_or_default().iter().map(place).collect(),
            ..Default::default()
        })
    }

    /// What is rather not stood before of the window in front, which is worked on: all of it if it
    /// reaches the floor and there is floor enough beside it, and nothing if there is not. Else
    /// most of it, but less along its lower edge, where one may stand for a while.
    fn kept_clear(&self, r: &Rect) -> Vec<Rect> {
        let free = self.area.free;
        if r.max_y() > free.h - TALL {
            let beside = free.w - (r.max_x().min(free.w) - r.x.max(0.0)).max(0.0);
            return if beside >= ROOM { vec![*r] } else { Vec::new() };
        }
        let thin = Rect::new(r.x, r.max_y() - TALL / 2.0 - THIN / 2.0, r.w, THIN);
        if r.h > TALL { vec![Rect::new(r.x, r.y, r.w, r.h - TALL), thin] } else { vec![thin] }
    }
}

fn card(widget: &str, x: f32, y: f32, width: f32, height: f32) -> Card {
    Card { widget: widget.into(), x, y, width, height }
}

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.x < b.max_x() && a.max_x() > b.x && a.y < b.max_y() && a.max_y() > b.y
}

/// What is left of a stretch that others lie over.
fn left_open(stretch: (f32, f32), over: impl Iterator<Item = (f32, f32)>) -> Vec<(f32, f32)> {
    let mut left = vec![stretch];
    for (from, to) in over {
        left = left.into_iter().flat_map(|(a, b)| [(a, b.min(from)), (a.max(to), b)]).filter(|(a, b)| a < b).collect();
    }
    left
}

// MARK: The figures

/// What a figure's picture is made of: each of the plugin's pictures, where it is beside the first of
/// them, in hundredths of a point, and how; and the cards it is behind, beside that too.
#[derive(Clone, Debug, Default, PartialEq)]
struct Made {
    of: Vec<(String, (i32, i32), bool, u32)>,
    behind: Vec<[i32; 4]>,
}

impl Made {
    fn of(all: &[Laid], from: (f32, f32)) -> Self {
        let near = |v: f32, from: f32| ((v - from) * 100.0).round() as i32;
        let of = all.iter().map(|l| (l.name.to_string(), (near(l.at.0, from.0), near(l.at.1, from.1)), l.flip, l.tall.to_bits())).collect();
        let behind = all.iter().flat_map(|l| &l.behind).map(|r| [near(r.x, from.0), near(r.y, from.1), r.w as i32, r.h as i32]).collect();
        Self { of, behind }
    }
}

/// A figure as the app was last told of it.
struct Shown {
    at: (f32, f32),
    reach: Rect,
    made: Made,
    solid: bool,
}

/// `reach` made so large that `r` is in it, in steps, so that it soon stays as it is.
fn wider(reach: Option<Rect>, r: &Rect) -> Rect {
    const STEP: f32 = 40.0;
    if let Some(old) = reach.filter(|o| r.x >= o.x && r.y >= o.y && r.max_x() <= o.max_x() && r.max_y() <= o.max_y()) {
        return old;
    }
    let old = reach.unwrap_or(Rect::new(-80.0, -120.0, 160.0, 160.0));
    let (left, top) = ((r.x.min(old.x) / STEP).floor() * STEP, (r.y.min(old.y) / STEP).floor() * STEP);
    let (right, bottom) = ((r.max_x().max(old.max_x()) / STEP).ceil() * STEP, (r.max_y().max(old.max_y()) / STEP).ceil() * STEP);
    Rect::new(left, top, right - left, bottom - top)
}

/// A figure on which the mouse's button is down.
struct Pressed {
    id: u64,
    /// The picture of it that the pointer was on.
    picture: String,
    /// Where the pointer was then, and where the figure stood, on the stage.
    from: (f32, f32),
    foot: (f32, f32),
    /// It was picked up since.
    held: bool,
}

struct Worker {
    host: Host,
    eyes: Box<dyn Eyes>,
    say: Box<dyn Fn(Event) + Send>,
    on: Vec<String>,
    lang: Lang,
    area: Option<Area>,
    away: bool,
    windows: Vec<Window>,
    /// When each of the windows on their way was last seen to move.
    moved: HashMap<u32, Instant>,
    told: Vec<(u32, &'static str)>,
    unread: usize,
    pointer: (f32, f32),
    /// Where the pointer rests, and since when.
    rests: ((f32, f32), Instant),
    busy: Option<Rect>,
    figures: HashMap<u64, Shown>,
    pressed: Option<Pressed>,
    /// When they were last drawn.
    drawn: Instant,
    next_look: Instant,
    next_area: Instant,
    next_plugins: Instant,
}

impl Worker {
    fn new(host: Host, eyes: Box<dyn Eyes>, say: Box<dyn Fn(Event) + Send>) -> Self {
        let now = Instant::now();
        Self {
            host,
            eyes,
            say,
            on: Vec::new(),
            lang: Lang::En,
            area: None,
            away: false,
            windows: Vec::new(),
            moved: HashMap::new(),
            told: Vec::new(),
            unread: 0,
            pointer: (0.0, 0.0),
            rests: ((0.0, 0.0), now),
            busy: None,
            figures: HashMap::new(),
            pressed: None,
            drawn: now,
            next_look: now,
            next_area: now,
            next_plugins: now,
        }
    }

    fn run(mut self, rx: &Receiver<Told>) {
        loop {
            let told = match self.wakes(Instant::now()) {
                Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match told {
                Ok(Told::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(told) => self.hear(told, Instant::now()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.turn(Instant::now());
        }
    }

    /// When there is something to do next. None if nothing is turned on, and there is not until that changes.
    fn wakes(&self, now: Instant) -> Option<Instant> {
        if self.on.is_empty() {
            return None;
        }
        let mut at = self.next_plugins;
        if self.host.any() {
            at = at.min(self.next_look);
        }
        if self.host.any() && self.host.stage().is_some() {
            if self.host.flows(now) {
                at = at.min(self.drawn + FRAME);
            } else if let Some(due) = self.host.due() {
                at = at.min(due);
            }
            if self.is_near() {
                at = at.min(now + POINT);
            }
        }
        Some(at)
    }

    /// Whether the pointer is near a figure.
    fn is_near(&self) -> bool {
        self.figures.values().any(|f| (f.at.0 - self.pointer.0).hypot(f.at.1 - self.pointer.1) < NEAR)
    }

    fn hear(&mut self, told: Told, now: Instant) {
        match told {
            Told::On(on, lang) => {
                if (&on, lang) != (&self.on, self.lang) {
                    (self.on, self.lang) = (on, lang);
                    (self.next_plugins, self.next_look, self.next_area) = (now, now, now);
                }
            }
            Told::Area(area) => {
                if area != self.area {
                    self.area = area;
                    self.tell_stage();
                }
            }
            Told::Replied(claude, codex) => {
                if !self.host.any() {
                    return;
                }
                for (pids, widget) in [(&claude, "claude"), (&codex, "codex")] {
                    let Some(pid) = pids.last() else { continue };
                    self.told.retain(|(_, w)| *w != widget);
                    let line = self.eyes.line(*pid);
                    self.told.extend(self.windows.iter().find(|w| line.contains(&w.pid)).map(|w| (w.id, widget)));
                }
                // Its window is known by then.
                self.tell_stage();
                self.host.replied(claude.len(), codex.len());
            }
            Told::Unread(n) => self.unread = n,
            Told::Mouse(id, what, point) => {
                self.pointer = point;
                if let Some(at) = self.on_stage(point) {
                    self.mouse(id, what, at, now);
                }
            }
            Told::Heard(run, Heard::OpenReply) => {
                if self.host.may_open(run) {
                    (self.say)(Event::OpenReply);
                }
            }
            Told::Heard(run, what) => {
                self.host.heard(run, what);
            }
            Told::Stop => {}
        }
    }

    /// What the mouse does at `at` on the stage: it clicks a figure, or picks it up, carries it about and lets it go.
    fn mouse(&mut self, id: u64, what: Mouse, at: (f32, f32), now: Instant) {
        if what == Mouse::Down {
            // By the time this is heard it may have gone on a little from under the pointer.
            let picture = self.host.at(at, now).filter(|(whose, _)| *whose == id).map(|(_, picture)| picture);
            let first = || self.figures.get(&id).and_then(|f| f.made.of.first()).map(|p| p.0.clone());
            let Some((picture, foot)) = picture.or_else(first).zip(self.host.foot(id, now)) else { return };
            self.pressed = Some(Pressed { id, picture, from: at, foot, held: false });
            return;
        }
        let Some(p) = self.pressed.as_mut().filter(|p| p.id == id) else { return };
        let (dx, dy) = (at.0 - p.from.0, at.1 - p.from.1);
        if p.held || dx.hypot(dy) > PICKS_UP {
            let Some(free) = self.area.map(|a| a.free) else { return };
            let foot = ((p.foot.0 + dx).clamp(EDGE, free.w - EDGE), (p.foot.1 + dy).clamp(EDGE, free.h));
            p.held = self.host.hold(id, foot);
        }
        if what == Mouse::Up {
            if p.held {
                self.host.let_go(id);
            } else {
                self.host.clicked_on(id, &p.picture, p.from, self.unread);
            }
            self.pressed = None;
        }
    }

    /// A point of the screen as one of the stage.
    fn on_stage(&self, (x, y): (f32, f32)) -> Option<(f32, f32)> {
        self.area.map(|a| (x - a.free.x, y - a.free.y))
    }

    fn turn(&mut self, now: Instant) {
        if now >= self.next_plugins {
            self.next_plugins = now + PLUGINS;
            self.host.look(&self.on, self.lang);
        }
        if self.host.any() {
            if now >= self.next_look {
                self.look(now);
            }
            self.point(now);
        }
        self.draw(now);
    }

    /// Looks where the windows are, and whether anybody sees them.
    fn look(&mut self, now: Instant) {
        if now >= self.next_area {
            self.next_area = now + AREA;
            (self.say)(Event::Area);
        }
        self.away = self.eyes.away();
        self.next_look = now + if self.away { LOOK_AWAY } else { LOOK };
        if !self.away {
            let windows = self.eyes.windows();
            for w in &windows {
                if self.windows.iter().any(|o| o.id == w.id && o.rect != w.rect) {
                    self.moved.insert(w.id, now);
                }
            }
            self.moved.retain(|id, t| now < *t + STILL && windows.iter().any(|w| w.id == *id));
            self.told.retain(|(id, _)| windows.iter().any(|w| w.id == *id));
            self.windows = windows;
        }
        self.tell_stage();
    }

    /// Looks where the pointer is.
    fn point(&mut self, now: Instant) {
        self.pointer = self.eyes.pointer();
        let off = |(x, y): (f32, f32)| (self.pointer.0 - x).hypot(self.pointer.1 - y);
        if off(self.rests.0) > ABOUT {
            self.rests = (self.pointer, now);
        }
        let known = self.busy.is_some_and(|b| off((b.mid_x(), b.mid_y())) < AT_WORK.1 / 2.0);
        // On a figure it is there for that.
        if now >= self.rests.1 + RESTS && !known && !self.figures.values().any(|f| f.solid) {
            self.busy = Some(Rect::new(self.pointer.0 - AT_WORK.0 / 2.0, self.pointer.1 - AT_WORK.1 / 2.0, AT_WORK.0, AT_WORK.1));
            self.tell_stage();
        }
    }

    /// Tells the plugins where things are, if that is not known to them yet.
    fn tell_stage(&mut self) {
        let moving = self.moved.keys().copied().collect();
        let scene = |area| Scene { area, windows: &self.windows, moving: &moving, told: &self.told, busy: self.busy }.stage();
        let stage = self.area.filter(|_| !self.away).and_then(scene);
        self.host.set_stage(stage);
    }

    /// Has the figures be as they are to be at `now`.
    fn draw(&mut self, now: Instant) {
        self.drawn = now;
        let pointed = self.on_stage(self.pointer).and_then(|at| self.host.at(at, now)).map(|(id, _)| id);
        let mut there = HashSet::new();
        let area = self.area.filter(|_| self.host.stage().is_some());
        for (area, (id, laid)) in area.iter().flat_map(|a| self.host.apart(now).into_iter().map(move |f| (a, f))) {
            let Some(foot) = laid.first().map(|l| l.at) else { continue };
            // On whole pixels: as sharp wherever it is, and not to be drawn anew for that.
            let whole = |v: f32| (v * area.scale).round() / area.scale;
            let at = (area.free.x + whole(foot.0), area.free.y + whole(foot.1));
            // With the button down on it, it hears of the mouse until that is up again.
            let solid = pointed == Some(id) || self.pressed.as_ref().is_some_and(|p| p.id == id);
            let (made, old) = (Made::of(&laid, foot), self.figures.get(&id));
            let (reach, picture) = match old.filter(|o| o.made == made) {
                Some(o) => (o.reach, None),
                None => {
                    let Some((drawn, (left, top))) = render::figure(&laid, foot, area.scale) else { continue };
                    let (width, height) = (drawn.width(), drawn.height());
                    let [x, y, w, h] = [left as f32, top as f32, width as f32, height as f32].map(|v| v / area.scale);
                    let rect = Rect::new(x, y, w, h);
                    (wider(old.map(|o| o.reach), &rect), Some(Picture { rgba: drawn.take(), width, height, rect }))
                }
            };
            there.insert(id);
            if picture.is_some() || old.is_none_or(|o| (o.at, o.solid) != (at, solid)) {
                (self.say)(Event::Figure(Figure { id, at, reach, picture, solid }));
                self.figures.insert(id, Shown { at, reach, made, solid });
            }
        }
        self.figures.retain(|id, _| {
            if !there.contains(id) {
                (self.say)(Event::Gone(*id));
            }
            there.contains(id)
        });
        self.pressed.take_if(|p| !there.contains(&p.id));
        self.host.shown(now);
    }
}

#[cfg(test)]
mod tests;
