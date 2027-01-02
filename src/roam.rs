//! Plugins on the computer's own screen: their pictures roam it, over the windows
//! there, whether there is a panel or not. They are the same programs as on the
//! strip and are told the same: the screen is their stage, and its windows are the cards.
//!
//! What a plugin shows is a figure, which `platform::Figures` puts on the screen. All else is
//! seen to here, on a thread of its own, which has nothing to do while no plugin is turned on for
//! the screen. It is in step with the screen while something moves. Where the windows are is looked
//! at on another thread: the system may take as long as a picture shows to tell.
//!
//! Of the windows it is only known where they are, not what they show: that would
//! take the user's leave to record the screen.

use crate::i18n::Lang;
use crate::platform;
use crate::plugins::{self, Card, Heard, Host, Side, Stage};
use crate::render::{self, Laid, Rect};
use self::ways::Ways;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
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
/// The time between pictures while something moves, if the screen does not say when it shows one;
/// and the least, for one that shows more than are needed.
const FRAME: Duration = Duration::from_micros(16_667);
const LEAST: Duration = Duration::from_millis(12);
/// How many pictures of a figure are kept, as it shows the same ones again and again.
const KEPT: usize = 16;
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
/// The edge of a window to stand on is a card so high; any edge has to be seen for this long.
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
    /// Whether windows are dark on it, as the system is set.
    pub dark: bool,
}

/// A window on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub id: u32,
    /// The app it is of.
    pub pid: i32,
    pub rect: Rect,
    /// It is a widget on the desktop, behind all others.
    pub widget: bool,
}

/// What a plugin shows now.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    /// Which it is: the number of the plugin's run.
    pub id: u64,
    /// Where it stands.
    pub at: (f32, f32),
    /// The ID of its picture.
    pub image: u32,
    /// Whether the pointer is on it, and a click is for it: else clicks are for what is under it.
    pub solid: bool,
}

/// A picture of a figure: premultiplied RGBA.
#[derive(Debug)]
pub struct Image {
    pub id: u32,
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Where it is, as a place from the point where the figure stands.
    pub rect: Rect,
}

/// What changed on the screen since it was last asked for.
#[derive(Debug, Default)]
pub struct Changes {
    /// Pictures not had before, and those not needed any more once the figures are as said.
    pub images: Vec<Image>,
    pub dropped: Vec<u32>,
    /// Figures no longer seen. One may be among the figures again.
    pub gone: Vec<u64>,
    pub figures: Vec<Figure>,
}

impl Changes {
    fn is_empty(&self) -> bool {
        self.images.is_empty() && self.dropped.is_empty() && self.gone.is_empty() && self.figures.is_empty()
    }

    /// With those that came after these: of each figure only the last place counts.
    fn add(&mut self, then: Changes) {
        self.images.extend(then.images);
        self.dropped.extend(then.dropped);
        self.figures.retain(|f| !then.gone.contains(&f.id) && !then.figures.iter().any(|g| g.id == f.id));
        self.gone.extend(then.gone);
        self.figures.extend(then.figures);
    }
}

/// What the app hears.
#[derive(Debug)]
pub enum Event {
    /// Something changed: `Roam::changes`. Not said again before that is asked for.
    Changed,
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
    /// What was looked for: the windows, and where the pointer was then, or None while nobody sees them.
    Seen(Option<(Vec<Window>, (f32, f32))>),
    /// The mouse's button went down somewhere else than on a figure, at this point of the screen, or up again.
    Button(Option<(f32, f32)>),
    /// The screen is about to show its next picture.
    Frame,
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
    changes: Arc<Mutex<Changes>>,
}

impl Roam {
    /// `on_event` is called on another thread.
    pub fn start(on_event: impl Fn(Event) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        let (say, seen, frame) = (tx.clone(), tx.clone(), tx.clone());
        let changes = Arc::<Mutex<Changes>>::default();
        let (ask, asked) = mpsc::channel();
        let named = |name: &str| std::thread::Builder::new().name(name.into());
        let _ = named("roam-look").spawn(move || {
            for () in asked {
                let all = (!System.away()).then(|| (System.windows(), System.pointer()));
                if seen.send(Told::Seen(all)).is_err() {
                    return;
                }
            }
        });
        let all = changes.clone();
        let _ = named("roam").spawn(move || {
            platform::be_on_time();
            // The pictures of plugins are made to fit the screen as they come, each plugin's on a thread of its own.
            let scale = Arc::new(AtomicU32::new(0));
            let now = scale.clone();
            let hear = move |run, what| {
                let what = match what {
                    Heard::Picture(name, sprite) => Heard::Picture(name, sprite.fitted(f32::from_bits(now.load(Ordering::Relaxed)))),
                    other => other,
                };
                let _ = say.send(Told::Heard(run, what));
            };
            let host = Host::for_screen(plugins::folder(), hear);
            let mut worker = Worker::new(host, Box::new(System), Box::new(on_event), all, Box::new(move || ask.send(()).unwrap_or_default()));
            worker.scale = scale;
            let waits = worker.frame_waits.clone();
            worker.beat = platform::Beat::new(move || {
                // One is enough, however late it is heard.
                if !waits.swap(true, Ordering::AcqRel) {
                    let _ = frame.send(Told::Frame);
                }
            });
            worker.run(&rx);
        });
        Self { tx, changes }
    }

    /// What changed since this was last asked.
    pub fn changes(&self) -> Changes {
        self.changes.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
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

    /// The mouse's button went down somewhere else than on a figure, at this point of the screen, or up again.
    pub fn button(&self, down: Option<(f32, f32)>) {
        let _ = self.tx.send(Told::Button(down));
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
    /// The windows nothing is to stand on.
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
        let (mut cards, mut sides) = (Vec::new(), Vec::new());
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
                // As much as is seen of its sides, from the right of the one and from the left of the other.
                for (x, inside, right) in [(r.x, r.x + 1.0, true), (r.max_x(), r.max_x() - 1.0, false)] {
                    let over = before.iter().filter(|o| o.x <= inside && o.max_x() > inside).map(|o| (o.y, o.max_y()));
                    let open = if (0.0..free.w).contains(&x) { left_open((r.y.max(0.0), r.max_y().min(free.h)), over) } else { Vec::new() };
                    let long = open.into_iter().filter(|(from, to)| to - from >= SHORT);
                    sides.extend(long.map(|(from, to)| Side { widget: name.unwrap_or("window").into(), x, y: from, height: to - from, right }));
                }
                cards.extend(upper.into_iter().map(|(from, to)| card(above.unwrap_or("window"), from, r.y, to - from, LEDGE)));
            }
            cards.extend(lower.into_iter().map(|(from, to)| card(below.unwrap_or("window"), from, r.max_y() - LEDGE, to - from, LEDGE)));
        }
        cards.truncate(CARDS);
        sides.truncate(CARDS);
        let front = self.windows.iter().zip(&all).find(|(w, _)| !w.widget).map(|(_, r)| r);
        let place = |r: &Rect| [r.x, r.y, r.w, r.h].map(|v| v.round() as i32);
        Some(Stage {
            width: free.w as u32,
            height: (free.h + BELOW) as u32,
            cards,
            texts: self.busy.iter().map(|r| place(&self.local(*r))).collect(),
            marks: front.map(|r| self.kept_clear(r)).unwrap_or_default().iter().map(place).collect(),
            sides,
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Made {
    /// Pixels per point, and whether its edge is dark.
    scale: u32,
    dark: bool,
    of: Vec<(String, (i32, i32), bool, u32)>,
    behind: Vec<[i32; 4]>,
}

impl Made {
    fn of(all: &[Laid], from: (f32, f32), scale: f32, dark: bool) -> Self {
        let near = |v: f32, from: f32| ((v - from) * 100.0).round() as i32;
        let of = all.iter().map(|l| (l.name.to_string(), (near(l.at.0, from.0), near(l.at.1, from.1)), l.flip, l.tall.to_bits())).collect();
        let behind = all.iter().flat_map(|l| &l.behind).map(|r| [near(r.x, from.0), near(r.y, from.1), r.w as i32, r.h as i32]).collect();
        Self { scale: scale.to_bits(), dark, of, behind }
    }
}

/// A figure as the app was last told of it, and the pictures of it that the app has.
struct Shown {
    figure: Figure,
    images: HashMap<Made, Kept>,
}

/// A picture the app has, and when it was last shown, by the count of pictures drawn.
struct Kept {
    image: u32,
    last: u64,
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
    /// What changed that the app did not ask for yet.
    changes: Arc<Mutex<Changes>>,
    /// Has somebody look where the windows are, who tells then.
    ask: Box<dyn Fn() + Send>,
    /// Says when the screen shows its next picture, while that matters, and whether it said so already.
    beat: Option<platform::Beat>,
    frame_waits: Arc<AtomicBool>,
    on: Vec<String>,
    lang: Lang,
    area: Option<Area>,
    /// Pixels per point of the screen, in bits, for those who make the pictures fit it.
    scale: Arc<AtomicU32>,
    away: bool,
    /// The windows as the stage has them, and those on their way.
    windows: Vec<Window>,
    ways: Ways,
    told: Vec<(u32, &'static str)>,
    unread: usize,
    pointer: (f32, f32),
    /// Where the pointer rests, and since when.
    rests: ((f32, f32), Instant),
    busy: Option<Rect>,
    figures: HashMap<u64, Shown>,
    pressed: Option<Pressed>,
    /// When they were last drawn, and how often they were; and how many pictures there ever were.
    drawn: Instant,
    draws: u64,
    images: u32,
    /// Somebody looks where the windows are; and whether that is known yet.
    looking: bool,
    looked: bool,
    next_look: Instant,
    next_area: Instant,
    next_plugins: Instant,
}

impl Worker {
    fn new(host: Host, eyes: Box<dyn Eyes>, say: Box<dyn Fn(Event) + Send>, changes: Arc<Mutex<Changes>>, ask: Box<dyn Fn() + Send>) -> Self {
        let now = Instant::now();
        Self {
            host,
            eyes,
            say,
            changes,
            ask,
            beat: None,
            frame_waits: Arc::default(),
            on: Vec::new(),
            lang: Lang::En,
            area: None,
            scale: Arc::default(),
            away: false,
            windows: Vec::new(),
            ways: Ways::default(),
            told: Vec::new(),
            unread: 0,
            pointer: (0.0, 0.0),
            rests: ((0.0, 0.0), now),
            busy: None,
            figures: HashMap::new(),
            pressed: None,
            drawn: now,
            draws: 0,
            images: 0,
            looking: false,
            looked: false,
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
            let now = Instant::now();
            // In step with the screen nothing is drawn in between.
            let mut draws = !self.in_step(now);
            match told {
                Ok(Told::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Told::Frame) => {
                    self.frame_waits.store(false, Ordering::Release);
                    draws = now >= self.drawn + LEAST;
                }
                Ok(told) => self.hear(told, now),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.turn(Instant::now(), draws);
            let moves = self.moves(Instant::now());
            if let Some(beat) = &mut self.beat {
                beat.run(moves);
            }
        }
    }

    /// Whether something moves that is seen.
    fn moves(&self, now: Instant) -> bool {
        self.host.stage().is_some() && (self.host.flows(now) || self.ways.any() && self.host.rides(now))
    }

    /// Whether the screen says when to draw. It is not waited for for long.
    fn in_step(&self, now: Instant) -> bool {
        self.beat.as_ref().is_some_and(|b| b.runs()) && self.moves(now) && now < self.drawn + 3 * FRAME
    }

    /// When there is something to do next. None if nothing is turned on, and there is not until that changes.
    fn wakes(&self, now: Instant) -> Option<Instant> {
        if self.on.is_empty() {
            return None;
        }
        if self.area.is_none() {
            return Some(self.next_area);
        }
        let mut at = self.next_plugins;
        if self.host.any() {
            at = at.min(self.next_look).min(self.next_area);
        }
        if self.host.any() && self.host.stage().is_some() {
            if self.moves(now) {
                at = at.min(self.drawn + if self.in_step(now) { 3 * FRAME } else { FRAME });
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
        self.figures.values().any(|f| (f.figure.at.0 - self.pointer.0).hypot(f.figure.at.1 - self.pointer.1) < NEAR)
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
                    let scale = |a: Option<Area>| a.map(|a| a.scale);
                    if scale(area).is_some() && scale(area) != scale(self.area) {
                        // The plugins start, or start anew: their pictures are made to fit the screen.
                        self.scale.store(scale(area).unwrap_or(1.0).to_bits(), Ordering::Relaxed);
                        self.host.look(&[], self.lang);
                        self.next_plugins = now;
                    }
                    self.area = area;
                    if let Some(a) = area {
                        self.host.set_dark(a.dark);
                    }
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
            Told::Seen(seen) => self.sees(seen, now),
            Told::Button(down) => {
                self.pointer = down.unwrap_or_else(|| self.eyes.pointer());
                let top = self.area.map_or(0.0, |a| a.free.y);
                self.ways.press(down, self.pointer, top, now);
                self.next_look = self.next_look.min(now);
            }
            Told::Frame | Told::Stop => {}
        }
    }

    /// What the mouse does at `at` on the stage: it clicks a figure, or picks it up, carries it about and lets it go.
    fn mouse(&mut self, id: u64, what: Mouse, at: (f32, f32), now: Instant) {
        if what == Mouse::Down {
            // By the time this is heard it may have gone on a little from under the pointer.
            let picture = self.host.at(at, now).filter(|(whose, _)| *whose == id).map(|(_, picture)| picture);
            let first = || self.host.apart(now).into_iter().find(|(whose, _)| *whose == id)?.1.first().map(|l| l.name.to_string());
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

    /// Does what is due at `now`; the figures are drawn only if it `draws`.
    fn turn(&mut self, now: Instant, draws: bool) {
        if !self.on.is_empty() && now >= self.next_area {
            self.next_area = now + AREA;
            (self.say)(Event::Area);
        }
        // None starts before it is known how large the screen is.
        if now >= self.next_plugins && (self.area.is_some() || self.on.is_empty()) {
            self.next_plugins = now + PLUGINS;
            self.host.look(&self.on, self.lang);
        }
        if self.host.any() && now >= self.next_look {
            // Often while one is dragged, which hardly any other way tells.
            self.next_look = now + if self.away { LOOK_AWAY } else { self.ways.watched().unwrap_or(LOOK) };
            if !std::mem::replace(&mut self.looking, true) {
                (self.ask)();
            }
        }
        if draws {
            if self.host.any() {
                self.point(now);
            }
            self.draw(now);
        }
    }

    /// Where the windows are now, and the pointer as that was looked at; None while nobody sees them.
    fn sees(&mut self, seen: Option<(Vec<Window>, (f32, f32))>, now: Instant) {
        (self.looking, self.looked, self.away) = (false, true, seen.is_none());
        if let Some((windows, pointer)) = seen {
            self.told.retain(|(id, _)| windows.iter().any(|w| w.id == *id));
            self.windows = self.ways.see(&self.windows, windows, pointer, now);
            if self.ways.stay(now) {
                // What went along is where the windows are now, and the stage too.
                if let Some(area) = self.area {
                    self.host.carry(self.ways.moved(&self.windows, pointer, area.free, true));
                }
                self.host.arrive(now);
                self.ways.end(&mut self.windows);
            } else if self.ways.none() {
                // What was on one that is gone is where it was last seen.
                self.host.arrive(now);
            }
        }
        self.tell_stage();
    }

    /// Has what is on windows go along with them, or throws it off.
    fn carry(&mut self, now: Instant) {
        let Some(area) = self.area.filter(|_| self.ways.any()) else { return };
        self.host.carry(self.ways.moved(&self.windows, self.pointer, area.free, false));
        self.host.board(now);
        if self.ways.fling() {
            let all = self.host.shake(now);
            self.host.carry(self.ways.moved(&self.windows, self.pointer, area.free, false));
            self.tell_stage();
            all.into_iter().for_each(|number| self.host.throw(number));
        }
    }

    /// Looks where the pointer is.
    fn point(&mut self, now: Instant) {
        self.pointer = self.eyes.pointer();
        self.ways.point(self.pointer, now);
        self.carry(now);
        let off = |(x, y): (f32, f32)| (self.pointer.0 - x).hypot(self.pointer.1 - y);
        if off(self.rests.0) > ABOUT {
            self.rests = (self.pointer, now);
        }
        let known = self.busy.is_some_and(|b| off((b.mid_x(), b.mid_y())) < AT_WORK.1 / 2.0);
        // On a figure it is there for that.
        if now >= self.rests.1 + RESTS && !known && !self.figures.values().any(|f| f.figure.solid) {
            self.busy = Some(Rect::new(self.pointer.0 - AT_WORK.0 / 2.0, self.pointer.1 - AT_WORK.1 / 2.0, AT_WORK.0, AT_WORK.1));
            self.tell_stage();
        }
    }

    /// Tells the plugins where things are, if that is not known to them yet.
    fn tell_stage(&mut self) {
        let moving = self.ways.flung().collect();
        let scene = |area| Scene { area, windows: &self.windows, moving: &moving, told: &self.told, busy: self.busy }.stage();
        let stage = self.area.filter(|_| self.looked && !self.away).and_then(scene);
        self.host.set_stage(stage);
    }

    /// Has the figures be as they are to be at `now`.
    fn draw(&mut self, now: Instant) {
        self.drawn = now;
        self.draws += 1;
        let pointed = self.on_stage(self.pointer).and_then(|at| self.host.at(at, now)).map(|(id, _)| id);
        let (mut there, mut new) = (HashSet::new(), Changes::default());
        let area = self.area.filter(|_| self.host.stage().is_some());
        for (area, (id, laid)) in area.iter().flat_map(|a| self.host.apart(now).into_iter().map(move |f| (a, f))) {
            let Some(foot) = laid.first().map(|l| l.at) else { continue };
            // On whole pixels: as sharp wherever it is, and not to be drawn anew for that.
            let whole = |v: f32| (v * area.scale).round() / area.scale;
            let at = (area.free.x + whole(foot.0), area.free.y + whole(foot.1));
            // With the button down on it, it hears of the mouse until that is up again.
            let solid = pointed == Some(id) || self.pressed.as_ref().is_some_and(|p| p.id == id);
            let (made, last) = (Made::of(&laid, foot, area.scale, area.dark), self.draws);
            let known = self.figures.get_mut(&id).and_then(|f| f.images.get_mut(&made));
            let image = match known {
                Some(k) => {
                    k.last = last;
                    k.image
                }
                None => {
                    let Some((drawn, (left, top))) = render::figure(&laid, foot, area.scale) else { continue };
                    let (width, height) = (drawn.width(), drawn.height());
                    let [x, y, w, h] = [left as f32, top as f32, width as f32, height as f32].map(|v| v / area.scale);
                    self.images += 1;
                    new.images.push(Image { id: self.images, rgba: drawn.take(), width, height, rect: Rect::new(x, y, w, h) });
                    self.images
                }
            };
            there.insert(id);
            let figure = Figure { id, at, image, solid };
            let shown = self.figures.entry(id).or_insert_with(|| {
                new.figures.push(figure.clone());
                Shown { figure: figure.clone(), images: HashMap::new() }
            });
            if shown.figure != figure {
                new.figures.push(figure.clone());
                shown.figure = figure;
            }
            shown.images.entry(made).or_insert(Kept { image, last });
            if shown.images.len() > KEPT {
                // The one not shown for the longest time.
                let oldest = shown.images.iter().min_by_key(|(_, k)| k.last).map(|(made, _)| made.clone());
                new.dropped.extend(oldest.and_then(|made| shown.images.remove(&made)).map(|k| k.image));
            }
        }
        self.figures.retain(|id, shown| {
            if !there.contains(id) {
                new.gone.push(*id);
                new.dropped.extend(shown.images.values().map(|k| k.image));
            }
            there.contains(id)
        });
        self.pressed.take_if(|p| !there.contains(&p.id));
        self.host.shown(now);
        if !new.is_empty() {
            let waiting = self.changes.lock().map(|mut c| {
                let waiting = !c.is_empty();
                c.add(new);
                waiting
            });
            if waiting.is_ok_and(|w| !w) {
                (self.say)(Event::Changed);
            }
        }
    }
}

mod ways;

#[cfg(test)]
mod tests;
