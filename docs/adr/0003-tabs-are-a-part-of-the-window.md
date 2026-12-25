# ADR-0003: Tabs are a part of the window

- Status: Accepted
- Date: 2026-12-26

## Context

Several windows can share a slot, and tabs with their titles show which. Something
has to decide which one of them is shown, and something has to draw the tabs above
a window that stretches, tilts and wobbles.

## Decision

- A leaf of the layout tree is a slot with one or more windows. The one that had
  focus last is shown. There is no other record of it, so the window with the
  keyboard can never be a hidden one.
- The tabs belong to the sheet of the window that is shown, between its border and
  its contents, and bend along with it. When another tab is chosen, its body takes
  over the motion of the last one: only what is on the sheet changes.
- Titles are drawn by Pango and Cairo into a texture, when they change.

## Consequences

- Tabs need no simulation, stacking or input rules of their own.
- A slot with tabs cannot be carried as a whole, since it is not one body.
- A tab that has just been dropped or opened does not cover the slot yet, so the
  one before it has to be drawn below until it does.
- aura needs Pango to build and to run. Most desktops have it, because GTK does.

## Alternatives

- **Tabs as a surface of their own above the window.** It would have to be bent and
  carried in step with the window, and would come apart from it in every impact.
- **Marks without titles.** No text to draw, but two terminals look the same.
- **cosmic-text.** Written in Rust and without a library to install, but it looks
  for fonts by itself instead of following the settings of the system.
