# Architecture

## Overview

aura is one process that is a Wayland compositor and a window manager. Its heart
is a strict division of labour: **the shell decides where windows belong, and the
simulation decides where they are.** Whenever something happens, the shell works
out the slot of every window and tells its body to go there. Nothing outside the
simulation animates anything.

```text
 mouse, keyboard ─→ input, grabs ─→ shell ──── slots ───→ physics
                                      ↑                      │
 programs ←──── Wayland ────→ handlers┘            positions, bends
                                                             ↓
 window or screens ←── backend ←── frames ──────────────── render
```

## Components and Ownership

| Module | Owns |
|---|---|
| `physics` | How windows move, and whether they bend and turn: bodies, shock waves, all time stepping |
| `layout` | How a workspace is divided: a tree of splits, the windows in each slot of it, and the places where another one can go ([ADR-0007](adr/0007-tiles-are-divided-like-in-dwindle.md)) |
| `shell` | Which windows exist, on which workspace and screen, their slots, how much of those the border and tabs leave for the contents, focus and stacking order, and what a drag or resize does to them |
| `geom` | Vectors and rectangles |
| `config` | The configuration file. `resources/config.toml` documents it, and a test keeps the two in agreement |
| `rules` | What the configuration says about the windows of certain programs, and which windows that means |
| `state` | `Aura`, which ties everything together, and when things happen |
| `handlers` | What clients ask for, protocol by protocol |
| `input`, `grabs` | From an input device to a client, a key binding or a drag |
| `lock` | Whether the session is hidden, and which client may show it again |
| `capture` | Who wants pictures of the screen, and what they have seen already |
| `bars` | What each bar has been told about the workspaces, and what it asks for |
| `x11` | The display X11 programs connect to, and the program that serves them ([ADR-0002](adr/0002-x11-through-xwayland-satellite.md)) |
| `render` | Pictures: `canvas` flattens a window into one texture, `strip` draws its tabs into another, `frost` blurs what is behind it into a third ([ADR-0006](adr/0006-frost-is-a-picture-of-its-own.md)), `sheet` puts all of them on a bent mesh, and `backdrop` is the picture behind everything |
| `wallpaper` | Which picture each output has behind the windows, and the threads that read it ([ADR-0005](adr/0005-aura-shows-the-wallpaper-itself.md)) |
| `sound` | What an impact sounds like, and the connection to the sound server ([ADR-0004](adr/0004-sounds-are-worked-out-from-the-impact.md)) |
| `backend` | What aura runs on: `winit`, a window of another desktop, or `tty`, the hardware |

## Boundaries

`geom`, `physics`, `layout` and `shell` know nothing about Wayland or drawing.
Windows are plain ids to them, which is what makes them testable without a
compositor. `convert` holds the conversions to Smithay's types.

- Everything on the Wayland side reads the shell, but only `handlers`, `input`,
  `grabs`, `bars` and `state` change it.
- The shell does not know about the lock. Windows open, close and move behind it
  as always. Whatever draws or passes on input has to ask `Aura::lock` first.
- `render` changes nothing but its own caches. It can be called for any output at
  any time.
- `backend` decides when to draw, never what.
- If aura has the screen to itself, it tells D-Bus and systemd where it is before
  anything in `autostart` runs. In a window it leaves them alone, because their
  services belong to the desktop around it.
- The configuration is checked as a whole when it is loaded. A file with a mistake
  is reported and not used at all: aura keeps what it had, or starts with the
  defaults.

Clients are not trusted to behave: they may refuse a size, disappear in the hand,
or never answer. They are trusted with the session, though. As with most
compositors of this kind, any client can use the protocols for reading the
clipboard, typing, recording the screen, switching workspaces, and placing itself
above everything else. That trust ends when the session is locked.

## Important Flows

**A batch of events.** Events only change the state they are about. After each
batch, `Aura::settle` derives what follows from it: where the keyboard and pointer
focus is, whether a new picture is needed, and what is new to bars. On the hardware
backend it also draws the screens that are due.

**A frame.** `Aura::advance` runs the simulation up to the moment the picture will
be visible and tells clients about new sizes. `Aura::scene` then lists what there
is to see from front to back, and Smithay redraws the parts that changed.

**A new window.** When a client asks how large its window should be, `handlers`
works out where it will go, and once it has drawn something, does so again, because
some clients only say who they are in between. The window opens as the focused one
of its workspace, but the user stays where they are. Only a token brings them there.
aura gives one to every command that a key starts, and the program hands it back.

**A drag.** `grabs` passes cursor positions to `shell::drag`. At first the body
is held by the cursor and by its slot. Past the tear distance the slot lets go,
and the layout is worked out as if the window was already where it would land. The
place it came from stays reserved for as long as the cursor is close to where it picked
the window up, so nothing changes for somebody who changes their mind there.

**The swing of a carried window.** A body moves in the plane of the screen, and has a
tilt out of it. A carried window hangs from the hand: the acceleration of the hand and
the air push it to the side, and its weight pulls it level again. A spring takes it to
where these balance. The load stretches and bends it as well. The air does most of the
work, because a mouse reports its position in uneven portions, and the acceleration
that follows from them would shake the window. None of this feeds back into the plane,
so slots, clicks and collisions do not know about it. `Body::seen` puts it into the
positions that are drawn, in perspective, and keeps the held point under the cursor.
Nothing but a hand tilts a window: tiles that make room stay flat, and one that is let
go is level when it lands.

The tilt is also what the light goes by: `sheet.frag` shows a reflection that wanders
across a tilted window, so there is none on one that lies flat.

**What is hidden is not drawn.** An element says which of its pixels are opaque, and
Smithay leaves out whatever is behind them. A window can say so while it moves as well,
as long as it is upright and not bent, which is how hard windows move unless they are in
the hand. The mesh of a shadow has a hole where the window is. That matters most when an
impact shakes all windows at once.

**Frosted glass.** Where a window is not opaque, it shows what is behind it, blurred.
That is a texture which `Director::frost` makes once the scene is complete, from back to
front, and only if something behind the window has changed. The sheet puts it under the
contents, so the window is opaque again to everybody else, and what it hides is left out
as usual. All tiles share one picture of the background, because nothing else is behind
a tile at rest. A window that floats or is carried has its own, with the windows behind
it. Opacity and dimming follow the same value as the colour of the border, and only
concern the contents.

**A wallpaper.** A thread reads the file, brings the picture to the exact size of the
output and hands it over. Until then the last one stays, or the background colour. There
is never more than one thread for an output, and it starts again if somebody wants
something else in the meantime.

**Tabs.** Windows that share a slot all belong there, but only the one that had
focus last is shown. The others wait in the slot, unseen and at rest. When one of
them is chosen it takes over the body of the last one, so that nothing moves
([ADR-0003](adr/0003-tabs-are-a-part-of-the-window.md)). A window that comes from
elsewhere falls onto the one that was shown, which stays in sight until then.

**An impact.** A window that is let go falls: it accelerates along a parabola that
ends exactly in its slot. There it loses its momentum. A soft window keeps a part of
it and loses more at the leading edge, so it squashes and bulges. The lost part
becomes a ring that spreads from the outline of the slot and jolts each point of the
other windows it passes. The shell reports the impact, and `Aura::advance` hands its
speed, size and place to `sound`, unless the screen is locked.

**Fullscreen.** There are two kinds. In pseudo fullscreen a window has the slot it
would have as the only tile, with everything that comes with a slot. In real
fullscreen it covers the screen and is drawn without a frame. The shell also keeps
who wanted it, the user or the program. A program is told that it is fullscreen if it
asked or has the whole screen. If only the user has made its window larger, it keeps
its controls, and does not notice more than a new size.

**A sound.** While a window is in the hand or in the air, a thread keeps a
connection to the sound server open and plays silence, so that the sound card is
awake when something hits. A second after the last of it the thread hangs up. The
rest of aura only leaves orders for it and never waits.

**A new size.** The body of a window changes its size at once and the client
catches up. Until it has, the picture is made of what it drew last.

**Locking.** A client asks for it, and from that moment `Aura::scene` consists of
the surfaces of that client in front of an opaque background, and nobody else gets
input. Menus are closed and everybody who holds on to the pointer or the keyboard
loses it. The client is told that the session is locked once the backend knows that
no screen shows an older frame any more. Only the same client can end this. If it
disappears first, the background changes its colour, and all that aura accepts is
another client that locks the session, which the `lock` action starts.

**A picture for another program.** A program hands over a buffer and is noted down.
The screen comes first: once the next frame is on its way there, the same scene is
drawn into that buffer. So a lock hides as much from the program as from anybody
in front of the screen. A program that only wants changes is served by its own
damage tracker, and waits for as long as that finds none.

## Constraints

- Clicks and keys go by a window's slot, not by where its body is at the moment.
  A window can be used before it has settled.
- A body has 4×4 particles and is drawn as one smooth surface through them, on a
  mesh fine enough for its bend. That is enough for swinging, stretching and
  wobbling, but not for folds. A window that is upright and not bent needs only
  its four corners, even while it moves.
- The simulation takes steps of at most 1/480 s whatever the refresh rate is, so
  it feels the same on every screen. After a stall it loses time instead of
  jumping.
- All screens share one clock, which follows the fastest of them.
- The hardware backend uses a single GPU.

Decisions with lasting consequences are recorded in [adr/](adr/).
