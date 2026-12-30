//! Claude Code sessions running on this Mac, as Claude Code itself lists them
//! in ~/.claude/sessions: one small JSON file per session with its name, its
//! folder, where it runs and whether it is working. Their format is Claude
//! Code's own and not documented, so a file that is not understood is left
//! out rather than guessed at.
//!
//! A session that goes from working to idle has replied: it is marked as
//! waiting for the user until they write to it again or dismiss it, or for
//! half an hour, after which the reply is no longer new; for five minutes at
//! most while another session of the same folder works, as when the user
//! took up one of two that replied there. Unless the user stopped it: to tell,
//! the last entry of its conversation in ~/.claude/projects is looked at for
//! whether it is Claude Code's mark of that, or Claude's end of a turn. Nothing
//! else of the conversation is looked at or kept.

use serde::Deserialize;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Where a session runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    VsCode,
    Terminal,
    Desktop,
    JetBrains,
    /// The Codex app.
    CodexApp,
    /// Something else, by the name its agent gives it.
    Other(String),
}

impl Source {
    fn from_entrypoint(e: &str) -> Source {
        match e {
            "cli" => Source::Terminal,
            e if e.contains("vscode") => Source::VsCode,
            e if e.contains("desktop") => Source::Desktop,
            e if e.contains("jetbrains") => Source::JetBrains,
            e => Source::Other(e.to_string()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Replied, and not looked at since.
    Replied,
    Working,
    Idle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub pid: i32,
    pub name: String,
    pub cwd: String,
    pub source: Source,
    pub state: State,
    /// When the session started working or went idle, in Unix milliseconds.
    pub since: i64,
    /// Idle because the user stopped it, rather than done.
    pub stopped: bool,
}

impl Session {
    /// The last part of its folder.
    pub fn folder(&self) -> &str {
        last_folder(&self.cwd)
    }
}

/// The last part of a folder's path, as the system writes paths.
pub fn last_folder(path: &str) -> &str {
    let apart = |c: char| c == '/' || cfg!(windows) && c == '\\';
    path.trim_end_matches(apart).rsplit(apart).next().unwrap_or(path)
}

/// One of Claude Code's session files, as far as it is used here.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    pid: i32,
    session_id: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    entrypoint: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    status_updated_at: Option<i64>,
    #[serde(default)]
    started_at: Option<i64>,
}

impl Entry {
    fn seen(&self) -> Seen {
        let name = self.name.clone().filter(|n| !n.trim().is_empty());
        Seen {
            id: self.session_id.clone(),
            pid: self.pid,
            name,
            cwd: self.cwd.clone(),
            source: Source::from_entrypoint(self.entrypoint.as_deref().unwrap_or("")),
            busy: self.status.as_deref() == Some("busy"),
            changed: self.status_updated_at,
            started: self.started_at,
            ending: Ending::Finished,
        }
    }
}

/// How a session's last turn ended, as far as is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ending {
    /// Claude or Codex finished it, or nothing says otherwise.
    #[default]
    Finished,
    /// The user stopped it.
    Stopped,
    /// Its conversation does not say yet: it may be written a moment after
    /// the session says it is idle.
    Unsaid,
}

/// A session as one reading finds it, whichever agent it is of.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub id: String,
    /// Its process, or 0 if it has none of its own.
    pub pid: i32,
    /// Its name, if it has one; else it goes by its folder.
    pub name: Option<String>,
    pub cwd: String,
    pub source: Source,
    pub busy: bool,
    /// When it started or stopped working last, and when it started, in Unix milliseconds.
    pub changed: Option<i64>,
    pub started: Option<i64>,
    /// How its last turn ended, where it is not working.
    pub ending: Ending,
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe {
        libc::kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    crate::platform::process_runs(pid)
}

/// Where Claude Code keeps its session files: in CLAUDE_CONFIG_DIR if that is
/// set, else in ~/.claude. Its conversations are beside them, in `projects`.
fn sessions_dir() -> Option<PathBuf> {
    let base = match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => crate::config::home()?.join(".claude"),
    };
    Some(base.join("sessions"))
}

/// Brings the app a session runs in to the front: for an editor, the window
/// with the session's folder; in VS Code on a Mac, the session itself.
pub fn bring_forward(s: &Session) {
    #[cfg(target_os = "macos")]
    if s.source == Source::VsCode && link(&s.id).is_some_and(|l| crate::platform::open_in_window(s.pid, &l)) {
        return;
    }
    let editor = matches!(s.source, Source::VsCode | Source::JetBrains) && !s.cwd.is_empty();
    crate::platform::bring_forward(s.pid, editor.then_some(s.cwd.as_str()));
}

/// The link of Claude Code's extension for VS Code to a session: it shows the
/// tab the session is in, or else opens one for it.
#[cfg(target_os = "macos")]
fn link(id: &str) -> Option<String> {
    let plain = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    plain.then(|| format!("anthropic.claude-code/open?session={id}"))
}

/// How long a reply stays new, in milliseconds.
const NEW_FOR: i64 = 30 * 60 * 1000;
/// How long to wait, at most, for a session's conversation to say how its turn
/// ended once it is idle, before taking it as a reply.
const SETTLE: i64 = 3_000;
/// How long while another session of the same folder works: the user is at
/// work there, and has likely seen it.
const NEW_BESIDE_WORK: i64 = 5 * 60 * 1000;

/// A session's folder, to tell those of the same project.
fn project(cwd: &str) -> &str {
    cwd.trim_end_matches('/')
}

/// What is known of a session from the readings before.
#[derive(Clone, Copy, Debug, Default)]
struct Known {
    /// Whether it was working at the last reading.
    busy: bool,
    /// When its unread reply came, in Unix milliseconds, if it has one.
    unread: Option<i64>,
    /// Whether the user stopped its last turn.
    stopped: bool,
    /// When it was first seen idle without its conversation saying how the turn ended.
    settling: Option<i64>,
}

/// Follows the sessions from one reading of their files to the next.
pub struct Tracker {
    dir: Option<PathBuf>,
    /// Where the conversations are, and each session's, once found.
    projects: Option<PathBuf>,
    conversations: HashMap<String, PathBuf>,
    /// Each file's modification time and what it said, so unchanged files are not read again.
    files: HashMap<PathBuf, (Option<SystemTime>, Option<Entry>)>,
    known: HashMap<String, Known>,
    sessions: Vec<Session>,
    /// A `claude` FleetStrip runs itself, which is not one of the user's sessions.
    own: Option<i32>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self::new()
    }
}

impl Tracker {
    pub fn new() -> Self {
        Self::at(sessions_dir())
    }

    pub(crate) fn at(dir: Option<PathBuf>) -> Self {
        let projects = dir.as_deref().and_then(Path::parent).map(|d| d.join("projects"));
        Self { dir, projects, conversations: HashMap::new(), files: HashMap::new(), known: HashMap::new(), sessions: Vec::new(), own: None }
    }

    /// Leaves out the session of this process: one FleetStrip runs itself.
    pub fn leave_out(&mut self, pid: Option<i32>) {
        self.own = pid;
    }

    /// The sessions now: replies first, newest first; then those working; then the rest.
    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    /// Reads the session files again. Returns the sessions that replied since the last reading.
    pub fn poll(&mut self) -> Vec<Session> {
        let Some(dir) = &self.dir else { return Vec::new() };
        let mut seen = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let path = e.path();
                // Only the session descriptions; the other files there are not ours to read.
                if path.extension().and_then(|x| x.to_str()) != Some("json") {
                    continue;
                }
                let modified = e.metadata().and_then(|m| m.modified()).ok();
                let fresh = !matches!(self.files.get(&path), Some((m, _)) if *m == modified && modified.is_some());
                if fresh {
                    let entry = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Entry>(&b).ok());
                    self.files.insert(path.clone(), (modified, entry));
                }
                seen.push(path);
            }
        }
        self.files.retain(|p, _| seen.contains(p));
        let files = std::mem::take(&mut self.files);
        let mut seen: Vec<Seen> = files
            .values()
            .filter_map(|(_, e)| e.as_ref())
            .filter(|e| e.kind.as_deref().is_none_or(|k| k == "interactive") && Some(e.pid) != self.own && alive(e.pid))
            .map(Entry::seen)
            .collect();
        for e in &mut seen {
            // How the turn ended, for one that just did, and for one first seen idle.
            let ending_wanted = !e.busy && self.known.get(&e.id).is_none_or(|k| k.busy || k.settling.is_some());
            if ending_wanted && let Some(path) = self.conversation(&e.id, &e.cwd) {
                e.ending = how_it_ended(&path);
            }
        }
        self.conversations.retain(|id, _| seen.iter().any(|e| &e.id == id));
        let replied = self.update(now_ms(), seen);
        self.files = files;
        replied
    }

    /// A session's conversation file: in the folder Claude Code names after
    /// the session's, or failing that in any.
    fn conversation(&mut self, id: &str, cwd: &str) -> Option<PathBuf> {
        if let Some(path) = self.conversations.get(id) {
            return Some(path.clone());
        }
        let projects = self.projects.as_ref()?;
        let file = format!("{id}.jsonl");
        let named: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let path = Some(projects.join(named).join(&file)).filter(|p| p.is_file()).or_else(|| {
            std::fs::read_dir(projects).ok()?.flatten().map(|d| d.path().join(&file)).find(|p| p.is_file())
        })?;
        self.conversations.insert(id.to_string(), path.clone());
        Some(path)
    }

    /// Takes the sessions as a reading at `now` found them. Returns those that replied since the last.
    pub(crate) fn update(&mut self, now: i64, seen: Vec<Seen>) -> Vec<Session> {
        let mut replied = Vec::new();
        let mut known = HashMap::new();
        let mut sessions = Vec::new();
        let working: Vec<String> = seen.iter().filter(|e| e.busy).map(|e| project(&e.cwd).to_string()).collect();
        for e in seen {
            let busy = e.busy;
            let new_for = if working.iter().any(|w| w == project(&e.cwd)) { NEW_BESIDE_WORK } else { NEW_FOR };
            let before = self.known.get(&e.id).copied();
            let (unread, stopped, settling) = match before {
                _ if busy => (None, false, None),
                // It was working and now is not: a reply, unless the user stopped it.
                Some(k) if k.busy || k.settling.is_some() => {
                    let since = k.settling.unwrap_or(now);
                    match e.ending {
                        Ending::Stopped => (None, true, None),
                        Ending::Unsaid if now - since < SETTLE => (None, false, Some(since)),
                        _ => (Some(e.changed.unwrap_or(now)), false, None),
                    }
                }
                Some(k) => (k.unread, k.stopped, None),
                // Not seen working: whatever it said before is not new.
                None => (None, e.ending == Ending::Stopped, None),
            };
            let unread = unread.filter(|at| now - at < new_for);
            known.insert(e.id.clone(), Known { busy, unread, stopped, settling });
            let unread = unread.is_some();
            let folder = e.cwd.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
            let was_unread = before.is_some_and(|k| k.unread.is_some());
            let session = Session {
                id: e.id,
                pid: e.pid,
                name: e.name.unwrap_or(folder),
                cwd: e.cwd,
                source: e.source,
                state: if busy {
                    State::Working
                } else if unread {
                    State::Replied
                } else {
                    State::Idle
                },
                since: e.changed.or(e.started).unwrap_or(0),
                stopped,
            };
            if unread && !was_unread {
                replied.push(session.clone());
            }
            sessions.push(session);
        }
        sessions.sort_by(|a, b| {
            a.state.cmp(&b.state).then_with(|| match a.state {
                // Those working longest first; replies and the rest, newest first.
                State::Working => a.since.cmp(&b.since),
                _ => b.since.cmp(&a.since),
            })
        });
        self.known = known;
        self.sessions = sessions;
        replied
    }

    /// The user has seen this session's reply.
    pub fn dismiss(&mut self, id: &str) {
        if let Some(k) = self.known.get_mut(id) {
            k.unread = None;
        }
        for s in &mut self.sessions {
            if s.id == id && s.state == State::Replied {
                s.state = State::Idle;
            }
        }
    }
}

/// Claude Code's own words in the conversation where the user stopped a turn,
/// as "[Request interrupted by user]" or "… for tool use]".
const INTERRUPTED: &str = "[Request interrupted by user";
/// How much of the end of a conversation is looked through, at most, for its last entry.
const LOOK_BACK: [u64; 4] = [64 << 10, 1 << 20, 4 << 20, 16 << 20];

/// What kind of entry of a conversation a line is.
#[derive(Deserialize)]
struct Kind {
    #[serde(rename = "type")]
    kind: Option<String>,
}

/// An entry from the user or Claude, as far as it is looked at.
#[derive(Deserialize)]
struct Said {
    #[serde(rename = "type")]
    kind: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    stop_reason: Option<String>,
    content: Option<Content>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Parts(Vec<Part>),
}

#[derive(Deserialize)]
struct Part {
    text: Option<String>,
}

impl Said {
    /// How the turn ended if this is the conversation's last entry from the user or Claude.
    fn ending(&self) -> Ending {
        let message = self.message.as_ref();
        match self.kind.as_deref().unwrap_or("") {
            "user" => {
                let marked = |t: &str| t.trim_start().starts_with(INTERRUPTED);
                let stopped = match message.and_then(|m| m.content.as_ref()) {
                    Some(Content::Text(t)) => marked(t),
                    Some(Content::Parts(parts)) => parts.iter().any(|p| p.text.as_deref().is_some_and(marked)),
                    None => false,
                };
                // Anything else from the user, as a tool's result: Claude's answer is still to be written.
                if stopped { Ending::Stopped } else { Ending::Unsaid }
            }
            "assistant" => match message.and_then(|m| m.stop_reason.as_deref()) {
                Some(reason) if reason != "tool_use" => Ending::Finished,
                _ => Ending::Unsaid,
            },
            _ => Ending::Unsaid,
        }
    }
}

/// How the last turn of the conversation in `path` ended, from its last entry
/// from the user or Claude: Claude Code's mark that the user stopped it, or
/// Claude's end of a turn. The other entries Claude Code writes between are
/// passed over, and a line still being written is left for the next time.
fn how_it_ended(path: &Path) -> Ending {
    let Ok(mut file) = std::fs::File::open(path) else { return Ending::Finished };
    let Ok(len) = file.metadata().map(|m| m.len()) else { return Ending::Finished };
    // Only lines that may be from the user or Claude are parsed; the others can be large.
    let (user, claude) = (memchr::memmem::Finder::new(br#""type":"user""#), memchr::memmem::Finder::new(br#""type":"assistant""#));
    for back in LOOK_BACK {
        let from = len.saturating_sub(back);
        let mut tail = Vec::new();
        if file.seek(SeekFrom::Start(from)).is_err() || file.read_to_end(&mut tail).is_err() {
            return Ending::Finished;
        }
        let mut lines: Vec<&[u8]> = tail.split(|&b| b == b'\n').collect();
        // The last piece is the end of a line still being written, or nothing;
        // the first, unless the file starts there, the end of a line begun before.
        lines.pop();
        let whole = if from == 0 { &lines[..] } else { lines.get(1..).unwrap_or(&[]) };
        for line in whole.iter().rev() {
            if user.find(line).is_none() && claude.find(line).is_none() {
                continue;
            }
            let kind = serde_json::from_slice::<Kind>(line).ok().and_then(|k| k.kind);
            if matches!(kind.as_deref(), Some("user" | "assistant")) {
                return serde_json::from_slice::<Said>(line).map_or(Ending::Unsaid, |s| s.ending());
            }
        }
        if from == 0 {
            break;
        }
    }
    Ending::Unsaid
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The time of the readings, a little after the entries' own times.
    const NOW: i64 = 10;

    fn entry(id: &str, status: &str, at: i64) -> Entry {
        Entry {
            pid: std::process::id() as i32,
            session_id: id.into(),
            cwd: format!("/Users/me/{id}"),
            name: Some(format!("Session {id}")),
            entrypoint: Some("claude-vscode".into()),
            kind: Some("interactive".into()),
            status: Some(status.into()),
            status_updated_at: Some(at),
            started_at: Some(0),
        }
    }

    #[test]
    fn a_reply_stays_new_five_minutes_at_most_while_its_folder_is_at_work() {
        let minute = 60_000;
        let at = |id: &str, folder: &str, status: &str| Entry { cwd: format!("/Users/me/{folder}/"), ..entry(id, status, 1) }.seen();
        let mut t = Tracker::at(None);
        t.update(NOW, vec![at("a", "app", "busy"), at("b", "app", "busy"), at("c", "site", "busy")]);
        // All three reply.
        t.update(2 * minute, vec![at("a", "app", "idle"), at("b", "app", "idle"), at("c", "site", "idle")]);
        let state = |t: &Tracker, id: &str| t.sessions().iter().find(|s| s.id == id).map(|s| s.state);
        // The user takes up a, three minutes on: b's reply, in the same folder, stays new for now…
        let readings = || vec![at("a", "app", "busy"), at("b", "app", "idle"), at("c", "site", "idle")];
        t.update(3 * minute, readings());
        assert_eq!(state(&t, "b"), Some(State::Replied));
        // …but not five minutes after it came, while a works; c's, in another folder, does.
        t.update(6 * minute, readings());
        assert_eq!((state(&t, "b"), state(&t, "c")), (Some(State::Idle), Some(State::Replied)));
        // Nor once a is done again.
        t.update(7 * minute, vec![at("a", "app", "idle"), at("b", "app", "idle"), at("c", "site", "idle")]);
        assert_eq!(state(&t, "b"), Some(State::Idle));
    }

    #[test]
    fn a_session_that_stops_working_has_replied() {
        let mut t = Tracker::at(None);
        // Idle when first seen: nothing new.
        assert!(t.update(NOW, vec![entry("a", "idle", 1).seen(), entry("b", "busy", 2).seen()]).is_empty());
        assert_eq!(t.sessions()[0].state, State::Working);
        // b finishes: one reply, shown first.
        let replied = t.update(NOW, vec![entry("a", "idle", 1).seen(), entry("b", "idle", 5).seen()]);
        assert_eq!(replied.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["b"]);
        assert_eq!((t.sessions()[0].id.as_str(), t.sessions()[0].state), ("b", State::Replied));
        // Still unread at the next reading, but not a new reply.
        assert!(t.update(NOW, vec![entry("a", "idle", 1).seen(), entry("b", "idle", 5).seen()]).is_empty());
        assert_eq!(t.sessions()[0].state, State::Replied);
        // Writing to it again clears it.
        t.update(NOW, vec![entry("a", "idle", 1).seen(), entry("b", "busy", 9).seen()]);
        assert_eq!(t.sessions()[0].state, State::Working);
    }

    #[test]
    fn a_dismissed_reply_is_read() {
        let mut t = Tracker::at(None);
        t.update(NOW, vec![entry("a", "busy", 1).seen()]);
        t.update(NOW, vec![entry("a", "idle", 2).seen()]);
        t.dismiss("a");
        assert_eq!(t.sessions()[0].state, State::Idle);
        assert!(t.update(NOW, vec![entry("a", "idle", 2).seen()]).is_empty());
        assert_eq!(t.sessions()[0].state, State::Idle);
    }

    #[test]
    fn a_reply_is_new_for_half_an_hour() {
        let mut t = Tracker::at(None);
        let at = 1_000_000;
        t.update(at, vec![entry("a", "busy", at - 60_000).seen()]);
        assert_eq!(t.update(at + 1, vec![entry("a", "idle", at).seen()]).len(), 1);
        assert_eq!(t.update(at + NEW_FOR - 1, vec![entry("a", "idle", at).seen()]).len(), 0);
        assert_eq!(t.sessions()[0].state, State::Replied);
        // Half an hour after it came, it is no longer new.
        t.update(at + NEW_FOR, vec![entry("a", "idle", at).seen()]);
        assert_eq!(t.sessions()[0].state, State::Idle);
        // A reply that came that long ago when first seen is not new at all.
        t.update(at, vec![entry("b", "busy", at - 60_000).seen()]);
        assert!(t.update(at + NEW_FOR + 5, vec![entry("b", "idle", at).seen()]).is_empty());
        assert_eq!(t.sessions()[0].state, State::Idle);
    }

    #[test]
    fn sources_and_folders() {
        assert_eq!(Source::from_entrypoint("cli"), Source::Terminal);
        assert_eq!(Source::from_entrypoint("claude-vscode"), Source::VsCode);
        assert_eq!(Source::from_entrypoint("claude-desktop"), Source::Desktop);
        assert_eq!(Source::from_entrypoint("sdk-py"), Source::Other("sdk-py".into()));
        #[cfg(target_os = "macos")]
        {
            assert_eq!(link("9ecb08a2-e838").as_deref(), Some("anthropic.claude-code/open?session=9ecb08a2-e838"));
            assert_eq!((link(""), link("a&prompt=b")), (None, None));
        }
        let mut t = Tracker::at(None);
        let mut e = entry("x", "idle", 1);
        e.name = None;
        e.cwd = "/Users/me/api-server/".into();
        t.update(NOW, vec![e.seen()]);
        assert_eq!((t.sessions()[0].name.as_str(), t.sessions()[0].folder()), ("api-server", "api-server"));
    }

    #[test]
    fn session_files_are_read_from_their_folder() {
        let base = std::env::temp_dir().join(format!("fleetstrip-claude-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let pid = std::process::id();
        let file = |status: &str| {
            format!(r#"{{"pid":{pid},"sessionId":"s1","cwd":"/tmp/p","kind":"interactive","entrypoint":"cli","name":"n","status":"{status}","statusUpdatedAt":1}}"#)
        };
        std::fs::write(dir.join(format!("{pid}.json")), file("busy")).unwrap();
        std::fs::write(dir.join(format!("{pid}.abc.key")), "not ours").unwrap();
        // A session whose process is gone is left out.
        std::fs::write(dir.join("1.json"), r#"{"pid":999999,"sessionId":"gone","status":"busy"}"#).unwrap();
        let mut t = Tracker::at(Some(dir.clone()));
        t.poll();
        assert_eq!(t.sessions().len(), 1);
        assert_eq!((t.sessions()[0].source.clone(), t.sessions()[0].state), (Source::Terminal, State::Working));
        // The user stops it: its conversation, in the folder named after the session's, says so.
        let talk = base.join("projects/-tmp-p");
        std::fs::create_dir_all(&talk).unwrap();
        std::fs::write(talk.join("s1.jsonl"), format!("{}\n{}\n", user(r#""[Request interrupted by user]""#), other("last-prompt"))).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join(format!("{pid}.json")), file("idle")).unwrap();
        assert!(t.poll().is_empty());
        assert_eq!((t.sessions()[0].state, t.sessions()[0].stopped), (State::Idle, true));
        let _ = std::fs::remove_dir_all(&base);
    }

    fn user(content: &str) -> String {
        format!(r#"{{"parentUuid":"p","type":"user","message":{{"role":"user","content":{content}}},"uuid":"u"}}"#)
    }

    fn claude(stop: &str) -> String {
        format!(r#"{{"type":"assistant","message":{{"role":"assistant","content":[{{"type":"text","text":"Done."}}],"stop_reason":{stop}}}}}"#)
    }

    fn other(kind: &str) -> String {
        format!(r#"{{"type":"{kind}","message":{{"role":"user","content":"[Request interrupted by user]"}}}}"#)
    }

    #[test]
    fn a_conversation_says_how_its_turn_ended() {
        let dir = std::env::temp_dir().join(format!("fleetstrip-claude-talk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ending = |lines: &[String], partial: &str| {
            let path = dir.join("t.jsonl");
            std::fs::write(&path, lines.iter().map(|l| format!("{l}\n")).collect::<String>() + partial).unwrap();
            how_it_ended(&path)
        };
        let finished = claude(r#""end_turn""#);
        // Claude's end of a turn, with Claude Code's own entries after it, which may quote anything.
        assert_eq!(ending(&[user(r#""Hi""#), finished.clone(), other("system"), other("api-request-blob")], ""), Ending::Finished);
        // The user's stop, said as text or among parts, and for a tool's use.
        assert_eq!(ending(&[finished.clone(), user(r#""[Request interrupted by user]""#), other("queue-operation")], ""), Ending::Stopped);
        let parts = r#"[{"type":"text","text":"[Request interrupted by user for tool use]"}]"#;
        assert_eq!(ending(&[user(parts), other("system")], ""), Ending::Stopped);
        // Work still going on, or not yet written: not said.
        assert_eq!(ending(&[claude(r#""tool_use""#)], ""), Ending::Unsaid);
        assert_eq!(ending(&[user(r#"[{"type":"tool_result","content":"ok"}]"#)], ""), Ending::Unsaid);
        assert_eq!(ending(&[claude("null")], ""), Ending::Unsaid);
        // A line still being written is left for later.
        assert_eq!(ending(&[finished.clone()], &user(r#""[Request interrupted by user]""#)), Ending::Finished);
        // Found behind a long run of other entries.
        let many: Vec<String> = std::iter::once(user(r#""[Request interrupted by user]""#)).chain((0..3000).map(|_| other("data-flow-records"))).collect();
        assert_eq!(ending(&many, ""), Ending::Stopped);
        // No file: nothing to wait for.
        assert_eq!(how_it_ended(&dir.join("none.jsonl")), Ending::Finished);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_the_user_stopped_has_not_replied() {
        let mut t = Tracker::at(None);
        let ended = |id: &str, status: &str, at: i64, ending: Ending| Seen { ending, ..entry(id, status, at).seen() };
        t.update(NOW, vec![ended("a", "busy", 1, Ending::Finished)]);
        assert!(t.update(NOW, vec![ended("a", "idle", 2, Ending::Stopped)]).is_empty());
        assert_eq!((t.sessions()[0].state, t.sessions()[0].stopped), (State::Idle, true));
        // It stays so, whatever is read later, until it works again; then a turn it finishes is a reply.
        t.update(NOW, vec![ended("a", "idle", 2, Ending::Finished)]);
        assert!(t.sessions()[0].stopped);
        t.update(NOW, vec![ended("a", "busy", 3, Ending::Finished)]);
        assert!(!t.sessions()[0].stopped);
        assert_eq!(t.update(NOW, vec![ended("a", "idle", 4, Ending::Finished)]).len(), 1);
        assert_eq!((t.sessions()[0].state, t.sessions()[0].stopped), (State::Replied, false));
        // One first seen idle after the user stopped it says so, but is not new either way.
        assert!(t.update(NOW, vec![ended("b", "idle", 1, Ending::Stopped)]).is_empty());
        assert_eq!((t.sessions()[0].state, t.sessions()[0].stopped), (State::Idle, true));
    }

    #[test]
    fn a_turn_whose_end_is_unsaid_waits_a_moment() {
        let at = 1_000_000;
        let ended = |id: &str, status: &str, ending: Ending| Seen { ending, ..entry(id, status, at).seen() };
        let mut t = Tracker::at(None);
        t.update(at, vec![ended("a", "busy", Ending::Finished), ended("b", "busy", Ending::Finished)]);
        // Both go idle before their conversations say how.
        assert!(t.update(at, vec![ended("a", "idle", Ending::Unsaid), ended("b", "idle", Ending::Unsaid)]).is_empty());
        assert!(t.sessions().iter().all(|s| s.state == State::Idle && !s.stopped));
        // a's says the user stopped it; b's says nothing in time, and b has replied.
        let replied = t.update(at + SETTLE, vec![ended("a", "idle", Ending::Stopped), ended("b", "idle", Ending::Unsaid)]);
        assert_eq!(replied.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["b"]);
        let state = |id: &str| t.sessions().iter().find(|s| s.id == id).map(|s| (s.state, s.stopped));
        assert_eq!((state("a"), state("b")), (Some((State::Idle, true)), Some((State::Replied, false))));
    }
}
