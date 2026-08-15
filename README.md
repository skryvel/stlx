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

The state of the art recommended on wikis and forums is
`bash -c "echo LOOKHERE %command%"` followed by grepping the Steam console log.

SteamTinkerLaunch can *set* most of the underlying variables but never *shows* the
resulting state, and it is effectively stalled — last feature work late 2024, and a
Yad 15 incompatibility that breaks every dialog on current distros has sat unmerged
since 2025. **stlx is not a fork and not a replacement.** The gap it goes after is
observability, which is a different gap.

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
`exec`. A tool that sits in a launch path and can prevent a launch gets uninstalled
the first time it misbehaves, and rightly.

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
rest. `Tab` moves between values, and so does a gamepad — the wait-for-input
case above happens exactly when a mouse is out of reach:

```
stlx controller        # what your gamepad actually sends, if it seems not to
```

### Look inside the prefix

```
stlx prefix 813780     # Windows version, .NET, DLL overrides, installed programs
stlx tools             # every compatibility tool installed, and what each one is
```

---

## Changing things

stlx started as an inspector and mostly still is. What it will change, it changes
explicitly, lists in a **Changed by stlx** section, and can undo.

Settings live in `~/.config/stlx/config.toml` — stlx's own file. **Steam's
configuration is never written.** With no config file at all, stlx is a pure
inspector, which is the point: nothing needs initialising.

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

Everything here is also editable in the window, and every edit says whether it
applies to **this game** or **every game** — which was the first question on the
list above.

### Environment variables, with an explanation

The window offers a short list of variables worth knowing about, each with a plain
sentence saying what it does and when to reach for it, and details behind a click.
Checkboxes for toggles, dropdowns for closed vocabularies, multi-select for things
like `DXVK_HUD`, presets for open ones like `RUST_LOG` and `WINEDEBUG`. Free text is
always available, because those vocabularies belong to other people and our copy can
only ever be a snapshot of theirs.

**It is an offer, not a catalog.** It will never be a browsable tree that implies
completeness. You can also promote any variable you can see in the report straight
into your settings, which beats typing names into an empty form.

Where a fact has a variable that would change it, the row that reports the fact
offers it. The overlay section says whether MangoHud's Vulkan layer is installed
and, if it is, will set `MANGOHUD=1` for you — the offer appears only when it
would actually work.

### Choosing a Proton

Steam's *force a specific compatibility tool* dropdown holds one value. stlx gives
that choice back per game, previews what Steam would otherwise pick, and sorts tools
that want a different runtime than your launch has to the bottom, with the caveat
spelled out rather than hidden.

### Waiting for something first

```
stlx --wait-vr %command%              # hold until an OpenXR runtime is configured
stlx --wait-input Logitech %command%  # hold until that wheel is plugged in
```

Games that start into an unusable VR session, or that enumerate controllers once at
startup and never notice one plugged in later. Every wait is **bounded, visible,
skippable and opt-in**, and expiry starts the game.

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

Snapshots are *derived and disposable*. They are never migrated across versions —
an older one is ignored, not upgraded, because the correct response to a stale
observation is to take another one.

Config is the opposite: it is yours. If a future version cannot parse it, it is
**moved aside** rather than migrated or dropped, loudly, and stlx carries on with
defaults.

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
the text report work; the window does not, and the feature flag makes that
exclusion deliberate rather than a runtime surprise.

---

## Screenshots

Every image here is **generated, from a recorded launch**, and regenerating them
is one command:

```sh
STLX_SCREENSHOTS=docs/img cargo test --lib screenshots   # the stills
tools/demo.sh                                            # the animation
```

The window is rendered headless — no compositor, no window manager — by
`egui_kittest`, from `tests/fixtures/slr-proton`. That matters twice over. The
pictures cannot go stale while the interface changes, because they are made by
the same code the tests run; and nobody's desktop appears in them, because the
paths belong to a fixture that was scrubbed by hand rather than to whoever
happened to take the screenshot. A screenshot of a running window always carries
a real home directory, and no amount of care at capture time fixes that.

The same harness asserts that the window is not blank, which is not a
hypothetical: a layout mistake that left the report empty reached a tagged
release, because the only way to see this window was to look at it.

## What this is not

- **Not a fork of SteamTinkerLaunch.** Different goal, no shared code.
- **Not a launcher.** It never decides *whether* to start a game, only reports and
  adjusts how.
- **Not a manager of Steam's configuration.** Building a snapshot reads exactly two
  of Steam's files, each scoped to one field, because a merged environment cannot
  say who set a variable and an appid is not a game's name. `stlx tools` and `stlx
  prefix` read more, on request, and report what they found. Nothing is ever
  written back.
- **Not a winetricks or a mod-tool replacement.** Those are maintained and useful;
  wrapping them may make sense one day, absorbing them does not.

## Status

Published as-is, for people comfortable reading a bug report. The engine is tested
against launches recorded from real games — the whole correctness surface is
`(argv, environ, filesystem) -> snapshot`, so the tests need no Steam, no GPU and
no game. There is no support promise, and the interface may change.
