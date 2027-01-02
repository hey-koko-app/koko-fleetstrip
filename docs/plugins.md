# Plugins

A plugin is a program of its own that shows something over the cards, on the panel
and on the floating window while that shows the same picture. On a Mac it may also roam
the computer's own screen. FleetStrip comes with none.

## Installing one

Put its folder into `plugins`, beside the settings file:

| System | Folder |
|---|---|
| macOS | `~/.config/fleetstrip/plugins/` |
| Linux | `$XDG_CONFIG_HOME/fleetstrip/plugins/` (default `~/.config`) |
| Windows | `%APPDATA%\FleetStrip\plugins\` |

**Open Plugins Folder…** in the settings window's **Plugins** tab opens that folder.
Within a few seconds the plugin is listed there, with its `id`, its version and what it does.
Every plugin starts turned off: its checkbox turns it on. Those turned on are listed
in the settings file, as `plugins = ["my-plugin"]`. To remove a plugin, turn it off
and delete its folder.

One that can be on the computer's own screen has a second checkbox for that, on a Mac, and is
listed as `roaming = ["my-plugin"]` then. It may be on either, or on both.

One that cannot be run is listed too, with the reason: it was made for another version
of FleetStrip, something in its folder is wrong, or it ended by itself again and again.

A plugin runs as you do, and can do what you can: there is no sandbox. Turn on only
plugins you trust.

## Making one

```
plugins/my-plugin/
├── plugin.json
└── my-plugin          the program (my-plugin.exe on Windows)
```

| `plugin.json` | Meaning |
|---|---|
| `id` | The name of its folder. |
| `name`, `description` | A text, or one for each language: `{ "en": "…", "zh-Hans": "…" }`, as in the settings file. |
| `version` | Which version of the plugin it is, a text of its own such as `"1.0"`, shown beside its name; may be left out. |
| `api` | The version of the messages below: `1`. |
| `program` | The program, a file in the folder. `.exe` may be left out. |
| `screen` | `true` if it may be on the computer's own screen too; see below. May be left out. |
| `edged` | `true` if its pictures have a white edge all round, as stickers have, and a dark line inside that. On the computer's own screen the edge is dark grey while the system is dark; on the strip it stays white. May be left out. |
| `hears` | What it wants to hear of: `["replies", "clicks", "others", "drags", "rides"]`, some of them or none; may be left out. |

FleetStrip starts the program in its folder and lets it go by closing its standard
input: it should end then, and is ended after two seconds. One that ends by itself is
started again a few times. What it writes to its standard error goes to FleetStrip's.

Messages are lines of JSON, each with a `type`. Types and fields not known should be
passed over: later versions may add some. All places are in units of the layout, from the
top left corner; the strip is 1920 × 400 of them.

### What a plugin is told, on its standard input

- `{"type":"hello","api":1,"lang":"en","fps":24}`: first of all. `fps` is how many
  pictures a second it does well to move in.
- `{"type":"stage","width":1920,"height":400,"desktop":0,"cards":[…],"texts":[…],"marks":[…],"perches":[…]}`:
  where things are, at first and when that changes. Each of `cards` has the `widget`, as the
  settings file names it, and its `x`, `y`, `width` and `height`. `texts` are where texts are, and
  `marks` where anything is drawn on the cards, texts too, in blocks of about 10 units: each
  `[x, y, width, height]`. `perches` are what there is to sit on between the cards, such as the
  branches of a season's background: `[x, y, x, y]`, their left and right ends. Texts
  and marks that changed on the same cards are told every ten seconds at most.
- `{"type":"others","places":[{"x":420,"y":290,"width":92,"height":91,"first":true}]}`: where the
  pictures of the other plugins stay, so that they need not stand in each other's way: by what each
  said last, every place its pictures will be at for a second or longer, until they left it, and the
  one they end at. Told before the first `stage` if there are any, and whenever that changes; the
  list is empty once the last of them is gone. `first` says that it chose that place before this
  plugin chose the one it ends at itself: if two chose the same, the later one makes way.
- `{"type":"away"}`: nothing it shows is seen, as the screen is locked or a layout is
  edited. The next `stage` ends that.
- `{"type":"replied","claude":1,"codex":0}`: so many Claude Code sessions and Codex
  threads replied just now. Not which ones, nor what. If more than four plugins want to hear of
  replies, four of them are told, picked at random each time, so that not all of them call at once. Of
  a reply less than 20 seconds after another, and of all while nothing is seen, the same four are told.
- `{"type":"clicked","x":300,"y":350,"on":"stand"}`: the mouse was clicked there in the floating
  window, `on` one of its pictures, where there is something of it. If it hears of replies too,
  `unread` says how many of the sessions that replied were not looked at since. A click where nothing
  else answers one comes without `on`. Clicks on a session are not told, nor any
  while the window shows another picture than the panel.

### What a plugin says, on its standard output

- `{"type":"picture","name":"stand","width":92,"x":46,"y":88,"bytes":41230}`, and right after
  the end of that line a PNG of so many bytes: a picture it will show, `width` units wide. `x`, `y` is
  its foot, the point of it that comes to where it is put, from its top left corner. Two or
  three pixels a unit are sharp everywhere.
- `{"type":"play","steps":[{"at":0,"show":[{"picture":"stand","x":300,"y":381}]}, …]}`: what
  to show from now on, in place of what it said before. Each step shows its pictures, one over the
  other, from `at` milliseconds after the message until the next step; the last one stays. A
  picture may be turned round left to right (`"flip":true`), and be higher than it is
  (`"tall":1.02`). It is before all cards but those it is said to be behind, by their places among
  the `cards` last told, from 0 (`"behind":[1]`): so one that is half over the first card and half
  behind the second passes between them. Behind a card it is not seen, or dimly where cards are glass
  on a season, and not at all while another desktop comes in. A step that is `"lazy":true` is not
  worth a picture sent to the panel for its sake, and shows with the next one there is. In one that is
  `"holds":true` it holds on to the side of a card or hangs from it, rather than stand on something.
- `{"type":"open-reply"}`: to bring the session forward that replied last of those `unread`, as a
  click on it in the Claude Code or Codex widget does. Heeded once for each click on one of its
  pictures, within two seconds: a plugin cannot do it by itself, and does not learn which session it is.

So a whole movement is said at once, ahead of time, and nothing while it rests. FleetStrip
sends as many pictures as the panel takes and shows in each what is due then. While something moves,
colour is sent at half resolution, as it is while a video plays: no panel known takes 24 pictures a
second in full.

### On the computer's screen

A plugin turned on for the screen is started for that by itself, also if it runs for the strip
already, and is told and says the same, with the screen as its stage:

- The stage is what the menu bar and the Dock leave free of the main screen, in points, and 14
  units more below that: so what stands 14 units above the lower edge, as on the strip between
  cards, stands at the bottom of the screen.
- The `cards` are the windows of all apps: one of which all is seen as it is, and each stretch of a
  window's upper and lower edge that is seen, as a card 4 units high. Their `widget` is `window`, but
  `claude` or `codex` for an edge of the app's window in which a session replied last, told before `replied`
  is. Of a window of which not all is seen, `sides` has as much as is seen of its upright edges:
  `{"widget":"window","x":300,"y":200,"height":180,"right":true}`, `right` if the window is to the right of it.
  Widgets on the desktop are windows too.
- A window that is moved stays where it was on the stage until it has stayed for a moment. What is on
  it, holds on to it, or is on its way there goes along meanwhile, if it hears of `rides`. One that is on it is
  told `{"type":"moving"}`, and had better stay there until told `{"type":"carried","x":120.0,"y":-8.0}`:
  all it said, also what it shows now, is so far from where it said it, and the next `stage` has the window
  there. A window dragged very fast throws it off: it is told `grabbed`, and then
  `{"type":"dropped","x":500,"y":90,"thrown":true}`.
- What windows show is not known. `marks` is the window in front, if there is room elsewhere, and less of
  it along its lower edge; `texts` is about where the pointer rests: both are better kept clear.
- Clicks are told if they are on one of its pictures, and none beside them.
- One that hears of `drags` can be picked up with the mouse. It is told `{"type":"grabbed","x":300,"y":350}`
  then, with the foot of the first of its pictures there, and that goes with the mouse, whatever the
  plugin says: it says how it looks meanwhile. `{"type":"dropped","x":500,"y":90}` is told once it is let
  go there, and it stays there until the plugin says what it shows next.
- While an app has the whole screen, as while that is locked, it is told `away`.

Its pictures are above all ordinary windows. What is `behind` a card is not seen there. As screens
show more than 24 pictures a second, what moves is also shown on its way from one step to the next.
