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
| `physics` | How windows move, and whether they bend and turn: bodies, shock waves, all time stepping, and the way of a view from one place to another |
| `layout` | How a cell of a workspace is divided: a tree of splits, the windows in each slot of it, and the places where another one can go ([ADR-0007](adr/0007-tiles-are-divided-like-in-dwindle.md)) |
| `shell` | Which windows exist, in which cell of which workspace and on which screen, what of a workspace can be seen (`view`, [ADR-0008](adr/0008-a-workspace-is-seen-through-a-camera.md)) and how it follows fingers to the next one (`slide`), which windows stay in view wherever it goes (`sticky`), their slots, how much of those the border and tabs leave for the contents, focus and stacking order, and what a drag or resize does to them |
| `geom` | Vectors and rectangles |
| `config` | The configuration file. `resources/config.toml` documents it, and a test keeps the two in agreement |
| `include` | Which files the configuration consists of, and how they add up to one |
| `binds` | Which mode the keys are in, and what waits until a key comes up or was only tapped |
| `layouts` | Which keyboard layout is in use, and which one each window had |
| `rules` | What the configuration says about the windows and panels of certain programs, and which ones that means |
| `state` | `Aura`, which ties everything together, and when things happen |
| `handlers` | What clients ask for, protocol by protocol |
| `input`, `grabs` | From an input device to a client, a key binding or a drag |
| `watch` | When one of the configuration files has been saved |
| `notices` | What aura itself has to tell the user: a mistake in the configuration, or a program that is missing |
| `lock` | Whether the session is hidden, and which client may show it again |
| `sandbox` | Which programs come from a sandbox, and so may do less |
| `capture` | Who wants pictures of a screen or a window, what they have seen already, and who goes on looking (`audience`) |
| `listing` | The names by which programs can tell windows apart that they want pictures of |
| `gamma` | Which program makes the colours of a screen warmer |
| `mouse` | What programs do with the mouse in place of the user |
| `power` | Which programs switch single screens off and on, or want to know about it |
| `monitors` | What programs that arrange monitors know about them, and what they want instead of the configuration |
| `linger` | How long something dragged has been over a tab that is hidden |
| `ending` | The signals that ask aura to end |
| `tear_off` | Which window belongs to something that is dragged, such as a tab that was pulled out of a browser |
| `gestures` | Who gets to hear of fingers that move together on a touchpad: a binding, a carried window, the workspaces or a program |
| `browse` | What fingers on a touchpad mean that change the workspace or open the overview |
| `signs` | When fingers on a touchpad have gone far enough for what is bound to them |
| `touch` | Which fingers on a touchscreen programs hear of, and which one is the mouse |
| `pen` | The same for the pen of a drawing tablet, and which part of the screen that stands for |
| `dialogs` | Which dialogs have to be answered before the window they belong to goes on |
| `origin` | From which window a program was started |
| `pace` | Pictures that programs hand in ahead of time, and when each may be seen |
| `panels` | Which bars, launchers, notifications and menus there are, and how they come and go |
| `bars`, `docks` | What each bar has been told about the workspaces, or about the windows, and what it asks for |
| `keys` | Which program gets all keys, even those that something is bound to |
| `guide` | What the page with all the keys says |
| `attention` | Which windows want to be looked at, until the user does |
| `switcher` | In which order windows were used, and the choice between them |
| `icons` | Which icon a program has, and the thread that looks for it |
| `idle` | How long nobody has touched anything, what follows from that, and what prevents it |
| `sleep` | What logind says, that it knows whether the screen is locked, and that the computer does not fall asleep before that ([ADR-0010](adr/0010-the-computer-sleeps-behind-the-lock.md)) |
| `remote` | What scripts ask for on the command line, and the socket they do it through ([ADR-0009](adr/0009-aura-listens-to-its-own-command.md)) |
| `leash` | Which program locks the cursor or keeps it inside its window, and when it may |
| `priority` | That aura does not have to queue for a processor, if the system allows that |
| `files` | How many files aura may have open, and that programs it starts have the usual limit |
| `journal` | That what aura says can be read later, once nobody sees the console that it was started from |
| `x11` | The display X11 programs connect to, and the program that serves them ([ADR-0002](adr/0002-x11-through-xwayland-satellite.md)) |
| `render` | Pictures: `canvas` flattens a window or a panel into one texture and keeps the last one while the two cross over, `strip` draws its tabs into another, `frost` blurs what is behind it into a third ([ADR-0006](adr/0006-frost-is-a-picture-of-its-own.md)), `sheet` puts all of them on a bent mesh, `backdrop` is the picture behind everything, `notice` is a message in front of it, and `magnifier` shows a part of it all larger |
| `wallpaper` | Which picture each output has behind the windows, and the threads that read it ([ADR-0005](adr/0005-aura-shows-the-wallpaper-itself.md)) |
| `sound` | What an impact sounds like, and the connection to the sound server ([ADR-0004](adr/0004-sounds-are-worked-out-from-the-impact.md)) |
| `backend` | What aura runs on: `winit`, a window of another desktop, or `tty`, the hardware. `edid` reads what a monitor says about itself, and `devices` tells mice and touchpads what the configuration says |

## Boundaries

`geom`, `physics`, `layout` and `shell` know nothing about Wayland or drawing.
Windows are plain ids to them, which is what makes them testable without a
compositor. `convert` holds the conversions to Smithay's types.

- Everything on the Wayland side reads the shell, but only `handlers`, `input`,
  `grabs`, `browse`, `touch`, `tear_off`, `linger`, `bars`, `docks`, `leash`, `switcher`, `attention` and
  `state` change it.
  What `remote` is asked for goes through `input`, like a key.
- The shell does not know about the lock. Windows open, close and move behind it
  as always. Whatever draws or passes on input has to ask `Aura::lock` first. Bindings
  that may work meanwhile are chosen in `Aura::is_allowed`, and nowhere else.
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
clipboard, typing, clicking, recording the screen, switching workspaces, listing and closing
windows, arranging monitors, and placing itself above everything else. That trust ends when the session is locked,
and those that come from a sandbox do not have it: they never hear of these protocols. Each
new protocol that reaches beyond the windows of its client has to ask `sandbox::is_trusted`.
`sandbox::offer_to_trusted` does so for those that aura implements itself.

## Important Flows

**A batch of events.** Events only change the state they are about. After each
batch, `Aura::settle` derives what follows from it: where the keyboard and pointer
focus is, whether a new picture is needed, and what is new to bars. On the hardware
backend it also draws the screens that are due.

**A frame.** `Aura::advance` runs the simulation up to the moment the picture will
be visible and tells clients about new sizes. `Aura::scene` then lists what there
is to see from front to back, and Smithay redraws the parts that changed. If a single
window covers everything, `backend` tells its program which buffers suit the screen, and
Smithay hands those to the screen as they are. Should the screen refuse one, the window is
copied like any other for as long as it stays there.

Programs draw again when a picture has been shown. What nobody can see is told so once per
second instead, because some programs stop answering when they cannot draw. While a screen is
dark or another session is in front, that is everything on it.

**A new window.** When a client asks how large its window should be, `handlers`
works out where it will go, and once it has drawn something, does so again, because
some clients only say who they are in between. The window opens as the focused one
of its workspace, but the user stays where they are. Only a token brings them there.
aura gives one to every command that a key starts, and the program hands it back. A
program that nobody has used just now gets a token as well, but that only marks a window
as one that wants attention. A window or a panel whose program takes the picture away is
hidden and takes no room, and starts from the beginning when it comes back.

**A drag.** `grabs` passes cursor positions to `shell::drag`. At first the body
is held by the cursor and by its slot. Past the tear distance the slot lets go,
and the layout is worked out as if the window was already where it would land. The
place it came from stays reserved for as long as the cursor is close to where it picked
the window up, so nothing changes for somebody who changes their mind there.

**A tab in the hand.** While a browser drags a tab, Wayland has the mouse, and the drag is
one of data like any other. If the browser attaches a window to it, `tear_off` puts that
into the hand of the shell, and from then on moves both: the browser hears where the cursor
is, so that it can take the tab back into a row of tabs, and the window swings, makes
room and lands like one that was torn out of its tile. The window itself is left out when
aura looks for what is under the cursor. When the button comes up, the browser hears that
the tab was dropped before the shell lets go. A window of the same program under the cursor
only makes room after half a second, because it may be about to take the tab.

**The swing of a carried window.** A body moves in the plane of the screen, and has a
tilt out of it. A carried window hangs from the hand: the acceleration of the hand and
the air push it to the side, and its weight pulls it level again. A spring takes it to
where these balance. The load stretches and bends it as well. The air does most of the
work, because a mouse reports its position in uneven portions, and the acceleration
that follows from them would shake the window. None of this feeds back into the plane,
so slots, clicks and collisions do not know about it. `Body::seen` puts it into the
positions that are drawn, in perspective, and keeps the held point under the cursor.
A window that is let go is level when it lands. On its way to another slot only the air
tilts a window, which does much less and neither stretches nor bends it. What counts is
how fast it goes somewhere: the edge that moves less, so that a window which only gets
another size stays flat.

The tilt is also what the light goes by: `sheet.frag` shows a reflection that wanders
across a tilted window, so there is none on one that lies flat.

**A tile on its way.** A spring pulls it, but not to its slot: it pulls it to a rectangle
that sets off where the tile was and gets to the slot a little sooner than the tile does.
So the pull grows from nothing instead of being strongest at first. All edges go through
the same two filters, which keeps the gaps between tiles as they are. A slot that a hand
moves, by resizing with the mouse, pulls at once and harder, because there it is lag that
one notices (`Pace` in `physics::body`).

**What is hidden is not drawn.** An element says which of its pixels are opaque, and
Smithay leaves out whatever is behind them. A window can say so while it moves as well.
If it is tilted or bent, that goes for the largest upright rectangle that is certain to
be inside of its outline. The mesh of a shadow has a hole where the window is. That
matters most when an impact shakes all windows at once.

**Frosted glass.** Where a window is not opaque, it shows what is behind it, blurred.
That is a texture which `Director::frost` makes once the scene is complete, from back to
front, and only if something behind the window has changed. The sheet puts it under the
contents, so the window is opaque again to everybody else, and what it hides is left out
as usual. All tiles share one picture of the background, because nothing else is behind
a tile at rest. A window that floats or is carried has its own, with the windows behind
it. If it is the only one that moves, that picture covers the whole screen, because it
stays the same then wherever the window goes. If several move, or something behind it
changes all the time, it only covers what it has to. Opacity and dimming follow the same value as the colour of the border, and only
concern the contents.

**Bars, launchers, notifications and menus.** Other programs decide where they belong and
when they are there. `Aura::advance` lists them for every frame and compares that with
the last time. Each has a body in a small world of its own, in which there are no shock
waves and nothing tilts: it is drawn into place from the edge of the screen it is attached to, or
grows. When it is taken away its last picture goes the same way back. They are frosted
glass where they are transparent, but not where there is hardly anything, such as in the
shadow around a menu. What covers the whole screen is left alone, because it may be there
to select a part of it, and so are panels below the windows. Real fullscreen hides the
layer that most launchers are on. While one of them has the keyboard it counts as a part
of the layer above, for the eye as well as for the cursor (`shown_in` in `panels`).

**A wallpaper.** A thread reads the file, brings the picture to the exact size of the
output and hands it over. Until then the last one stays, or the background colour. There
is never more than one thread for an output, and it starts again if somebody wants
something else in the meantime.

**Tabs.** Windows that share a slot all belong there, but only the one that had
focus last is shown. The others wait in the slot, unseen and at rest. When one of
them is chosen it takes over the body of the last one, so that nothing moves
([ADR-0003](adr/0003-tabs-are-a-part-of-the-window.md)), and its contents emerge from
those of the last one. A window that comes from
elsewhere falls onto the one that was shown, which stays in sight until then.

**An impact.** A window that is let go falls: it accelerates along a parabola that
ends exactly in its slot. There it loses its momentum. A soft window keeps a part of
it and loses more at the leading edge, so it squashes and bulges. The lost part
becomes a ring that spreads from the outline of the slot and jolts each point of the
other windows it passes. The shell reports the impact, and `Aura::advance` hands its
speed, size and place to `sound`, unless the screen is locked.

**A private window.** The user sees it, and programs do not. `Director` makes each picture
once and keeps, for every part of it that would show such a window, what programs get
instead: black, in the same shape. `Scene::for_programs` puts those in, and whoever hands out
a picture has to use it. That goes for its menus and small pictures as well, and for frosted
glass in front of it, which is left clear, because its blur would give away the colours.

**What a program wants of the monitors.** `backend::tty::connect` brings the screens in line
with `Aura::output_config`, whoever the wish is from: the configuration, or a program, which
counts as long as `[output]` stays the same. If a monitor does not go along, everything is
put back and the program hears that it failed.

**Fullscreen.** There are two kinds. In pseudo fullscreen a window has the slot it
would have as the only tile, with everything that comes with a slot. In real
fullscreen it covers the screen and is drawn without a frame. If it is opaque, nothing else
is drawn, so that the hardware can show it without a copy. Where one can see through it there
is the wallpaper, as if it was the only tile, or black if nobody but the program has wanted
fullscreen, because `xdg-shell` promises programs that nothing shows behind them then. The
shell also keeps who wanted it, the user or the program. A program is told that it is fullscreen if it
asked or has the whole screen. If only the user has made its window larger, it keeps
its controls, and does not notice more than a new size. What has the focus of a cell can
always be seen: it is the fullscreen window or floats in front of it. `Shell::make_way`
ends the fullscreen for any other window that gets the focus.

**Resizing by hand.** The hand remembers the boundary it holds, and the layout it left
behind when it moved last. If that is not what it finds, somebody else has changed it: a
key, or a program that opened or closed a window. Then it takes hold again where
the window is now, because the boundary may be another one. A window that nobody can see
any more slips out of the hand.

**A sound.** While a window is in the hand or in the air, a thread keeps a
connection to the sound server open and plays silence, so that the sound card is
awake when something hits. A second after the last of it the thread hangs up. The
rest of aura only leaves orders for it and never waits.

**A new size.** The body of a window changes its size at once and the client
catches up. Until it has, the picture is made of what it drew last, and what is missing
looks like the right edge of that does on average. Then the old contents turn into the new
ones, unless somebody is pulling at an edge and wants to see what comes of it. Meanwhile
there is another size for every frame, and a client that needs longer than that only hears
of the next one when it has drawn the last. When the hand lets go, everybody is told the
size that it came to.

**Cells and the camera.** A workspace has 3×3 cells as large as the screen. Each has its own
tree, focus and fullscreen window. Slots and bodies are where they are while the
workspace shows the cell that it looks at, so the other cells are beside the screen. When
it looks at another cell, all of its slots and bodies are moved there at once. What takes
time is the `Camera`: it is that much off at first, so that nothing jumps, and
travels to the new cell like a tile to its slot. Fingers that scroll hold on to the
camera, and the workspace always belongs to the cell that is closest to it. Fingers that
go to another workspace push the camera of this one aside, and that of the next comes in
beside it. Only when they let go does the screen show the other one, or this one again.
In the overview the camera steps back until all nine cells fit, with the same space
around them as between them. For that it shows them a little wider or higher than they
are, by about 2 %. The bodies do not notice any of this: nobody is told another size,
and nothing tilts. Borders keep their place but fade away, and the focused window gets
an outline that is not made smaller with it. A window in the hand is where the hand is
on the screen, and gets a place in a workspace again when it is let go.

**A window that leaves.** If its workspace is not shown any more, it goes on until it is
out of sight, even if the next switch comes before that. Then it waits next to the screen,
on the side it belongs to by now.

**Locking.** A client asks for it, and from that moment `Aura::scene` consists of
the surfaces of that client in front of an opaque background, and nobody else gets
input. Menus are closed and everybody who holds on to the pointer or the keyboard
loses it. The client is told that the session is locked once the backend knows that
no screen shows an older frame any more. Only the same client can end this. If it
disappears first, the background changes its colour, and all that aura accepts is
another client that locks the session, which the `lock` action starts.

A locker is a program like any other, and may fail. `Aura::try_locker` waits until it ends,
and if the screen has not been locked since it was started, and nobody else has locked it
either, starts the next one that is installed.

**A picture for another program.** A program hands over a buffer and is noted down.
The screen comes first: once the next frame is on its way there, the same scene is
drawn into that buffer. So a lock hides as much from the program as from anybody
in front of the screen. A program that only wants changes is served by its own
damage tracker, and waits for as long as that finds none.

Only the parts that have changed since, or that the program says are old in its buffer, are
drawn. If the driver makes others wait for a buffer until it is finished, as Mesa does, the
program hears at once that it is ready, and otherwise once the GPU is done.

## Constraints

- Clicks and keys go by a window's slot, not by where its body is at the moment, and by
  where the camera will be when it is there. A window can be used before it has settled.
- In the overview windows are pictures: programs get no clicks and no keys there, except
  for panels.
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
