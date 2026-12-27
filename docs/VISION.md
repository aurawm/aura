# Vision

## Purpose

aura is a tiling window manager in which moving a window feels powerful: windows
have weight and momentum, and react to the hand that moves them. They are as hard as
glass unless somebody wants them soft.

## Problem

Tiling window managers are efficient but lifeless. Windows jump from one place to
the next, or slide there on a fixed curve that ignores how they were moved. The
mouse is an afterthought, although dragging is the most direct way to say where
something should go.

## Goals

- Grabbing, carrying, dropping and throwing a window feels like handling a real
  thing, without a noticeable delay or stutter.
- A drag never leaves the layout in doubt: you always see where a window will
  land, and changing your mind costs nothing.
- Tiling is complete enough to work in all day, from the keyboard alone.

## Non-goals

- A desktop environment. Bars, launchers and notifications are other programs. The
  wallpaper is a picture and nothing more.
- Decorative effects that nobody caused, such as animated backgrounds. Frosted glass
  is what windows are made of, not an effect on top: it keeps text readable, and shows
  which window has the focus.

## Principles

- **Motion has a cause.** What moves on screen is simulated from what the user
  did. If something looks wrong, the forces are wrong; it is not patched with an
  animation.
- **Physics never gets in the way.** Windows belong to their slots from the
  moment they are told to move there. Clicks and keys go by that, and no action
  has to wait for a window to settle.
- **Everything can be tuned.** Feel is a matter of taste, so every constant that
  shapes it is in the configuration, with a unit.

## Success Criteria

- Dragging a window over a screen full of others holds the refresh rate of the
  screen on ten-year-old integrated graphics.
- Nothing is drawn and no CPU time is used while nothing moves.
- No sequence of drags, throws and key presses leaves a window without a slot, or
  two in the same one unless they were put there as tabs.
