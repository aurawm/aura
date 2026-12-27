# ADR-0009: aura listens to its own command

- Status: Accepted
- Date: 2026-12-28

## Context

Scripts and bars want to do what keys can do, and to know what is on the screen. The
Wayland protocols for that cover workspaces and windows for docks, but take a program that
speaks Wayland, and none of them knows the actions of aura.

## Decision

The program `aura` is also the one that asks: `aura do`, `aura state` and `aura watch`. It
connects to a socket in `$XDG_RUNTIME_DIR` that is named after `$WAYLAND_DISPLAY`.

- An action is written as in the configuration, and the running aura reads it. So there is
  one list of actions, and it takes the same way as a key, past the lock as well.
- What there is comes as one JSON document. `watch` sends all of it again whenever it has
  changed, not what the change was.
- aura never waits for a program. One that does not read what it has asked for is cut off.

## Consequences

- Everything that gets a key can be used from scripts on the same day.
- The names in the JSON document are a promise. New ones can come, old ones should stay.
- Whoever can reach the socket can run commands as the user. It is in a directory that
  only the user can enter, but a sandbox that lets a program see all of that directory lets
  it out as well.
- aura is built from 3 more crates: `serde_json`, `itoa` and `zmij`.

## Alternatives

- **The protocol of sway or Hyprland.** Bars would work at once, but both describe things
  that aura does not have, and change without asking us.
- **A Wayland protocol of our own.** No second socket, but nothing could use it without a
  library, and a shell script not at all.
- **D-Bus.** There is not always a session bus, and more than one aura can run on it.
