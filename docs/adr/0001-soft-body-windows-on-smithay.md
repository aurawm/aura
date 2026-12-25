# ADR-0001: A compositor of its own, with windows as soft bodies

- Status: Accepted
- Date: 2026-12-25

## Context

aura is to be a tiling window manager whose windows react to being grabbed and
moved like physical objects. That needs three things at once: control over every
pixel of a window in every frame, input before any program sees it, and a layout
that changes while a window is being carried.

A window manager for X11 has none of the first and depends on a separate
compositor for it. A plugin for an existing Wayland compositor has some of
everything, within the limits of someone else's layout, animations and plugin
interface.

## Decision

- aura is a Wayland compositor written in Rust on top of
  [Smithay](https://github.com/Smithay/smithay), which provides the protocols and
  access to the hardware but no opinion on what a window is.
- Each window is a soft body of 4×4 particles held together by shape matching.
  Rotation, swing, stretch and wobble all come out of that one rule.
- Tiling only hands out slots, and a slot is a force acting on the body. A window
  that is let go is not pulled in by a spring but falls into its slot, because a
  spring brakes on arrival and could never slam.
- The simulation, the layout and the window model are free of Wayland, so they are
  covered by ordinary unit tests.

## Consequences

- Everything a desktop needs has to be built or integrated here, from
  multi-monitor support to input methods. What is missing is listed in
  [STATUS.md](../STATUS.md).
- There is no animation system. New effects have to be expressed as forces, which
  keeps motion consistent but can take some tuning.
- A window is drawn to a texture first and then onto a mesh, one copy more than
  other compositors make. A fullscreen window that lies still skips it.
- The interfaces of Smithay change between releases, so updates take work.
- Smithay and aura are both under the MIT licence.

## Alternatives

- **A plugin for Hyprland.** Fastest to something visible, but plugins have to be
  rebuilt for every release, and the layout and animations they build on have
  other goals.
- **wlroots in C, or its Rust bindings.** Just as capable. The bindings were
  given up years ago, and C offers less help with the shared ownership a
  compositor is full of.
- **Springs on position, size and angle.** Simple and common, but a window stays a
  rigid rectangle. It cannot stretch from the point it is held at, or squash.
- **A cloth of many particles and springs.** Can fold and tangle, needs many more
  steps to look stiff, and its feel is hard to tune.
