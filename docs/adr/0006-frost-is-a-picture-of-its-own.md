# ADR-0006: What is behind frosted glass is a picture of its own

- Status: Accepted
- Date: 2026-12-27

## Context

Windows can be transparent, because a program draws them that way or because they do not
have the focus. Text on top of a sharp picture is hard to read, so what is behind such a
window has to be blurred. `VISION.md` used to rule out blur as decoration that nobody
caused. It does not any more, but its other limits still hold: a drag keeps up with the
screen on ten-year-old integrated graphics, and nothing is drawn while nothing moves.

Usually a compositor blurs what it has drawn so far when it gets to such a window. aura
only draws the parts of the screen that have changed, and a blur needs the px around
them as well, in a buffer that may be several frames old.

## Decision

Everything behind a window is drawn into a texture before the frame begins, made
smaller, blurred with a bell curve, and kept. The shader of the window puts it under the
contents. Smithay's damage tracking says whether it has to be made again, and which part
of the window that concerns.

- Tiles share one picture for each output, of the background alone.
- Floating and carried windows have their own, of all that is behind them.
- A window that fills the screen in pseudo fullscreen counts as a tile.

## Consequences

- A window with frost is opaque to the rest of aura, so that whatever it hides is left
  out. This makes up for a part of the cost.
- Screenshots, shared screens and several monitors need nothing special.
- What is behind a floating window is drawn twice when it changes, once for the blur.
- While tiles pass over each other they show the background, not the other tile.
- Only windows have frost. Bars, launchers and menus do not say which of their
  transparent parts are glass and which are only the space around a shadow.

## Alternatives

- **Blurring what is on the screen.** Nothing is drawn twice, but the area that has to
  be drawn again would have to grow in all of Smithay's bookkeeping, for each backend.
- **The background for all windows.** Costs nothing in motion, but a floating window
  would show the wallpaper where everybody can see that there is another window.
