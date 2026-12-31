# ADR-0002: X11 programs through xwayland-satellite

- Status: Accepted
- Date: 2026-12-25

## Context

Some programs still need an X server. Xwayland is one that draws into the windows
of a Wayland compositor, but it expects the compositor to be an X11 window manager
as well. That means a second kind of window with rules of its own for focus,
stacking, position, size and the clipboard, everywhere aura deals with windows.

## Decision

- aura does not speak X11.
  [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite) runs the X
  server and is its window manager. To aura it is an ordinary Wayland client.
- aura claims a display number when it starts, and listens there. The satellite is
  started when the first X11 program connects, and again after it ended.
- If somebody deletes the socket, aura makes a new one with the same number, and the
  next program starts another satellite. The one before cannot be given the new socket,
  so it goes on with the programs that it has.
- The satellite is optional. Without it `$DISPLAY` is not set, so that programs
  which can do both choose Wayland.

## Consequences

- X11 windows are simulated, tiled and thrown like all others, without any code of
  their own.
- X11 costs nothing until it is used, and a crash there cannot take aura down.
- It has to be installed separately, and be version 0.7 or newer.
- What works for X11 programs depends on the satellite, and on the protocols aura
  offers to it.

## Alternatives

- **The X11 window manager that comes with Smithay.** Nothing to install, and full
  control. The price is the second kind of window described above.
- **Leaving the satellite to the user.** Works without a line of code, but then it
  runs all the time, somebody has to pick a free display and set `$DISPLAY`, and
  X11 is gone after a crash.
