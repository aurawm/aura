# ADR-0008: A workspace is seen through a camera

- Status: Accepted
- Date: 2026-12-27

## Context

A workspace was as large as the screen. It should have room for more, three screens in
each direction, that one scrolls to with the fingers and can see all at once. Two things
were decided by the user: there are ten such workspaces, one for each number key, and
scrolling always ends at a whole screen, so tiles fill it as they always did.

Until then the place of a window was also where it could be seen. Its body, which is
simulated, went wherever its slot was.

## Decision

Each workspace has nine cells, and each cell is tiled for itself. Windows have a place in
their workspace, and a `Camera` turns it into what is on the screen. Scrolling and the
overview only move the camera. The place of a window is counted from the cell that the
workspace shows, so at rest the camera changes nothing, and everything that goes by slots
stays as it was: clicks, menus, the corners that are rounded to whole pixels, and a
fullscreen window that goes to the screen without being drawn.

A window in the hand has no place in a workspace, but one on the screen. The camera
passes behind it.

## Consequences

- A program does not notice scrolling or the overview. It is never told another size.
- Bodies neither tilt nor bend when the view moves, and dragging feels the same.
- Whenever the view goes to another cell, the slots and bodies of the whole workspace are
  moved in one step, and the camera by the same amount the other way.
- What a finger does on the touchpad is multiplied: a touchpad is too small to be followed
  exactly across a whole screen.
- In the overview windows are drawn at about a quarter of their size from the contents they
  have, without a smaller version of them.

## Alternatives

- **Sending every body to the place where it is seen.** Scrolling would then be a move for
  each window: they would lean, arrive on their own, and be resized for the overview.
- **One large area without cells**, which one can stop anywhere in. Tiles would have to be
  divided without a screen that they fill, and half of a window could stay out of sight.
- **Nine workspaces around each other instead of ten that are larger.** That would need no
  camera, but there would be no more room than before.
