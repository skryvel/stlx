# stlx

**See what a Steam launch is actually about to do.**

Put one word in front of a game's launch options and stlx shows you the resolved
launch — which Proton, which container, where the prefix is, what the environment
actually contains, and the command Steam really ran — then starts the game.

```
stlx %command%
```

That is the whole installation. One binary, no daemon, no service, no package.
Uninstalling is deleting it.

![The stlx window, showing a Proton launch](docs/img/anonymous.png)

*Generated from a recorded launch, not a desktop: see [Screenshots](#screenshots).
This is the anonymous view, which is why the paths read `<home>` and `<root1>`.*

---

## Why

Configuring a Steam game on Linux means answering questions no tool answers directly:

- Am I setting this for **just this game**, or globally?
- Which Proton is *actually* going to be used?
- Where is the prefix? Where will the logs land?
- What command did Steam really run, and what is the equivalent outside Steam?
- Which Vulkan driver got picked?
- Am I inside the Steam Linux Runtime? Flatpak Steam? Neither?

stlx answers all of them from the launch itself, in a window that opens before the
game does.

---

## How it works

stlx sits *inside* `%command%`, where Steam has already resolved everything, and
reads the launch rather than re-deriving it. The `argv` it receives and the
environment it inherits *are* the answer — no parsing of Steam's configuration, no
guessing which Proton "would" be chosen.

```
steam-launch-wrapper -- reaper SteamLaunch AppId=813780 --
  SteamLinuxRuntime_4/_v2-entry-point --verb=waitforexitandrun --
  proton-cachyos-11.0-20260703/proton waitforexitandrun
  AoE2DE/AoE2DE_s.exe SKIPINTRO
```

That is a real launch, and every fact in the report comes out of it.

### The cardinal rule

**Any failure still starts the game.** A missing file, an unparseable config, a
panic in the engine, no display to open a window on — all of it falls through to
`exec`.

The one exception is you clicking Cancel, which is an instruction rather than a
failure.

---

## Using it

### Look at a launch

```
stlx %command%
```

Opens a window before the game starts: runtime, chain, prefix, storage, Vulkan,
attached controllers, log destinations, commands, and all ~170 environment
variables grouped by **where they came from** — Steam's, your launch options, or
stlx's own settings. There is one filter box over everything.

![Typing in the filter box narrows the whole report](docs/img/filter.gif)

Continue starts the game. Cancel (or `Esc`) does not.

### Or stay beside it

```
stlx --watch %command%
```

Starts the game as a child instead of being replaced by it, and keeps a small
window open beside it: what is running, for how long, and a button to stop it.
There is a **Continue and watch** button in the window too, so it needs no flag.
When the game ends the window says so and offers the report back, which makes
play → adjust → play a loop rather than a trip through Steam.

Watching is off unless asked for, deliberately: `exec` has no failure modes of
its own, since the game *is* the process and its exit status is already the one
Steam reads. When watching, that status is passed on unchanged, and a spawn that
fails falls through to starting the game the ordinary way.

If the launch runs a **launcher service** (`STEAM_COMPAT_LAUNCHER_SERVICE`, which
the Container section offers to set), that window can also run a program *inside*
the game's container — the same namespaces and the same wineserver, which is what
a Windows tool needs to see the game at all.

### Or stay out of the way

```
stlx snap %command%
```

No window. Records a snapshot and starts the game. Then, afterwards:

```
stlx last 813780              # the newest snapshot, as text
stlx last 813780 --gui        # the same window, nothing waiting on it
stlx last 813780 --json       # the whole document
stlx last 813780 --anonymous  # with your home, username and paths replaced
stlx diff 813780              # what changed since last time
```

```
stlx bundle 813780            # its logs and report, scrubbed, in one folder
```

`bundle` collects the logs this launch names — Proton's beside your home
directory, DXVK's next to the executable, whichever others exist — with the
report and the snapshot, scrubbed, in a directory you can hand over whole. It
saves hunting them down one at a time, and again on the next round of the same
issue.

`diff` is the "it worked yesterday" tool — it is a structural diff, so it says
*Proton changed* rather than making you spot it in two walls of text.

Non-Steam games work too — a Lutris or Heroic launch is filed under a stable key
rather than an appid, since `0` is not an identity:

```
stlx games             # everything recorded, and the key to pass to last/diff
```

### In the window

Every value has a menu, on left click or right: copy it, copy the whole line,
open the file or its folder, promote it into your settings, or open the
documentation for whatever it belongs to. The same commands are single
keypresses on the focused row, and `?` lists them.

Right-click a section heading to keep it above the report while you scroll the
rest, or press `B` on a row to keep **that** above it as a button — one press for
the thing you do every time, whichever section it came from. `Tab` moves between
values, and so does a gamepad — see [Away from a desk](#away-from-a-desk).

The prefix section says what built it and what this launch wants, which is the
warning you want before a compat-tool change: differing versions mean Proton
works on the prefix first, and a downgrade means it builds a new one. On request
it will also read the graphics DLLs and say which are DXVK, VKD3D-Proton or
wine's own — the substitution is invisible from the path, since they all live
where wine's would.

### Handing off to another tool

stlx does not reimplement winetricks, protontricks, ProtonUp-Qt, Oversteer or
CoreCtrl. It knows they exist, knows what a launch would hand them, and gets out
of the way. Only what is installed is offered — including Flatpak installs, which
put their application id on `PATH` rather than their name.

Each one says what it does to the launch:

- **open it** — the launch carries on.
- **with the game** — opens when the game starts, closes when the game exits.
  Remembered per game, so a wheel panel is ticked once. Offered only where it
  makes sense: installing components into a prefix a game is using is the
  corruption this tool exists to prevent.
- **instead of the game** — this game will not start. An instruction rather than
  a failure, so the cardinal rule permits it — and the button says so in words.

While a game runs, **Continue and watch** keeps a second window open showing
what it is saying — both streams, stderr in orange, stuck to the bottom. That
output is *teed*, never captured: every line goes straight back out to Steam's
console log as well, because that log is where every existing bug report tells
people to look.

Tools start through `systemd-run --user` where it exists, so they are not
descendants of the launch. Valve's `reaper` makes itself a child subreaper, and
anything left inside its tree keeps Steam showing the game as running.

Your own programs go beside them, from config:

```toml
[[defaults.tools]]
name = "protontricks"
run = "protontricks"

[[games.560130.tools]]
name = "UEVR"
run = "/home/me/uevr/UEVRInjector.exe"
args = ["--attach"]
what = "VR injector"
during = true          # sensible to have open while the game runs
```

A `.exe` runs through **this launch's own wine, against this launch's prefix** —
the same reconstruction the Commands section prints, and the reason a tool like
an injector belongs here rather than in a desktop launcher. Anything else starts
directly; a bare name is looked up on the launch's `PATH`. The program and its
arguments are separate fields, so there are no quoting rules to get wrong and a
path with a space in it just works.

Tool lists **add up** rather than replacing — every other setting is one value
and the game's answer wins, but a game-specific tool silently hiding the ones you
set globally would be a surprise with no upside.

`winecfg` runs through **this launch's own wine**, never the system one: a Proton
prefix is maintained by that Proton's wine, and pointing a different build at it
rewrites the registry to that build's idea of correct.

### Look inside the prefix

```
stlx prefix 813780     # Windows version, .NET, DLL overrides, installed programs
                       # which graphics DLLs are DXVK, VKD3D or wine's own
                       # and what a delete would cost you: saves, AppData, Temp
stlx tools             # every compatibility tool installed, and what each one is
```

---

## Away from a desk

The moments this is most useful are the ones where a keyboard is least reachable:
a headset half on, a wheel in your hands, a Deck on the sofa.

**Hold the launch until something is ready.**

```
stlx --wait-vr %command%              # until an OpenXR runtime is configured
stlx --wait-input Logitech %command%  # until that wheel is plugged in
```

A VR game started before its runtime opens into a session it cannot use, and many
games enumerate controllers once at startup and never notice one plugged in later.
Both are a re-launch you did not need. Every wait is **bounded, visible, skippable
and opt-in**, and expiry starts the game — the cardinal rule holds here too.

Both are also settings, so the window can turn them on for a game or for all of
them. A wait is decided before the window opens, so a change there applies to the
next launch, and it says so.

**Drive the window with a gamepad.** `stlx` reads `/dev/input` directly, so a pad or
a wheel moves between values, opens their menus and runs the commands on them with no
mouse involved. Every button activates; none of them cancels, so a stray press cannot
cost you the launch.

```
stlx controller        # what your gamepad actually sends, if it seems not to
```

The text starts larger than a desktop app's for the same reason, and `-` and `+`
change it. There is a `light` toggle for a room with daylight in it — a switch
rather than following the desktop, because the portal that would answer that is
not readable from here without a D-Bus dependency.

**On a Steam Deck**: the binary's glibc floor covers SteamOS, the default window fits
1280×800, and the whole interface is reachable from the pad. **I have not run it on a
Deck yet** — it is built for one, not proven on one, and reports are welcome.

---

## Changing things

stlx started as an inspector and mostly still is. What it will change, it changes
explicitly, lists in a **Changed by stlx** section, and can undo.

Settings live in `~/.config/stlx/config.toml` — stlx's own file. **Steam's
configuration is never written.** With no config file at all, stlx is a pure
inspector — there is nothing to initialise.

```toml
version = 1

[defaults.env]
MANGOHUD = "1"

[games.813780]
compat_tool = "proton-cachyos-11.0-20260703-slr-x86_64"
wait_for_input = "Logitech"

[games.813780.env]
PROTON_LOG = "1"
```

A gate can also wait for a **kernel module**:

```toml
[games.813780]
wait_for_module = "hid_logitech_new"
```

which is the case waiting for the *device* cannot cover — a Logitech wheel with
its proper driver missing still appears, bound to `hid-generic`, so a gate
watching for the device is satisfied while force feedback is not there. Read
from `/proc/modules`, with `-` folded to `_` the way the kernel does.

Once a gate's condition is met the launch waits a moment longer —
`gate_settle_secs`, three by default. "The active-runtime file is there" and
"the runtime will accept a session" are not the same instant, and a game that
starts into one too early starts without it. Only after a real wait; a launch
that was ready all along does not pause.

Closing the waiting window **cancels the launch**, which is the opposite of the
report window and deliberate: that window exists because something is not
ready, so closing it reads as "stop this" rather than "start into the broken
session anyway". Both other answers are buttons on the window.

Loading a module needs `CAP_SYS_MODULE`, so the button asks for a password —
and the window prints the line that stops it happening again:

```sh
echo hid_logitech_new | sudo tee /etc/modules-load.d/hid_logitech_new.conf
```

A gate can also **start what it is waiting for**. Forgetting to start the VR
runtime is the commonest VR failure there is, so the waiting window offers a
button for each runtime whose systemd user unit is installed — and

```toml
[defaults]
wait_for_vr = true
start_for_gate = ["wivrn.service"]
```

does it without asking, before the wait, and only when the wait would otherwise
happen. Add `stop_after_gate = true` and it is stopped again when the game
ends — **only if stlx started it.** What was already running when the launch
began stays running, because it is a comparison rather than a list: active
before, active after, and only the difference is anyone's to stop. The **unit**, never the binary: WiVRn's own service runs `wivrn-server`
with `AmbientCapabilities=CAP_SYS_NICE` and a page of sandboxing, and starting
the binary directly gets none of it.

Everything here is also editable in the window, and every edit says whether it
applies to **this game** or **every game** — including the gates, which now take
effect for the launch waiting behind the window rather than the next one.

The window's own buttons are three answers to one question, and they stay three:

- **Run** — the game starts and stlx gets out of the way.
- **Run and watch** — the game starts and stlx stays open beside it.
- **Run as Steam would** — the original command and environment, with nothing
  stlx does applied. The one-press answer to "is it my settings or the game".

The watching window closes itself a minute after the game ends, and says so
while it counts — **Steam counts the game as running for as long as stlx is**,
so a window left open is a library entry that reads "Playing". Anything you do
in the window stops the countdown, and it asks for the foreground when the game
ends so it is not forgotten in the first place.

![Two settings, one applying and one set aside](docs/img/settings.png)

A setting can be **set aside** rather than removed: the value stays, nothing is
applied, and a global default underneath applies again. Set aside a value, type a
different one, and the button alternates between the two — which is what testing two
`RUST_LOG` settings actually is. One variable, two states, nothing named or switched
as a set.

### Environment variables, with an explanation

The window offers a short list of variables worth knowing about, each with a plain
sentence saying what it does and when to reach for it, and details behind a click.
Checkboxes for toggles, dropdowns for closed vocabularies, multi-select for things
like `DXVK_HUD`, presets for open ones like `RUST_LOG` and `WINEDEBUG`, and free
text everywhere.

It is a short list rather than a catalog. You can also promote any variable you can
see in the report straight into your settings, which beats typing names into an
empty form.

Where a fact has a variable that would change it, the row that reports the fact
offers it. The overlay section says whether MangoHud's Vulkan layer is installed
and, if it is, will set `MANGOHUD=1` for you — the offer appears only when it
would actually work.

### Sending the sound somewhere else

The audio section lists the outputs the sound server has **right now** — including
virtual ones like `wivrn.sink`, which exists only while WiVRn is running — and each
row offers to set `PULSE_SINK` to it for this game. That is what makes a headset
launch reproducible: start WiVRn, send the game's audio to it, every time, without
touching the system default.

It also reads what WirePlumber remembers. WirePlumber keeps a target *per
application* and applies it before the default, which is why one game keeps coming
out of the speakers while everything else follows the setting you changed. When the
name it remembers is this game's, the row says so and names the file the line is in.
`PULSE_SINK` beats it: a stream that arrives with a target of its own is one
WirePlumber leaves alone.

### Choosing a Proton

Steam's *force a specific compatibility tool* dropdown holds one value. stlx gives
that choice back per game, previews what Steam would otherwise pick, and sorts tools
that want a different runtime than your launch has to the bottom, saying so on each.

It can also hold a **rule instead of a build**:

```toml
[games.813780]
compat_tool = "newest:proton-cachyos"
```

Installing a newer build then changes what runs, without going back into any
dropdown — the half of that job everybody skips. Offered in the picker for every
family you have more than one of, and it says which build it means today.

---

## Sharing a report

The snapshot is built to be pasted into a bug report. Secrets are removed at
capture — matched on key names, never on value shape — so the file on disk is
already safe. `--anonymous` additionally replaces your home directory, username and
library paths at *render* time, so what you paste is scrubbed while what you keep
stays truthful.

The difference, on the same launch — what you see, and what you paste:

| `wrap` on, anonymous off | anonymous on |
| --- | --- |
| ![](docs/img/window.png) | ![](docs/img/anonymous.png) |

If you would rather leave nothing behind at all:

```
stlx snap --no-save %command%
```

Not "write it and delete it" — it is never written.

---

## Storage and state

- **Snapshots**: `~/.local/state/stlx/snapshots/<appid>/`, newest 10 per game.
- **Settings**: `~/.config/stlx/config.toml`.

Snapshots are *derived and disposable*: an older one is ignored rather than
migrated, and stlx says so and files a fresh one next launch.

Config is yours. If a future version cannot parse it, it is **moved aside** rather
than migrated or dropped, loudly, and stlx carries on with defaults.

---

## Installing

Build it (see [BUILD.md](BUILD.md)), put the binary anywhere, and point launch
options at it:

```
/path/to/stlx %command%
```

It needs **glibc 2.28 or newer** — Debian 10, RHEL 8, Ubuntu 18.10, SteamOS and
the Steam Deck all qualify. The window additionally loads your display stack at
runtime (Wayland or X11, and GL), which any machine running Steam already has.

There is also an engine-only build with no window, which links fully statically
against musl and has no dynamic dependencies at all. `snap`, `last`, `diff` and
the text report work; the window is not included, and the feature flag says so at
build time rather than at launch.

---

## Screenshots

Every image here is **generated, from a recorded launch**, and regenerating them
is one command:

```sh
STLX_SCREENSHOTS=docs/img cargo test --lib screenshots   # the stills
tools/demo.sh                                            # the animation
```

The window is rendered headless — no compositor, no window manager — by
`egui_kittest`, from `tests/fixtures/slr-proton`. So the pictures keep up with the
interface, and the paths in them belong to a recorded fixture rather than to
anyone's desktop. The same harness checks the layout in the test suite.

## What this is not

- **Not a fork of SteamTinkerLaunch.** Different goal, no shared code.
- **Not a launcher.** It never decides *whether* to start a game, only reports and
  adjusts how.
- **Not a manager of Steam's configuration.** Building a snapshot reads two of
  Steam's files, each scoped to one field; `stlx tools` and `stlx prefix` read more
  on request. Nothing is ever written back.
- **Not a winetricks or a mod-tool replacement.** Wrapping them may make sense one
  day; absorbing them does not.

## Status

Published as-is, for people comfortable reading a bug report. The engine is tested
against launches recorded from real games — the whole correctness surface is
`(argv, environ, filesystem) -> snapshot`, so the tests need no Steam, no GPU and
no game. There is no support promise, and the interface may change.
