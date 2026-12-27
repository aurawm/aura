# ADR-0007: Tiles are divided like in dwindle

- Status: Accepted
- Date: 2026-12-27

## Context

Where a tile landed depended on the closest edge of the tile under the cursor. Its middle
made tabs, a strip along a shared edge moved a whole group, and most of the place it came
from put it back. Every arrangement could be reached, but without a preview, which is off
by default, nobody saw which of these would happen. Keys followed other rules again: they
swapped tiles, and took a whole side at the edge of the screen.

## Decision

aura divides tiles by the rules of Hyprland's dwindle layout with `preserve_split`. There
is one for all of them: a window that comes in takes half of one tile, across its longer
side, and the half is the one at a point. That point is the cursor for windows that open,
are dropped, sent somewhere or stop floating, and right behind the edge it crosses for one
that is moved with a key. `toggle-split` turns a split.

aura goes its own way where dwindle has no answer. Letting go within the tear distance of
where a tile was picked up puts it back. Tabs take in what is dropped on their middle.
A tile without tabs does so only once the cursor has rested there for a moment, and says
so by getting darker, so nobody makes tabs who only wants to divide it.

A key that moves a window turns a split as well, if the window would otherwise divide a
tile in the row it is already in, or in the same column for left and right. By the longer
side alone, two windows side by side on a wide screen stay so, whatever key is pressed.
And at the edge of the screen, the first or last of several windows above each other goes
above or below all that is beside them, one row at a time, until it has the whole width.
Left and right do the same with columns, up to the whole height, unless there is another
screen on that side. In dwindle a window at the edge stays, or loses half of its size.

## Consequences

- Somebody who knows Hyprland knows where a window will land.
- A tile cannot be dropped along a whole side, or on the short side of another one. That
  takes a second move or `toggle-split`.
- Where a window opens depends on where the mouse was left, also for somebody who only
  uses the keyboard.
- Starting tabs with the mouse takes a moment longer than dividing a tile.

## Alternatives

- **The four edges of a tile, as before.** More can be reached with one drop, but only by
  aiming at zones that cannot be seen. Hyprland has something like it, `precise_mouse_move`,
  turned off by default.
- **Splits that follow the shape of their tile**, dwindle without `preserve_split`. A
  window that closes could turn splits somewhere else, and nobody could turn one by hand.
