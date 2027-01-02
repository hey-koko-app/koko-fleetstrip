//! Plugins: programs of their own that show something over the cards, such as
//! a figure that moves about there. None comes with FleetStrip. Each is a folder in
//! `plugins`, beside the settings file, and runs only once it is turned on.
//!
//! A plugin is told on its standard input what it needs to know, and says on
//! its standard output what to show: first its pictures, then which of them
//! are where, and when, some time ahead. So nothing is said for each picture
//! of a movement, and nothing at all while it rests. docs/plugins.md has the
//! messages; what they may be is all a plugin can rely on.
//!
//! Those that say they can may also be turned on for the computer's own screen,
//! where their pictures are over its windows; see `roam`.

use crate::config;
use crate::i18n::Lang;
use crate::media::Shuffle;
use crate::platform;
use crate::render::{Canvas, Laid, Rect, Sprite};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

/// The version of the messages. A plugin made for a later one is not run.
pub const API: u32 = 1;
/// How many pictures a second a plugin does well to move in.
pub const FPS: u32 = 24;

/// The longest line a plugin may say, and the largest picture, in bytes.
const LONGEST_LINE: u64 = 4 << 20;
const LARGEST_PICTURE: usize = 8 << 20;
/// The most pictures one may have.
const MOST_PICTURES: usize = 500;
/// One that ended by itself is started again, after longer each time, and left alone after so many times…
const TRIES: u32 = 4;
/// … unless it had run for so long.
const RAN_WELL: Duration = Duration::from_secs(120);
/// How soon after a click on it one has to say that it opens something.
const ANSWER: Duration = Duration::from_secs(2);
/// So many are told of a reply, picked at random: were it all of them, all would call at once. And for so
/// long the same ones are told of the next, as they may still be about the first.
const CALLERS: usize = 4;
const CALLING: Duration = Duration::from_secs(20);
/// Pictures that are about one place for so long, their foot within so many units, stay there: others are told.
const STAYS: Duration = Duration::from_secs(1);
const ABOUT: f32 = 24.0;
/// How soon one says how it looks once it is picked up.
const AT_ONCE: Duration = Duration::from_millis(300);
/// How long one may take to end once its standard input is closed.
const LEAVE: Duration = Duration::from_secs(2);

// MARK: What is installed

/// A text in one language, or in several by their codes.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
enum Words {
    One(String),
    Each(BTreeMap<String, String>),
}

impl Default for Words {
    fn default() -> Self {
        Words::One(String::new())
    }
}

impl Words {
    fn in_lang(&self, lang: Lang) -> &str {
        match self {
            Words::One(s) => s,
            Words::Each(all) => {
                let known = [lang.code(), Lang::En.code()].iter().find_map(|c| all.get(*c));
                known.or_else(|| all.values().next()).map_or("", |s| s)
            }
        }
    }
}

/// What a plugin may hear of besides where things are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Hears {
    /// That Claude Code sessions or Codex threads replied.
    Replies,
    /// Clicks on its pictures in the floating window, and on nothing else there.
    Clicks,
    /// Where the pictures of other plugins stay, to keep out of their way.
    Others,
    /// That it is picked up with the mouse, which it cannot be otherwise.
    Drags,
    /// That a window it is on goes elsewhere, which it does not go along with otherwise.
    Rides,
    #[serde(other)]
    Other,
}

/// `plugin.json`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct Manifest {
    id: String,
    name: Words,
    #[serde(default)]
    description: Words,
    /// Which one it is, as it counts them itself.
    #[serde(default)]
    version: String,
    api: u32,
    program: String,
    #[serde(default)]
    hears: Vec<Hears>,
    /// Whether it may be turned on for the computer's screen too.
    #[serde(default)]
    screen: bool,
    /// Whether its pictures have a white edge all round, which is dark on that screen while windows are.
    #[serde(default)]
    edged: bool,
}

/// A plugin in its folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plugin {
    manifest: Manifest,
    program: PathBuf,
    /// When its program was last changed: a new one takes the place of the one running.
    made: Option<SystemTime>,
}

impl Plugin {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    fn read(folder: &Path) -> Result<Plugin, Wrong> {
        let id = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let read = std::fs::read_to_string(folder.join("plugin.json")).map_err(|e| e.to_string());
        let manifest: Manifest = match read.and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string())) {
            Ok(m) => m,
            Err(e) => return Err(Wrong { id, manifest: None, why: Why::Broken(format!("plugin.json: {e}")) }),
        };
        match Plugin::program(folder, &id, &manifest) {
            Ok(program) => {
                let made = program.metadata().and_then(|m| m.modified()).ok();
                Ok(Plugin { manifest, program, made })
            }
            Err(why) => Err(Wrong { id, manifest: Some(manifest), why }),
        }
    }

    /// The program of the plugin in `folder`, which is called `id`, if it can be run.
    fn program(folder: &Path, id: &str, manifest: &Manifest) -> Result<PathBuf, Why> {
        if id != manifest.id {
            return Err(Why::Broken(format!("its id, {:?}, is not the name of its folder", manifest.id)));
        }
        if manifest.api != API {
            return Err(Why::Api(manifest.api));
        }
        // A name in the folder, and nothing that leads out of it.
        let name = Path::new(&manifest.program);
        if name.components().count() != 1 || name.file_name().is_none() {
            return Err(Why::Broken(format!("its program, {:?}, is no file of its folder", manifest.program)));
        }
        let program = [folder.join(name), folder.join(format!("{}{}", manifest.program, std::env::consts::EXE_SUFFIX))];
        program.into_iter().find(|p| p.is_file()).ok_or(Why::Broken(format!("its program, {:?}, is not there", manifest.program)))
    }
}

/// A plugin that cannot be run.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wrong {
    /// The name of its folder.
    id: String,
    manifest: Option<Manifest>,
    why: Why,
}

/// Why a plugin cannot be run.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Why {
    /// It is made for this version of the messages, which is not the one there is.
    Api(u32),
    Broken(String),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Why::Api(api) => write!(f, "it is made for version {api} of the messages, and this FleetStrip has {API}"),
            Why::Broken(why) => f.write_str(why),
        }
    }
}

/// What the settings window shows of a plugin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offered {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Empty if it does not say.
    pub version: String,
    pub on: bool,
    /// Whether it is turned on for the computer's screen; None if that is not for it.
    pub screen: Option<bool>,
    /// Why it does not run though it is turned on, or would not.
    pub trouble: Option<String>,
}

impl Offered {
    /// Its name, and after that its ID, by which its folder and the settings file call it.
    pub fn title(&self) -> String {
        if self.name == self.id { self.id.clone() } else { format!("{} ({})", self.name, self.id) }
    }
}

/// The folder plugins are in.
pub fn folder() -> Option<PathBuf> {
    Some(config::dir()?.join("plugins"))
}

/// The plugins in `folder`, by their names, and what is wrong with those that cannot be run.
fn installed(folder: &Path) -> (Vec<Plugin>, Vec<Wrong>) {
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if !path.join("plugin.json").is_file() {
            continue;
        }
        match Plugin::read(&path) {
            Ok(p) => good.push(p),
            Err(e) => bad.push(e),
        }
    }
    good.sort_by(|a, b| a.id().cmp(b.id()));
    bad.sort_by(|a, b| a.id.cmp(&b.id));
    (good, bad)
}

// MARK: What is said

/// Where things are on the picture a plugin shows something on, in the layout's units.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Stage {
    pub width: u32,
    pub height: u32,
    /// Which desktop is shown, by its place.
    pub desktop: usize,
    pub cards: Vec<Card>,
    /// Where texts are: [x, y, width, height].
    pub texts: Vec<[i32; 4]>,
    /// Where anything is drawn on the cards, texts too, in blocks: [x, y, width, height].
    pub marks: Vec<[i32; 4]>,
    /// What there is to sit on between the cards, such as a branch: [x, y, x, y], from the left to the right end.
    pub perches: Vec<[i32; 4]>,
    /// Upright edges of cards of which not all is seen.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sides: Vec<Side>,
}

/// As much as is seen of an upright edge of a card.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Side {
    pub widget: String,
    pub x: f32,
    pub y: f32,
    pub height: f32,
    /// The card is to the right of it.
    pub right: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Card {
    /// The widget, as the settings file names it.
    pub widget: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Where the pictures of another plugin stay, now or later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
struct Place {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    /// It chose that place before the plugin told of this chose its own, which should make way, then.
    first: bool,
}

/// What a plugin is told, a line of JSON each.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Tell<'a> {
    /// First of all.
    Hello { api: u32, lang: &'a str, fps: u32 },
    /// Where things are, at first and whenever that changes; also after `Away`.
    Stage(&'a Stage),
    /// Nothing it shows is seen: the screen is locked, or a layout is edited.
    Away,
    /// Where the other plugins' pictures stay, at first and whenever that changes: none of its own.
    Others { places: &'a [Place] },
    /// Sessions replied just now.
    Replied { claude: usize, codex: usize },
    /// The mouse was clicked at (x, y) in the floating window: on one of its pictures, or where a click does nothing else.
    Clicked {
        x: i32,
        y: i32,
        #[serde(skip_serializing_if = "Option::is_none")]
        on: Option<&'a str>,
        /// How many of the sessions told of as `Replied` were not looked at since, for one that hears of replies.
        #[serde(skip_serializing_if = "is_zero")]
        unread: usize,
    },
    /// It was picked up with the mouse at (x, y), where its foot is, and goes where that goes.
    Grabbed { x: i32, y: i32 },
    /// It was let go with its foot at (x, y), or thrown there from where it stood.
    Dropped {
        x: i32,
        y: i32,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        thrown: bool,
    },
    /// What it is on goes elsewhere now, and it with that: it had better stay on it until told how far that was.
    Moving,
    /// What it is on went so far, and it with that: all it said is so far from where it said it.
    Carried { x: f32, y: f32 },
}

/// A plugin picked up with the mouse, on the computer's screen.
struct Held {
    /// Where the foot of its first picture is, whatever it says itself.
    foot: (f32, f32),
    /// It was let go, and is to say where it goes from there.
    let_go: bool,
    /// So many times it has still to say how it looks as it is held, which one that was told so
    /// does at once; and when it was told.
    awaited: u32,
    told: Instant,
}

/// A place on the stage where what stands there goes along with a card, so far from where that was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moved {
    pub place: Rect,
    pub by: (f32, f32),
    /// It is also for what holds on to the card beside or below it: for that, no edge to stand on counts.
    pub beside: bool,
    /// The card itself, if all of it goes so far: what is behind it goes along with it, and with no other.
    pub card: Option<Rect>,
}

/// What a plugin says, a line of JSON each.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Said {
    /// A picture it will show, `width` units wide, whose point (x, y) is its foot. Its PNG follows the line, `bytes` long.
    Picture { name: String, width: f32, x: f32, y: f32, bytes: usize },
    /// What to show from now on, in place of what it said before.
    Play { steps: Vec<Step> },
    /// To open the session that replied last of those not looked at yet: only in answer to a click on one of its pictures.
    OpenReply,
}

/// What to show from a moment on, until the next step.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Step {
    /// Milliseconds after it was said.
    at: u64,
    /// Not worth a picture of its own: shown with the next one there is.
    #[serde(default)]
    lazy: bool,
    /// It holds on to the side of a card, or hangs from it, rather than stand there.
    #[serde(default)]
    holds: bool,
    show: Vec<Show>,
}

impl Step {
    #[cfg(test)]
    pub fn new(at: u64, show: Vec<Show>) -> Self {
        Self { at, lazy: false, holds: false, show }
    }
}

/// One of its pictures, with its foot at (x, y).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Show {
    pub picture: String,
    pub x: f32,
    pub y: f32,
    /// Turned round left to right.
    #[serde(default)]
    pub flip: bool,
    /// How many times as high as it is, from its foot.
    #[serde(default = "one")]
    pub tall: f32,
    /// The cards it is behind, by their places among those of the stage; it is before all others.
    #[serde(default)]
    pub behind: Vec<usize>,
}

fn one() -> f32 {
    1.0
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// What the engine hears of a plugin, by the number of its run.
pub enum Heard {
    Picture(String, Sprite),
    Play(Vec<Step>, Instant),
    OpenReply,
    /// It ended, or said something that makes no sense.
    Gone(String),
}

type Hear = Arc<dyn Fn(u64, Heard) + Send + Sync>;

/// Reads what a plugin says until it ends. Its pictures are `edged`, or are not.
fn listen(out: impl Read, number: u64, edged: bool, hear: &Hear) {
    let mut out = BufReader::new(out);
    let mut pictures = 0;
    let why = loop {
        let mut line = Vec::new();
        match (&mut out).take(LONGEST_LINE).read_until(b'\n', &mut line) {
            Ok(0) => break "it ended".to_string(),
            Ok(_) if line.last() != Some(&b'\n') => break "a line was cut off or too long".to_string(),
            Ok(_) => {}
            Err(e) => break e.to_string(),
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        match serde_json::from_slice(&line) {
            Ok(Said::Picture { name, width, x, y, bytes }) => {
                pictures += 1;
                if bytes > LARGEST_PICTURE || pictures > MOST_PICTURES {
                    break "its pictures are too large or too many".to_string();
                }
                let mut png = vec![0; bytes];
                if let Err(e) = out.read_exact(&mut png) {
                    break format!("the picture {name:?} was cut off: {e}");
                }
                match Sprite::from_png(&png, width, (x, y)) {
                    Ok(s) => hear(number, Heard::Picture(name, s.edged(edged))),
                    Err(e) => break format!("the picture {name:?}: {e}"),
                }
            }
            Ok(Said::Play { mut steps }) => {
                steps.sort_by_key(|s| s.at);
                hear(number, Heard::Play(steps, Instant::now()));
            }
            Ok(Said::OpenReply) => hear(number, Heard::OpenReply),
            Err(e) => break format!("it said something else than a message: {e}"),
        }
    };
    hear(number, Heard::Gone(why));
}

/// Writes to a plugin what it is told, until nothing more can come or it does not read.
fn tell(mut to: ChildStdin, lines: Receiver<String>) {
    for line in lines {
        if to.write_all(line.as_bytes()).and_then(|_| to.flush()).is_err() {
            return;
        }
    }
}

// MARK: What is shown

/// What a plugin said to show, and what of it was.
struct Film {
    since: Instant,
    steps: Vec<Step>,
    /// The step last shown.
    shown: Option<usize>,
    /// Where the cards were when it was said.
    cards: Vec<Rect>,
    /// From which step to which its first foot is in one place for a while, and whether it holds on to something there.
    rests: Vec<(usize, usize, bool)>,
}

/// From which step to which the first foot is in one place for a while, in their order, and whether it holds on there.
fn rests(steps: &[Step]) -> Vec<(usize, usize, bool)> {
    /// In milliseconds. The last one is there from then on.
    const WHILE: u64 = 250;
    let foot = |i: usize| steps[i].show.first().map(|s| (s.x, s.y));
    let (mut all, mut from) = (Vec::new(), 0);
    while from < steps.len() {
        let next = (from + 1..steps.len()).find(|&i| foot(i) != foot(from)).unwrap_or(steps.len());
        if foot(from).is_some() && (next == steps.len() || steps[next].at - steps[from].at >= WHILE) {
            all.push((from, next - 1, steps[from..next].iter().any(|s| s.holds)));
        }
        from = next;
    }
    all
}

impl Film {
    /// The cards that are before what is shown.
    fn before(&self, s: &Show) -> Vec<Rect> {
        s.behind.iter().filter_map(|&i| self.cards.get(i)).copied().collect()
    }

    fn time(&self, step: usize) -> Instant {
        self.since + Duration::from_millis(self.steps[step].at)
    }

    /// The step to show at `now`.
    fn step(&self, now: Instant) -> Option<usize> {
        let gone = now.saturating_duration_since(self.since).as_millis() as u64;
        self.steps.partition_point(|s| s.at <= gone).checked_sub(1)
    }

    /// When the next step that wants a picture of its own is due, which may be past.
    fn due(&self) -> Option<Instant> {
        let next = self.shown.map_or(0, |i| i + 1);
        (next..self.steps.len()).find(|&i| !self.steps[i].lazy).map(|i| self.time(i))
    }

    /// How far what it shows at `now` is on its way to where the next step has it, while it moves:
    /// for a screen, which shows more pictures a second than there are steps.
    fn glide(&self, now: Instant) -> (f32, f32) {
        /// Steps further apart than this, or that far from each other, are no movement.
        const LONG: u64 = 130;
        const FAR: f32 = 130.0;
        let Some(i) = self.step(now) else { return (0.0, 0.0) };
        let foot = |i: usize| self.steps.get(i).and_then(|s| Some((s.at, s.show.first()?)));
        let (Some((from, a)), Some((to, b))) = (foot(i), foot(i + 1)) else { return (0.0, 0.0) };
        let (dx, dy, long) = (b.x - a.x, b.y - a.y, to - from);
        if long == 0 || long > LONG || dx.hypot(dy) > FAR {
            return (0.0, 0.0);
        }
        let p = (now.saturating_duration_since(self.time(i)).as_secs_f32() * 1000.0 / long as f32).min(1.0);
        (dx * p, dy * p)
    }

    /// Whether it moves without a stop about `now`, at ten steps a second or more: a blink does not.
    fn flows(&self, now: Instant) -> bool {
        const AROUND: Duration = Duration::from_millis(300);
        let near = |t: Instant| t + AROUND > now && t < now + AROUND;
        (0..self.steps.len()).filter(|&i| !self.steps[i].lazy && near(self.time(i))).count() >= 6
    }
}

/// Where a plugin's pictures are for a while.
struct Stay {
    /// The foot of the first of them.
    foot: (f32, f32),
    area: Rect,
    /// When they leave; never by what the plugin said so far, for the last one.
    until: Option<Instant>,
    /// When it chose that place, as the host counts: the lower, the earlier.
    turn: u64,
}

/// A plugin running.
struct Running {
    plugin: Plugin,
    number: u64,
    born: Instant,
    /// Lines for it; once this is gone, its standard input closes.
    lines: Option<Sender<String>>,
    child: Option<Child>,
    pictures: HashMap<String, Sprite>,
    film: Option<Film>,
    /// Where its pictures stay from now on, the last one last.
    stays: Vec<Stay>,
    /// What it was told last of the others' places.
    others: Vec<Place>,
    /// When one of its pictures was clicked, until it answered by opening something.
    clicked: Option<Instant>,
    held: Option<Held>,
    /// How far it was from where it said as it said the last of that, in the middle of a movement.
    entry: (f32, f32),
    /// It was told that what it is on goes elsewhere, and is to be told how far that was.
    rides: bool,
}

impl Running {
    fn start(plugin: Plugin, number: u64, hear: &Hear) -> Result<Running, String> {
        let folder = plugin.program.parent().unwrap_or(Path::new("."));
        let mut command = platform::command(&plugin.program);
        let mut child = command.current_dir(folder).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let (to, from): (Option<ChildStdin>, Option<ChildStdout>) = (child.stdin.take(), child.stdout.take());
        let (lines, waiting) = mpsc::channel();
        let (hear, edged) = (hear.clone(), plugin.manifest.edged);
        let named = |name: &str| std::thread::Builder::new().name(name.into());
        if let (Some(to), Some(from)) = (to, from) {
            let _ = named("plugin-tell").spawn(move || tell(to, waiting));
            let _ = named("plugin-hear").spawn(move || listen(from, number, edged, &hear));
        }
        Ok(Running {
            plugin,
            number,
            born: Instant::now(),
            lines: Some(lines),
            child: Some(child),
            pictures: HashMap::new(),
            film: None,
            stays: Vec::new(),
            others: Vec::new(),
            clicked: None,
            held: None,
            entry: (0.0, 0.0),
            rides: false,
        })
    }

    /// What the pictures of a step take up, and the foot of the first of them.
    fn area(&self, step: &Step) -> Option<((f32, f32), Rect)> {
        let areas = step.show.iter().filter_map(|s| Some(self.pictures.get(&s.picture)?.area((s.x, s.y), s.flip, s.tall)));
        let area = areas.reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            Rect::new(x, y, a.max_x().max(b.max_x()) - x, a.max_y().max(b.max_y()) - y)
        })?;
        Some(((step.show[0].x, step.show[0].y), area))
    }

    /// Where its pictures stay by what it said last, each chosen at `turn` if it was not going to stay there before.
    fn stays(&self, turn: u64) -> Vec<Stay> {
        let Some(film) = &self.film else { return Vec::new() };
        let foot = |i: usize| film.steps[i].show.first().map(|s| (s.x, s.y));
        let far = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
        let (mut all, mut from) = (Vec::new(), 0);
        while from < film.steps.len() {
            let about = |i: &usize| foot(from).zip(foot(*i)).is_some_and(|(a, b)| far(a, b) <= ABOUT);
            let to = (from + 1..film.steps.len()).find(|i| !about(i)).unwrap_or(film.steps.len());
            let until = (to < film.steps.len()).then(|| film.time(to));
            // As it is for the longest time while it is there.
            let long = |i: usize| if i + 1 < film.steps.len() { film.steps[i + 1].at - film.steps[i].at } else { u64::MAX };
            let most = (from..to).max_by_key(|&i| long(i)).and_then(|i| self.area(&film.steps[i]));
            if let Some((foot, area)) = most.filter(|_| until.is_none_or(|t| t >= film.time(from) + STAYS)) {
                let turn = self.stays.iter().find(|s| far(s.foot, foot) < 1.0).map_or(turn, |s| s.turn);
                all.push(Stay { foot, area, until, turn });
            }
            from = to;
        }
        all
    }

    fn tell(&self, what: &Tell) {
        if let (Some(lines), Ok(mut line)) = (&self.lines, serde_json::to_string(what)) {
            line.push('\n');
            let _ = lines.send(line);
        }
    }
}

impl Drop for Running {
    /// Has it end by itself, and ends it if it does not.
    fn drop(&mut self) {
        self.lines = None;
        let Some(mut child) = self.child.take() else { return };
        let wait = move || {
            let end = Instant::now() + LEAVE;
            while Instant::now() < end {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        };
        let _ = std::thread::Builder::new().name("plugin-end".into()).spawn(wait);
    }
}

/// How often one ended by itself, and when to start it again.
struct Failed {
    times: u32,
    again: Instant,
}

/// Those told of replies, by the numbers of their runs: a few of all that want to know.
struct Callers {
    who: Vec<u64>,
    /// Until when they may be about the last reply.
    until: Option<Instant>,
    /// They were told while nothing was seen of them, and call once they are seen.
    waiting: bool,
    chance: Shuffle,
}

impl Callers {
    fn new() -> Self {
        Self { who: Vec::new(), until: None, waiting: false, chance: Shuffle::new() }
    }

    /// Who of `all` is told of a reply at `now`: others each time, but for one that comes
    /// before those told of the last are done with it.
    fn pick(&mut self, all: &[u64], now: Instant, seen: bool) -> &[u64] {
        if !self.waiting && self.until.is_none_or(|t| t <= now) {
            self.who.clear();
        }
        self.who.retain(|n| all.contains(n));
        let mut others: Vec<u64> = all.iter().filter(|n| !self.who.contains(n)).copied().collect();
        self.chance.apply(&mut others);
        self.who.extend(others.iter().take(CALLERS - self.who.len()));
        (self.until, self.waiting) = (Some(now + CALLING), !seen);
        &self.who
    }

    /// Something is seen of them at `now`: those that waited for that call from now on.
    fn are_seen(&mut self, now: Instant) {
        if std::mem::take(&mut self.waiting) {
            self.until = Some(now + CALLING);
        }
    }
}

/// One of the pictures to show.
struct Shown<'a> {
    by: &'a Running,
    sprite: &'a Sprite,
    show: &'a Show,
    /// Where its foot is.
    at: (f32, f32),
    /// The cards it is behind.
    behind: Vec<Rect>,
}

/// The plugins installed, and those turned on, which run.
pub struct Host {
    folder: Option<PathBuf>,
    /// Whether this is for the computer's screen, where only those run that say they can.
    screen: bool,
    /// Whether windows are dark there.
    dark: bool,
    installed: Vec<Plugin>,
    wrong: Vec<Wrong>,
    running: Vec<Running>,
    failed: HashMap<String, Failed>,
    runs: u64,
    /// How many times a plugin said where it goes.
    turns: u64,
    hear: Hear,
    /// What each was told last: where things are, or None while nothing is seen.
    stage: Option<Stage>,
    callers: Callers,
    /// What goes along with cards on their way.
    moved: Vec<Moved>,
}

impl Host {
    /// `hear` is called, on another thread, with what plugins say.
    pub fn new(folder: Option<PathBuf>, hear: impl Fn(u64, Heard) + Send + Sync + 'static) -> Self {
        Self {
            folder,
            screen: false,
            dark: false,
            installed: Vec::new(),
            wrong: Vec::new(),
            running: Vec::new(),
            failed: HashMap::new(),
            runs: 0,
            turns: 0,
            hear: Arc::new(hear),
            stage: None,
            callers: Callers::new(),
            moved: Vec::new(),
        }
    }

    /// The same for the computer's screen.
    pub fn for_screen(folder: Option<PathBuf>, hear: impl Fn(u64, Heard) + Send + Sync + 'static) -> Self {
        Self { screen: true, ..Self::new(folder, hear) }
    }

    /// Looks which plugins there are, and has those in `on` run, and no others.
    /// Returns true if one that was shown no longer is.
    pub fn look(&mut self, on: &[String], lang: Lang) -> bool {
        let (mut installed, wrong) = self.folder.as_deref().map(installed).unwrap_or_default();
        installed.retain(|p| p.manifest.screen || !self.screen);
        for w in wrong.iter().filter(|w| !self.wrong.contains(w)) {
            eprintln!("FleetStrip: plugin {}: {}", w.id, w.why);
        }
        (self.installed, self.wrong) = (installed, wrong);
        let before = self.running.len();
        let wanted = |p: &Plugin| on.iter().any(|id| id == p.id());
        // One put in the place of another, or changed, starts anew.
        self.running.retain(|r| wanted(&r.plugin) && self.installed.contains(&r.plugin));
        let gone = self.running.len() < before;
        self.failed.retain(|id, _| on.contains(id));
        if gone {
            self.tell_others();
        }
        let all: Vec<Plugin> = self.installed.iter().filter(|p| wanted(p)).cloned().collect();
        for p in &all {
            let runs = self.running.iter().any(|r| r.plugin == *p);
            let wait = self.failed.get(p.id()).is_some_and(|f| f.times >= TRIES || Instant::now() < f.again);
            if runs || wait {
                continue;
            }
            self.runs += 1;
            match Running::start(p.clone(), self.runs, &self.hear) {
                Ok(r) => {
                    eprintln!("FleetStrip: plugin {} runs", p.id());
                    r.tell(&Tell::Hello { api: API, lang: lang.code(), fps: FPS });
                    self.running.push(r);
                    // The others' places first: it chooses its own as soon as it knows the stage.
                    self.tell_others();
                    if let (Some(s), Some(r)) = (&self.stage, self.running.last()) {
                        r.tell(&Tell::Stage(s));
                    }
                }
                Err(e) => {
                    eprintln!("FleetStrip: plugin {} does not start: {e}", p.id());
                    note_failure(&mut self.failed, p.id());
                }
            }
        }
        gone
    }

    /// The plugins installed, for the settings window: also those that cannot be run, and why.
    /// `roaming` are those turned on for the computer's screen.
    pub fn offered(&self, on: &[String], roaming: &[String], lang: Lang) -> Vec<Offered> {
        let t = lang.strings();
        let offer = |id: &str, m: Option<&Manifest>, trouble: Option<String>| {
            let words = |of: fn(&Manifest) -> &Words| m.map_or(String::new(), |m| of(m).in_lang(lang).to_string());
            let name = Some(words(|m| &m.name)).filter(|n| !n.is_empty()).unwrap_or(id.to_string());
            let version = m.map_or(String::new(), |m| m.version.clone());
            let listed = |all: &[String]| all.iter().any(|o| o == id);
            let screen = m.is_some_and(|m| m.screen && platform::roams()).then(|| listed(roaming));
            Offered { id: id.to_string(), name, description: words(|m| &m.description), version, on: listed(on), screen, trouble }
        };
        let given_up = |p: &Plugin| self.failed.get(p.id()).is_some_and(|f| f.times >= TRIES);
        let good = self.installed.iter().map(|p| offer(p.id(), Some(&p.manifest), given_up(p).then(|| t.plugin_ended.to_string())));
        let wrong = self.wrong.iter().map(|w| {
            let why = match &w.why {
                Why::Api(_) => t.plugin_other_version.to_string(),
                Why::Broken(why) => (t.plugin_broken)(why),
            };
            offer(&w.id, w.manifest.as_ref(), Some(why))
        });
        let mut all: Vec<_> = good.chain(wrong).collect();
        all.sort_by(|a, b| a.id.cmp(&b.id));
        all
    }

    /// Windows are dark on the computer's screen from now on, or are not: the edges of pictures go with that.
    pub fn set_dark(&mut self, dark: bool) {
        if std::mem::replace(&mut self.dark, dark) != dark {
            self.running.iter_mut().flat_map(|r| r.pictures.values_mut()).for_each(|s| s.set_dark(dark));
        }
    }

    /// Whether any runs.
    pub fn any(&self) -> bool {
        !self.running.is_empty()
    }

    /// Whether one wants to hear of replies.
    pub fn hears_replies(&self) -> bool {
        self.running.iter().any(|r| r.plugin.manifest.hears.contains(&Hears::Replies))
    }

    /// Takes in what a plugin said. Returns true if there is something else to show.
    pub fn heard(&mut self, number: u64, what: Heard) -> bool {
        // One that was ended may still have said something.
        let Some(i) = self.running.iter().position(|r| r.number == number) else { return false };
        match what {
            Heard::Picture(name, mut sprite) => {
                sprite.set_dark(self.dark);
                self.running[i].pictures.insert(name, sprite);
                false
            }
            Heard::Play(steps, since) => {
                let cards = self.stage.iter().flat_map(|s| &s.cards).map(|c| Rect::new(c.x, c.y, c.width, c.height)).collect();
                // Let go before that, it is where it says again.
                let r = &mut self.running[i];
                let held = r.held.is_some();
                r.held.take_if(|h| h.let_go && (h.awaited == 0 || since > h.told + AT_ONCE));
                if let Some(h) = &mut r.held {
                    h.awaited = h.awaited.saturating_sub(1);
                }
                let entry = if held { (0.0, 0.0) } else { self.carried(&self.running[i], since) };
                let film = Film { since, rests: rests(&steps), steps, shown: None, cards };
                (self.running[i].entry, self.running[i].film) = (entry, Some(film));
                self.turns += 1;
                self.running[i].stays = self.running[i].stays(self.turns);
                self.tell_others();
                true
            }
            // The engine sees to that; see `may_open`.
            Heard::OpenReply => false,
            Heard::Gone(why) => {
                let r = self.running.remove(i);
                eprintln!("FleetStrip: plugin {} is gone: {why}", r.plugin.id());
                if r.born.elapsed() > RAN_WELL {
                    self.failed.remove(r.plugin.id());
                }
                note_failure(&mut self.failed, r.plugin.id());
                self.tell_others();
                true
            }
        }
    }

    /// Tells each plugin that wants to know where the others stay, if that is not known to it yet.
    fn tell_others(&mut self) {
        let stays: Vec<Vec<(Rect, u64)>> = self.running.iter().map(|r| r.stays.iter().map(|s| (s.area, s.turn)).collect()).collect();
        for (i, r) in self.running.iter_mut().enumerate().filter(|(_, r)| r.plugin.manifest.hears.contains(&Hears::Others)) {
            let mine = r.stays.last().map_or(u64::MAX, |s| s.turn);
            let others = stays.iter().enumerate().filter(|(j, _)| *j != i).flat_map(|(_, s)| s);
            let round = |v: f32| v.round() as i32;
            let places: Vec<Place> = others.map(|(a, turn)| Place { x: round(a.x), y: round(a.y), width: round(a.w), height: round(a.h), first: *turn < mine }).collect();
            if places != r.others {
                r.tell(&Tell::Others { places: &places });
                r.others = places;
            }
        }
    }

    /// Tells where things are, if that is not known yet; None while nothing is seen.
    pub fn set_stage(&mut self, stage: Option<Stage>) {
        if self.stage == stage {
            return;
        }
        for r in &self.running {
            r.tell(&stage.as_ref().map_or(Tell::Away, Tell::Stage));
        }
        if stage.is_some() {
            self.callers.are_seen(Instant::now());
        }
        self.stage = stage;
    }

    pub fn stage(&self) -> Option<&Stage> {
        self.stage.as_ref()
    }

    /// Tells a few of those that want to hear of replies that so many sessions replied just now.
    pub fn replied(&mut self, claude: usize, codex: usize) {
        let all: Vec<u64> = self.running.iter().filter(|r| r.plugin.manifest.hears.contains(&Hears::Replies)).map(|r| r.number).collect();
        let few = self.callers.pick(&all, Instant::now(), self.stage.is_some());
        for r in self.running.iter().filter(|r| few.contains(&r.number)) {
            r.tell(&Tell::Replied { claude, codex });
        }
    }

    /// Whose picture is at (x, y) at `now`, and which, by its name: the last one shown is on top, and behind a card there is none.
    pub fn at(&self, (x, y): (f32, f32), now: Instant) -> Option<(u64, String)> {
        let on = |s: &Shown| s.sprite.is_at((x, y), s.at, s.show.flip, s.show.tall) && !s.behind.iter().any(|r| r.contains(x, y));
        self.showing(now).filter(on).last().map(|s| (s.by.number, s.show.picture.clone()))
    }

    /// Tells the plugin whose picture is at (x, y) at `now` of a click there, and
    /// how many replies are `unread`. Returns false if there is none.
    pub fn clicked(&mut self, (x, y): (f32, f32), now: Instant, unread: usize) -> bool {
        let Some((number, picture)) = self.at((x, y), now) else { return false };
        self.clicked_on(number, &picture, (x, y), unread);
        true
    }

    /// Tells the plugin whose run is `number` of a click on this picture of it.
    pub fn clicked_on(&mut self, number: u64, picture: &str, (x, y): (f32, f32), unread: usize) {
        let Some(r) = self.running.iter_mut().find(|r| r.number == number) else { return };
        let hears = &r.plugin.manifest.hears;
        if hears.contains(&Hears::Clicks) {
            let unread = if hears.contains(&Hears::Replies) { unread } else { 0 };
            r.tell(&Tell::Clicked { x: x.round() as i32, y: y.round() as i32, on: Some(picture), unread });
        }
        r.clicked = Some(Instant::now());
    }

    /// Where the foot of the first picture is that the plugin whose run is `number` shows at `now`.
    pub fn foot(&self, number: u64, now: Instant) -> Option<(f32, f32)> {
        self.showing(now).find(|s| s.by.number == number).map(|s| s.at)
    }

    /// Has a plugin picked up with the mouse be where that holds it, its foot at (x, y), until it is let go.
    /// Returns false if it cannot be picked up.
    pub fn hold(&mut self, number: u64, (x, y): (f32, f32)) -> bool {
        let Some(r) = self.running.iter_mut().find(|r| r.number == number && r.plugin.manifest.hears.contains(&Hears::Drags)) else { return false };
        let (mut awaited, mut told) = r.held.as_ref().map_or((0, Instant::now()), |h| (h.awaited, h.told));
        if r.held.as_ref().is_none_or(|h| h.let_go) {
            r.tell(&Tell::Grabbed { x: x.round() as i32, y: y.round() as i32 });
            (awaited, told) = (awaited + 1, Instant::now());
        }
        r.held = Some(Held { foot: (x, y), let_go: false, awaited, told });
        r.rides = false;
        true
    }

    /// Lets it go. It stays there until it says what it does then.
    pub fn let_go(&mut self, number: u64) {
        self.drop_it(number, false);
    }

    fn drop_it(&mut self, number: u64, thrown: bool) {
        let Some(r) = self.running.iter_mut().find(|r| r.number == number) else { return };
        let Some(held) = r.held.as_mut().filter(|h| !h.let_go) else { return };
        held.let_go = true;
        let (x, y) = held.foot;
        r.tell(&Tell::Dropped { x: x.round() as i32, y: y.round() as i32, thrown });
    }

    /// Has what is at these places go along with cards on their way, so far from where they were.
    pub fn carry(&mut self, moved: Vec<Moved>) {
        self.moved = moved;
    }

    /// How far a plugin is at `now` from where it says it is, as it is on a card on its way, is
    /// going there, or leaves it: the nearer to that, the more of its way.
    fn carried(&self, r: &Running, now: Instant) -> (f32, f32) {
        let none = (0.0, 0.0);
        let Some(film) = r.film.as_ref().filter(|_| r.held.is_none() && r.plugin.manifest.hears.contains(&Hears::Rides)) else { return none };
        if self.moved.is_empty() && r.entry == none {
            return none;
        }
        let (Some(i), foot) = (film.step(now), |i: usize| film.steps[i].show.first().map_or((0.0, 0.0), |s| (s.x, s.y))) else { return none };
        // Where it rests, and how far it goes along there.
        let rest = |n: usize| {
            let (from, _, holds) = film.rests[n];
            let (x, y) = foot(from);
            if let Some(card) = film.steps[from].show.first().and_then(|s| film.before(s).first().copied()) {
                return ((x, y), self.gone(&card));
            }
            let on = self.moved.iter().find(|m| (m.beside || !holds) && m.place.contains(x, y));
            ((x, y), on.map_or(none, |m| m.by))
        };
        let next = film.rests.iter().position(|(_, to, _)| *to >= i);
        if let Some(n) = next.filter(|n| film.rests[*n].0 <= i) {
            return rest(n).1;
        }
        let before = next.unwrap_or(film.rests.len()).checked_sub(1).map(rest);
        let (left, leaving) = before.unwrap_or((foot(0), r.entry));
        let Some((goal, coming)) = next.map(rest) else { return leaving };
        let on = film.glide(now);
        let at = (foot(i).0 + on.0, foot(i).1 + on.1);
        let far = |a: (f32, f32)| (a.0 - at.0).hypot(a.1 - at.1);
        let p = far(left) / (far(left) + far(goal)).max(0.01);
        (leaving.0 + (coming.0 - leaving.0) * p, leaving.1 + (coming.1 - leaving.1) * p)
    }

    /// How far that card is from where it was.
    fn gone(&self, card: &Rect) -> (f32, f32) {
        let same = |r: Rect| [r.x - card.x, r.y - card.y, r.w - card.w, r.h - card.h].iter().all(|d| d.abs() < 1.5);
        self.moved.iter().find(|m| m.card.is_some_and(same)).map_or((0.0, 0.0), |m| m.by)
    }

    /// Where that card is now.
    fn along(&self, card: Rect) -> Rect {
        let (x, y) = self.gone(&card);
        Rect::new(card.x + x, card.y + y, card.w, card.h)
    }

    /// Tells those so, once, that are on a card on its way at `now`, and not just leaving it or coming to it.
    pub fn board(&mut self, now: Instant) {
        let stays = |f: &Film| f.step(now).is_some_and(|i| f.rests.iter().any(|(from, to, _)| (*from..=*to).contains(&i)));
        for i in 0..self.running.len() {
            let r = &self.running[i];
            if !r.rides && r.film.as_ref().is_some_and(stays) && self.carried(r, now) != (0.0, 0.0) {
                let r = &mut self.running[i];
                r.rides = true;
                r.tell(&Tell::Moving);
            }
        }
    }

    /// Whether one goes along with a card at `now`.
    pub fn rides(&self, now: Instant) -> bool {
        self.running.iter().any(|r| self.carried(r, now) != (0.0, 0.0))
    }

    /// The cards stay where they are now: what went along is there, and told so.
    pub fn arrive(&mut self, now: Instant) {
        let far: Vec<(f32, f32)> = self.running.iter().map(|r| self.carried(r, now)).collect();
        let cards: Vec<Vec<Rect>> = self.running.iter().map(|r| r.film.iter().flat_map(|f| &f.cards).map(|c| self.along(*c)).collect()).collect();
        for ((r, (x, y)), cards) in self.running.iter_mut().zip(far).zip(cards) {
            if let Some(film) = &mut r.film {
                film.cards = cards;
            }
            r.entry = (0.0, 0.0);
            if !std::mem::take(&mut r.rides) && (x, y) == (0.0, 0.0) {
                continue;
            }
            let steps = r.film.iter_mut().flat_map(|f| &mut f.steps);
            steps.flat_map(|s| &mut s.show).for_each(|s| (s.x, s.y) = (s.x + x, s.y + y));
            for s in &mut r.stays {
                (s.foot.0, s.foot.1, s.area.x, s.area.y) = (s.foot.0 + x, s.foot.1 + y, s.area.x + x, s.area.y + y);
            }
            r.tell(&Tell::Carried { x, y });
        }
        self.moved.clear();
    }

    /// Throws off all that goes along with a card at `now`: they are to see where they come down. To be told
    /// where things are after `hold`, and let go after that: see `throw`.
    pub fn shake(&mut self, now: Instant) -> Vec<u64> {
        let on = |r: &&Running| self.carried(r, now) != (0.0, 0.0);
        let all: Vec<(u64, (f32, f32))> = self.running.iter().filter(on).filter_map(|r| Some((r.number, self.foot(r.number, now)?))).collect();
        for &(number, foot) in &all {
            self.hold(number, foot);
        }
        all.into_iter().map(|(number, _)| number).collect()
    }

    /// Lets one go that was shaken off.
    pub fn throw(&mut self, number: u64) {
        self.drop_it(number, true);
    }

    /// Whether the plugin whose run is `number` may open a session: once for
    /// each click on it, and right after that. It cannot by itself.
    pub fn may_open(&mut self, number: u64) -> bool {
        let r = self.running.iter_mut().find(|r| r.number == number && r.plugin.manifest.hears.contains(&Hears::Replies));
        r.and_then(|r| r.clicked.take()).is_some_and(|t| t.elapsed() < ANSWER)
    }

    /// Tells of a click at (x, y), where there is nothing to click.
    pub fn clicked_beside(&self, (x, y): (f32, f32)) {
        for r in self.running.iter().filter(|r| r.plugin.manifest.hears.contains(&Hears::Clicks)) {
            r.tell(&Tell::Clicked { x: x.round() as i32, y: y.round() as i32, on: None, unread: 0 });
        }
    }

    /// When the next picture is due for what they show.
    pub fn due(&self) -> Option<Instant> {
        self.running.iter().filter_map(|r| r.film.as_ref()?.due()).min()
    }

    /// Whether one moves without a stop at `now`.
    pub fn flows(&self, now: Instant) -> bool {
        self.running.iter().any(|r| r.film.as_ref().is_some_and(|f| f.flows(now)))
    }

    /// What to show at `now`.
    fn showing(&self, now: Instant) -> impl Iterator<Item = Shown<'_>> {
        self.running.iter().flat_map(move |r| {
            let step = r.film.as_ref().and_then(|f| Some((f, &f.steps[f.step(now)?])));
            step.into_iter().flat_map(move |(film, step)| {
                // Held, all of it is moved so that its first foot is where that is, before all cards.
                let held = r.held.as_ref().zip(step.show.first()).map(|(h, first)| (h.foot.0 - first.x, h.foot.1 - first.y));
                let carried = if held.is_none() { self.carried(r, now) } else { (0.0, 0.0) };
                step.show.iter().filter_map(move |show| {
                    let (by, behind) = held.map_or_else(|| (carried, film.before(show).into_iter().map(|r| self.along(r)).collect()), |by| (by, Vec::new()));
                    Some(Shown { by: r, sprite: r.pictures.get(&show.picture)?, show, at: (show.x + by.0, show.y + by.1), behind })
                })
            })
        })
    }

    /// What each plugin shows at `now`, to be drawn by itself: the number of its run, and its pictures, one over the other, where they are.
    pub fn apart(&self, now: Instant) -> Vec<(u64, Vec<Laid<'_>>)> {
        let mut all: Vec<(u64, Vec<Laid>)> = Vec::new();
        for Shown { by: r, sprite, show, at, behind } in self.showing(now) {
            let on = r.film.as_ref().filter(|_| r.held.is_none()).map_or((0.0, 0.0), |f| f.glide(now));
            let laid = Laid { sprite, name: &show.picture, at: (at.0 + on.0, at.1 + on.1), flip: show.flip, tall: show.tall, behind };
            match all.last_mut().filter(|(number, _)| *number == r.number) {
                Some((_, of_it)) => of_it.push(laid),
                None => all.push((r.number, vec![laid])),
            }
        }
        all
    }

    /// Lays what is to be shown at `now` over a picture.
    pub fn draw(&self, canvas: &mut Canvas, now: Instant) {
        for s in self.showing(now) {
            canvas.put_sprite(s.sprite, s.at, s.show.flip, s.show.tall, &s.behind);
        }
    }

    /// What is due at `now` is shown.
    pub fn shown(&mut self, now: Instant) {
        let mut left = false;
        for r in &mut self.running {
            if let Some(f) = &mut r.film {
                f.shown = f.step(now);
            }
            let before = r.stays.len();
            r.stays.retain(|s| s.until.is_none_or(|t| t > now));
            left |= r.stays.len() < before;
        }
        if left {
            self.tell_others();
        }
    }
}

fn note_failure(failed: &mut HashMap<String, Failed>, id: &str) {
    let f = failed.entry(id.to_string()).or_insert(Failed { times: 0, again: Instant::now() });
    f.times += 1;
    f.again = Instant::now() + Duration::from_secs(5 << f.times.min(6));
    if f.times >= TRIES {
        eprintln!("FleetStrip: plugin {id} is left alone until it is turned on again");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"id":"fish","name":{"en":"Fish","zh-Hans":"小鱼"},"version":"1.2","api":1,"program":"fish","hears":["replies","clicks","weather"]}"#;

    /// A folder of plugins with "fish" in it, whose program is `script`.
    fn folder(test: &str, json: &str, script: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fleetstrip-plugins-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("fish")).unwrap();
        std::fs::write(dir.join("fish/plugin.json"), json).unwrap();
        std::fs::write(dir.join("fish/fish"), script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("fish/fish"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    #[test]
    fn what_moves_is_on_its_way_between_two_steps() {
        let to = |at, x: f32| Step { at, lazy: false, holds: false, show: vec![Show { picture: "a".into(), x, y: 2.0 * x, flip: false, tall: 1.0, behind: Vec::new() }] };
        let since = Instant::now();
        // It walks, leaves the picture for another place, rests there, and has gone a little further after that.
        let film = Film { since, steps: vec![to(0, 0.0), to(40, 10.0), to(80, 400.0), to(120, 400.0), to(900, 404.0)], shown: None, cards: Vec::new(), rests: Vec::new() };
        let by = |ms| film.glide(since + Duration::from_millis(ms));
        assert_eq!([by(0), by(20), by(60), by(100), by(500), by(2000)], [(0.0, 0.0), (5.0, 10.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)]);
    }

    fn step(at: u64, lazy: bool) -> Step {
        Step { at, lazy, holds: false, show: vec![Show { picture: "a".into(), x: 1.0, y: 2.0, flip: false, tall: 1.0, behind: Vec::new() }] }
    }

    #[test]
    fn a_plugin_is_a_folder_with_a_program_of_its_own() {
        let dir = folder("read", JSON, "");
        let (good, bad) = installed(&dir);
        assert_eq!((good.len(), bad.len()), (1, 0));
        let words = |lang| good[0].manifest.name.in_lang(lang);
        assert_eq!((good[0].id(), words(Lang::ZhHans), words(Lang::Ko)), ("fish", "小鱼", "Fish"));
        for (from, to) in [(r#""id":"fish""#, r#""id":"crab""#), (r#""api":1"#, r#""api":2"#), (r#""program":"fish""#, r#""program":"../fish/fish""#), (r#""program":"fish""#, r#""program":"cat""#), ("{", "")] {
            std::fs::write(dir.join("fish/plugin.json"), JSON.replacen(from, to, 1)).unwrap();
            let (good, bad) = installed(&dir);
            assert_eq!((good.len(), bad.len()), (0, 1), "{to}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_that_cannot_be_run_is_offered_with_the_reason() {
        let dir = folder("wrong", &JSON.replace(r#""api":1"#, r#""api":2"#), "");
        std::fs::create_dir_all(dir.join("ant")).unwrap();
        std::fs::write(dir.join("ant/plugin.json"), "{").unwrap();
        let mut host = Host::new(Some(dir.clone()), |_, _| {});
        let on = ["fish".to_string()];
        host.look(&on, Lang::ZhHans);
        let all = host.offered(&on, &[], Lang::ZhHans);
        // By its folder's name where nothing else is known of it.
        let shown: Vec<_> = all.iter().map(|p| (p.name.as_str(), p.version.as_str(), p.on)).collect();
        assert_eq!((shown, host.any()), (vec![("ant", "", false), ("小鱼", "1.2", true)], false));
        assert_eq!([all[0].title(), all[1].title()], ["ant", "小鱼 (fish)"]);
        assert!(all[0].trouble.as_ref().is_some_and(|t| t.contains("plugin.json")));
        assert_eq!(all[1].trouble.as_deref(), Some(Lang::ZhHans.strings().plugin_other_version));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_film_shows_each_step_from_its_time_on() {
        let since = Instant::now();
        let mut f = Film { since, steps: vec![step(100, false), step(200, true), step(300, false)], shown: None, cards: Vec::new(), rests: Vec::new() };
        let at = |ms| since + Duration::from_millis(ms);
        assert_eq!((f.step(at(99)), f.step(at(100)), f.step(at(250)), f.step(at(5000))), (None, Some(0), Some(1), Some(2)));
        assert_eq!(f.due(), Some(at(100)));
        f.shown = f.step(at(110));
        // The lazy one waits for a picture there is anyway.
        assert_eq!(f.due(), Some(at(300)));
        f.shown = f.step(at(350));
        assert_eq!(f.due(), None);
    }

    #[test]
    fn it_flows_only_while_many_steps_follow_each_other() {
        let since = Instant::now();
        // Still but for a blink, then a second's movement.
        let steps = [0, 1000, 1042, 1167].into_iter().chain((0..24).map(|i| 3000 + i * 42)).map(|t| step(t, false)).collect();
        let f = Film { since, steps, shown: None, cards: Vec::new(), rests: Vec::new() };
        let flows = |ms| f.flows(since + Duration::from_millis(ms));
        assert_eq!([500, 1050, 2500, 3200, 3700, 4500].map(flows), [false, false, false, true, true, false]);
        // Waving in place, each pose for two or three pictures.
        let steps = (0..12).map(|i| step(i * 95, false)).collect();
        assert!(Film { since, steps, shown: None, cards: Vec::new(), rests: Vec::new() }.flows(since + Duration::from_millis(500)));
    }

    #[test]
    fn what_is_said_is_read_until_it_makes_no_sense() {
        let png = tiny_skia::Pixmap::new(4, 4).unwrap().encode_png().unwrap();
        let mut said = format!("{{\"type\":\"picture\",\"name\":\"a\",\"width\":4,\"x\":2,\"y\":4,\"bytes\":{}}}\n", png.len()).into_bytes();
        said.extend(&png);
        said.extend(b"\n{\"type\":\"play\",\"steps\":[{\"at\":80,\"show\":[]},{\"at\":0,\"lazy\":true,\"show\":[{\"picture\":\"a\",\"x\":1,\"y\":2}]}]}\nhello\n{}\n");
        let (tx, rx) = mpsc::channel();
        let hear: Hear = Arc::new(move |n, h| tx.send((n, h)).unwrap());
        listen(&said[..], 7, false, &hear);
        let heard: Vec<(u64, Heard)> = rx.try_iter().collect();
        assert!(heard.iter().all(|(n, _)| *n == 7) && heard.len() == 3);
        assert!(matches!(&heard[0].1, Heard::Picture(name, _) if name == "a"));
        let Heard::Play(steps, _) = &heard[1].1 else { panic!() };
        assert_eq!((steps[0].at, steps[0].lazy, steps[0].show[0].tall, steps[1].at), (0, true, 1.0, 80));
        assert!(matches!(&heard[2].1, Heard::Gone(why) if why.contains("message")));
    }

    #[test]
    fn a_picture_that_never_comes_whole_ends_it() {
        for said in ["{\"type\":\"picture\",\"name\":\"a\",\"width\":4,\"x\":2,\"y\":4,\"bytes\":99}\nshort", "{\"type\":\"picture\",\"name\":\"a\",\"width\":4,\"x\":2,\"y\":4,\"bytes\":999999999}\n"] {
            let (tx, rx) = mpsc::channel();
            let hear: Hear = Arc::new(move |_, h| tx.send(h).unwrap());
            listen(said.as_bytes(), 1, false, &hear);
            assert!(matches!(rx.try_iter().collect::<Vec<_>>()[..], [Heard::Gone(_)]));
        }
    }

    /// The whole of it with a plugin that is a shell script: turned on, told, heard, and turned off.
    #[cfg(unix)]
    #[test]
    fn a_plugin_runs_while_it_is_on() {
        // It says what it was told, as the name of a picture shown.
        let script = "#!/bin/sh\nwhile read -r line; do\n  case $line in\n    *hello*zh-Hans*) n=hello;; *stage*claude*) n=stage;; *replied*2*) n=replied;; *clicked*on*spot*unread*1*) n=on;; *clicked*7*) n=beside;; *away*) n=away;; *) n=other;;\n  esac\n  echo '{\"type\":\"play\",\"steps\":[{\"at\":0,\"show\":[{\"picture\":\"'$n'\",\"x\":0,\"y\":0}]}]}'\ndone\necho bye > ended\n";
        let dir = folder("run", JSON, script);
        let (tx, rx) = mpsc::channel();
        let mut host = Host::new(Some(dir.clone()), move |n, h| drop(tx.send((n, h))));
        assert!(!host.look(&[], Lang::ZhHans) && !host.any());
        let offered = host.offered(&[], &[], Lang::ZhHans);
        assert_eq!(offered, [Offered { id: "fish".into(), name: "小鱼".into(), version: "1.2".into(), ..Default::default() }]);
        let on = ["fish".to_string()];
        host.look(&on, Lang::ZhHans);
        assert!(host.any() && host.hears_replies() && host.offered(&on, &[], Lang::En)[0].on);
        let card = Card { widget: "claude".into(), x: 0.0, y: 0.0, width: 9.0, height: 9.0 };
        host.set_stage(Some(Stage { width: 100, height: 50, cards: vec![card], ..Default::default() }));
        host.replied(2, 0);
        host.clicked_beside((7.0, 8.0));
        host.set_stage(None);
        for expected in ["hello", "stage", "replied", "beside", "away"] {
            let (n, h) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
            assert!(matches!(&h, Heard::Play(steps, _) if steps[0].show[0].picture == expected), "{expected}");
            assert!(host.heard(n, h) && host.due().is_some());
            host.shown(Instant::now());
            assert!(host.due().is_none());
        }
        // A picture of its own can be clicked where it is, and nowhere else.
        let mut spot = tiny_skia::Pixmap::new(4, 4).unwrap();
        spot.fill(tiny_skia::Color::WHITE);
        let spot = Sprite::from_png(&spot.encode_png().unwrap(), 4.0, (2.0, 4.0)).unwrap();
        let (n, now) = (host.runs, Instant::now());
        host.heard(n, Heard::Picture("spot".into(), spot));
        host.heard(n, Heard::Play(vec![Step { at: 0, lazy: false, holds: false, show: vec![Show { picture: "spot".into(), x: 50.0, y: 20.0, flip: false, tall: 1.0, behind: Vec::new() }] }], now));
        assert!(!host.clicked((50.0, 21.0), now, 1) && !host.may_open(n) && host.clicked((49.0, 18.0), now, 1));
        // It may open a session then, once.
        assert!(!host.may_open(n + 1) && host.may_open(n) && !host.may_open(n));
        let (_, h) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(matches!(&h, Heard::Play(steps, _) if steps[0].show[0].picture == "on"));
        // Behind the card, which is 9 units wide and high, it cannot be clicked; beside that, it can.
        let half = Show { picture: "spot".into(), x: 9.0, y: 8.0, flip: false, tall: 1.0, behind: vec![0, 7] };
        let card = Card { widget: "claude".into(), x: 0.0, y: 0.0, width: 9.0, height: 9.0 };
        host.set_stage(Some(Stage { width: 100, height: 50, cards: vec![card], ..Default::default() }));
        host.heard(n, Heard::Play(vec![Step { at: 0, lazy: false, holds: false, show: vec![half] }], now));
        assert!(!host.clicked((8.0, 6.0), now, 0) && host.clicked((10.0, 6.0), now, 0));
        // Looking again changes nothing; turned off, it is let go and ends by itself.
        assert!(!host.look(&on, Lang::ZhHans) && host.look(&[], Lang::ZhHans) && !host.any());
        let end = Instant::now() + Duration::from_secs(20);
        while !dir.join("fish/ended").exists() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plugin that writes down what it is told is picked up and let go.
    #[cfg(unix)]
    #[test]
    fn a_plugin_picked_up_is_where_it_is_held() {
        let dir = folder("held", &JSON.replace("weather", "drags"), "#!/bin/sh\ncat > heard\n");
        let mut host = Host::new(Some(dir.clone()), |_, _| {});
        host.look(&["fish".to_string()], Lang::En);
        let (n, now) = (host.runs, Instant::now());
        let png = tiny_skia::Pixmap::new(20, 40).unwrap().encode_png().unwrap();
        host.heard(n, Heard::Picture("a".into(), Sprite::from_png(&png, 10.0, (4.0, 18.0)).unwrap()));
        let show = |x: f32, y: f32| Show { picture: "a".into(), x, y, flip: false, tall: 1.0, behind: vec![0] };
        let goes = |host: &mut Host, x: f32| host.heard(n, Heard::Play(vec![Step { at: 0, lazy: false, holds: false, show: vec![show(x, 40.0), show(x + 5.0, 30.0)] }], now));
        let card = Card { widget: "claude".into(), x: 0.0, y: 0.0, width: 90.0, height: 90.0 };
        host.set_stage(Some(Stage { width: 100, height: 50, cards: vec![card], ..Default::default() }));
        goes(&mut host, 50.0);
        let at = |host: &Host| host.apart(now)[0].1.iter().map(|l| (l.at, l.behind.len())).collect::<Vec<_>>();
        assert_eq!((at(&host), host.foot(n, now)), (vec![((50.0, 40.0), 1), ((55.0, 30.0), 1)], Some((50.0, 40.0))));
        // Held, it is there with all its pictures, before all cards, whatever it says.
        assert!(!host.hold(n + 1, (7.0, 8.0)) && host.hold(n, (70.2, 20.0)));
        goes(&mut host, 10.0);
        assert_eq!(at(&host), [((70.2, 20.0), 0), ((75.2, 10.0), 0)]);
        assert!(host.hold(n, (80.0, 21.0)));
        host.let_go(n);
        host.let_go(n);
        // It stays there until it says where it goes then.
        assert_eq!(at(&host)[0], ((80.0, 21.0), 0));
        goes(&mut host, 30.0);
        assert_eq!(at(&host)[0], ((30.0, 40.0), 1));
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let heard = std::fs::read_to_string(dir.join("fish/heard")).unwrap_or_default();
            if heard.ends_with("{\"type\":\"grabbed\",\"x\":70,\"y\":20}\n{\"type\":\"dropped\",\"x\":80,\"y\":21}\n") {
                break;
            }
            assert!(Instant::now() < end, "{heard}");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(host);
        // One that does not hear of it cannot be picked up.
        std::fs::write(dir.join("fish/plugin.json"), JSON).unwrap();
        let mut host = Host::new(Some(dir.clone()), |_, _| {});
        host.look(&["fish".to_string()], Lang::En);
        assert!(!host.hold(host.runs, (1.0, 1.0)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Behind a card that goes elsewhere, a plugin goes along with that, and is behind it there too.
    #[cfg(unix)]
    #[test]
    fn a_plugin_goes_along_with_what_it_is_behind() {
        let dir = folder("behind", &JSON.replace("weather", "drags\",\"rides"), "#!/bin/sh\ncat > heard\n");
        let mut host = Host::new(Some(dir.clone()), |_, _| {});
        host.look(&["fish".to_string()], Lang::En);
        let (n, now) = (host.runs, Instant::now());
        let png = tiny_skia::Pixmap::new(20, 40).unwrap().encode_png().unwrap();
        host.heard(n, Heard::Picture("a".into(), Sprite::from_png(&png, 10.0, (4.0, 18.0)).unwrap()));
        let card = Card { widget: "window".into(), x: 100.0, y: 100.0, width: 300.0, height: 200.0 };
        host.set_stage(Some(Stage { width: 900, height: 700, cards: vec![card], ..Default::default() }));
        let show = vec![Show { picture: "a".into(), x: 200.0, y: 200.0, flip: false, tall: 1.0, behind: vec![0] }];
        host.heard(n, Heard::Play(vec![Step { at: 0, lazy: false, holds: false, show }], now));
        let seen = |host: &Host| host.apart(now)[0].1.iter().map(|l| (l.at, l.behind.clone())).next().unwrap();
        let moved = |card: Rect| vec![Moved { place: Rect::new(0.0, 0.0, 900.0, 700.0), by: (40.0, -20.0), beside: true, card: Some(card) }];
        let (here, there) = (Rect::new(100.0, 100.0, 300.0, 200.0), Rect::new(140.0, 80.0, 300.0, 200.0));
        // Another one is on its way, and then its own, which stays where it is then.
        host.carry(moved(Rect::new(50.0, 50.0, 600.0, 400.0)));
        assert_eq!(seen(&host), ((200.0, 200.0), vec![here]));
        host.carry(moved(here));
        assert_eq!(seen(&host), ((240.0, 180.0), vec![there]));
        host.arrive(now);
        assert_eq!(seen(&host), ((240.0, 180.0), vec![there]));
        drop(host);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plugin on a card that goes elsewhere goes along, comes to it or leaves it, and is told in the end.
    #[cfg(unix)]
    #[test]
    fn a_plugin_goes_along_with_what_it_is_on() {
        let dir = folder("rides", &JSON.replace("weather", "drags\",\"rides"), "#!/bin/sh\ncat > heard\n");
        let mut host = Host::new(Some(dir.clone()), |_, _| {});
        host.look(&["fish".to_string()], Lang::En);
        let (n, t0) = (host.runs, Instant::now());
        let at = |ms| t0 + Duration::from_millis(ms);
        let png = tiny_skia::Pixmap::new(20, 40).unwrap().encode_png().unwrap();
        host.heard(n, Heard::Picture("a".into(), Sprite::from_png(&png, 10.0, (4.0, 18.0)).unwrap()));
        host.set_stage(Some(Stage { width: 900, height: 500, ..Default::default() }));
        // On the card from the start, off to the floor in four steps, there for a second, and back.
        let to = |ms, x: f32, y: f32| Step { at: ms, lazy: false, holds: false, show: vec![Show { picture: "a".into(), x, y, flip: false, tall: 1.0, behind: Vec::new() }] };
        let film = || vec![to(0, 100.0, 50.0), to(1000, 100.0, 150.0), to(1040, 100.0, 250.0), to(1080, 100.0, 350.0), to(1120, 100.0, 450.0), to(2120, 100.0, 350.0), to(2160, 100.0, 50.0)];
        host.heard(n, Heard::Play(film(), t0));
        let foot = |host: &Host, ms| host.foot(n, at(ms)).unwrap();
        let moved = |x: f32, y: f32| vec![Moved { place: Rect::new(0.0, 40.0, 200.0, 20.0), by: (x, y), beside: false, card: None }];
        assert!(foot(&host, 10) == (100.0, 50.0) && !host.rides(at(10)));
        host.board(at(10));
        host.carry(moved(40.0, 20.0));
        assert!(foot(&host, 10) == (140.0, 70.0) && host.rides(at(10)));
        // On it, it is told so, once; not while it leaves it, or is on the floor.
        [1040, 1500, 10, 20].into_iter().for_each(|ms| host.board(at(ms)));
        // The further it is from it, the less it goes along; on the floor it does not, and comes to where the card is now.
        let off = |ms| { let (x, y) = foot(&host, ms); (x - 100.0, y - film().iter().rev().find(|s| s.at <= ms).unwrap().show[0].y) };
        let (near, far) = (off(1000), off(1080));
        assert!((near.0 - 30.0).abs() < 0.1 && (near.1 - 15.0).abs() < 0.1 && (far.0 - 10.0).abs() < 0.1, "{near:?} {far:?}");
        assert!(off(1500) == (0.0, 0.0) && !host.rides(at(1500)) && off(2130).0 > 5.0 && off(3000) == (40.0, 20.0));
        // Something else said in the middle of that begins where it is seen, not where it was said.
        host.heard(n, Heard::Play(vec![to(0, 100.0, 150.0), to(40, 100.0, 300.0), to(80, 100.0, 450.0)], at(1000)));
        let first = foot(&host, 1000);
        assert!((first.0 - 130.0).abs() < 0.1 && (first.1 - 165.0).abs() < 0.1 && foot(&host, 1100) == (100.0, 450.0), "{first:?}");
        // The card stays there: it is where it was seen, by what it said itself now, and is told.
        host.heard(n, Heard::Play(film(), t0));
        host.arrive(at(10));
        assert!(foot(&host, 10) == (140.0, 70.0) && !host.rides(at(10)));
        // Shaken off, it is where it was until it says where it comes down, and not only how it looks as it is held.
        host.carry(vec![Moved { place: Rect::new(0.0, 60.0, 200.0, 20.0), by: (5.0, 0.0), beside: false, card: None }]);
        assert_eq!(host.shake(at(20)), [n]);
        host.carry(Vec::new());
        host.throw(n);
        host.heard(n, Heard::Play(vec![to(0, 145.0, 70.0)], at(30)));
        assert_eq!(foot(&host, 40), (145.0, 70.0));
        host.heard(n, Heard::Play(vec![to(0, 145.0, 450.0)], at(50)));
        assert_eq!(foot(&host, 60), (145.0, 450.0));
        let wanted = "\n{\"type\":\"moving\"}\n{\"type\":\"carried\",\"x\":40.0,\"y\":20.0}\n{\"type\":\"grabbed\",\"x\":145,\"y\":70}\n{\"type\":\"dropped\",\"x\":145,\"y\":70,\"thrown\":true}\n";
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let heard = std::fs::read_to_string(dir.join("fish/heard")).unwrap_or_default();
            if heard.ends_with(wanted) {
                assert_eq!(heard.matches("moving").count(), 1);
                break;
            }
            assert!(Instant::now() < end, "{heard}");
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(host);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two plugins that write down what they are told: each hears where the other
    /// goes, and whether it was there first.
    #[cfg(unix)]
    #[test]
    fn plugins_hear_of_each_others_places() {
        let json = JSON.replace("weather", "others");
        let dir = folder("others", &json, "#!/bin/sh\ncat > heard\n");
        std::fs::create_dir_all(dir.join("crab")).unwrap();
        std::fs::write(dir.join("crab/plugin.json"), json.replace("\"fish\"", "\"crab\"")).unwrap();
        std::fs::copy(dir.join("fish/fish"), dir.join("crab/crab")).unwrap();
        let mut host = Host::new(Some(dir.clone()), |_, _| {});
        let on = ["fish".to_string(), "crab".to_string()];
        host.look(&on, Lang::En);
        let number = |host: &Host, id: &str| host.running.iter().find(|r| r.plugin.id() == id).unwrap().number;
        let (crab, fish) = (number(&host, "crab"), number(&host, "fish"));
        for n in [crab, fish] {
            let png = tiny_skia::Pixmap::new(20, 40).unwrap().encode_png().unwrap();
            host.heard(n, Heard::Picture("a".into(), Sprite::from_png(&png, 10.0, (4.0, 18.0)).unwrap()));
        }
        // It passes by somewhere else before, and is not there for long.
        let goes = |host: &mut Host, n, x: f32, flip| {
            let show = |x| vec![Show { picture: "a".into(), x, y: 40.0, flip, tall: 1.0, behind: Vec::new() }];
            host.heard(n, Heard::Play(vec![Step { at: 0, lazy: false, holds: false, show: show(1.0) }, Step { at: 900, lazy: false, holds: false, show: show(x) }], Instant::now()));
        };
        goes(&mut host, crab, 50.0, false);
        goes(&mut host, fish, 52.0, true);
        goes(&mut host, crab, 80.0, false);
        // Staying where it is, it says nothing new.
        goes(&mut host, crab, 80.0, false);
        // Where it stays first, others are told of until it has left.
        let there = |at, x| Step { at, lazy: false, holds: false, show: vec![Show { picture: "a".into(), x, y: 40.0, flip: false, tall: 1.0, behind: Vec::new() }] };
        let now = Instant::now();
        host.heard(crab, Heard::Play(vec![there(0, 80.0), there(500, 85.0), there(3000, 200.0)], now));
        host.shown(now + Duration::from_millis(2900));
        host.shown(now + Duration::from_millis(3000));
        host.look(&on[..1], Lang::En);
        let one = |x: i32, first: bool| format!("{{\"x\":{x},\"y\":22,\"width\":10,\"height\":20,\"first\":{first}}}");
        let place = |x: i32, first: bool| format!("[{}]", one(x, first));
        let told = |id: &str, all: &[String]| {
            let end = Instant::now() + Duration::from_secs(20);
            loop {
                let heard = std::fs::read_to_string(dir.join(id).join("heard")).unwrap_or_default();
                let others: Vec<&str> = heard.lines().filter_map(|l| l.strip_prefix("{\"type\":\"others\",\"places\":")?.strip_suffix('}')).collect();
                if others == all {
                    return;
                }
                assert!(Instant::now() < end, "{id} heard {others:?}, not {all:?}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        told("fish", &[place(46, true), place(76, false), format!("[{},{}]", one(81, false), one(196, false)), place(196, false), "[]".into()]);
        told("crab", &[place(46, false), place(46, true)]);
        drop(host);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_few_at_random_are_told_of_a_reply() {
        let (all, t0) = ((1..=10).collect::<Vec<u64>>(), Instant::now());
        let at = |s| t0 + Duration::from_secs(s);
        let mut c = Callers::new();
        let mut told = [0; 11];
        for i in 0..1000 {
            let who = c.pick(&all, at(60 * i), true).to_vec();
            assert!(who.len() == CALLERS && who.iter().all(|n| who.iter().filter(|m| *m == n).count() == 1));
            who.iter().for_each(|&n| told[n as usize] += 1);
        }
        // Each about as often as any other.
        assert!(told[1..].iter().all(|n| (300..500).contains(n)), "{told:?}");
        // All of them, if they are no more than that.
        assert_eq!((c.pick(&[], at(70_000), true).len(), c.pick(&all[..3], at(70_100), true).len()), (0, 3));
    }

    #[test]
    fn no_more_than_a_few_call_at_a_time() {
        let (all, t0) = ((1..=100).collect::<Vec<u64>>(), Instant::now());
        let at = |s| t0 + Duration::from_secs(s);
        let mut c = Callers::new();
        // Of a reply soon after another, the same ones are told, again and again.
        let first = c.pick(&all, at(0), true).to_vec();
        assert!(c.pick(&all, at(15), true) == first && c.pick(&all, at(30), true) == first);
        // One of them is gone: another one takes its place, and the rest stay.
        let left: Vec<u64> = all.iter().filter(|n| **n != first[1]).copied().collect();
        let then = c.pick(&left, at(40), true).to_vec();
        assert!(then.len() == CALLERS && first.iter().filter(|n| then.contains(n)).count() == CALLERS - 1);
        // While nothing is seen of them they keep it to themselves: so the same ones are told
        // of all replies until then, and right after.
        let unseen = c.pick(&all, at(1000), false).to_vec();
        assert!(unseen != then && c.pick(&all, at(5000), false) == unseen);
        c.are_seen(at(9000));
        assert!(c.pick(&all, at(9010), true) == unseen && c.pick(&all, at(9100), true) != unseen);
    }

    /// Six plugins that write down what they are told: four of them hear of a reply.
    #[cfg(unix)]
    #[test]
    fn not_all_plugins_hear_of_a_reply() {
        let dir = folder("few", JSON, "#!/bin/sh\ncat > heard\n");
        let on: Vec<String> = ["fish", "crab", "snail", "squid", "whale", "seal"].map(String::from).to_vec();
        for id in &on[1..] {
            std::fs::create_dir_all(dir.join(id)).unwrap();
            std::fs::write(dir.join(id).join("plugin.json"), JSON.replace("\"id\":\"fish\"", &format!("\"id\":\"{id}\""))).unwrap();
            std::fs::copy(dir.join("fish/fish"), dir.join(id).join("fish")).unwrap();
        }
        let mut host = Host::new(Some(dir.clone()), |_, _| {});
        host.look(&on, Lang::En);
        host.set_stage(Some(Stage { width: 100, height: 50, ..Default::default() }));
        host.replied(1, 0);
        host.set_stage(None);
        // Each has heard all there was for it once it was told that nothing is seen.
        let end = Instant::now() + Duration::from_secs(20);
        let heard = |id: &String| std::fs::read_to_string(dir.join(id).join("heard")).unwrap_or_default();
        while !on.iter().all(|id| heard(id).contains("away")) {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(on.iter().filter(|id| heard(id).contains("\"replied\",\"claude\":1")).count(), CALLERS);
        drop(host);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_plugin_that_ends_by_itself_is_not_started_at_once() {
        let dir = folder("ends", JSON, "#!/bin/sh\nexit 3\n");
        let (tx, rx) = mpsc::channel();
        let mut host = Host::new(Some(dir.clone()), move |n, h| drop(tx.send((n, h))));
        let on = ["fish".to_string()];
        host.look(&on, Lang::En);
        let (n, h) = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(matches!(h, Heard::Gone(_)) && host.heard(n, h) && !host.any());
        host.look(&on, Lang::En);
        assert!(!host.any());
        // Left alone after a few times, which the settings window says.
        assert_eq!(host.offered(&on, &[], Lang::En)[0].trouble, None);
        for _ in 1..TRIES {
            note_failure(&mut host.failed, "fish");
        }
        assert_eq!(host.offered(&on, &[], Lang::En)[0].trouble.as_deref(), Some(Lang::En.strings().plugin_ended));
        // Turned off and on again, it gets another try.
        host.look(&[], Lang::En);
        host.look(&on, Lang::En);
        assert!(host.any());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
