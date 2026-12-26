# ADR-0005: aura shows the wallpaper itself

- Status: Accepted
- Date: 2026-12-26

## Context

Wallpapers were a matter for other programs, such as swaybg, which show them through the
layer-shell protocol. That works, but everybody who wants a picture has to find, install
and start one more program, and to set it up a second time for each screen.

## Decision

aura can show a picture behind everything else. A line in the configuration is all it
takes. It reads JPEG, PNG and WebP files with the crate `image`, in a thread, and brings
them to the size of the screen before the GPU sees them.

It stays a picture. Videos, slide shows and transitions are up to other programs, which
still cover it with a surface on the background layer.

## Consequences

- There is a wallpaper without any other program, and reloading the configuration
  changes it.
- It costs the GPU a copy of the pixels that no window hides, and a texture as large as
  one frame. The memory for reading the file goes back to the system, for which aura
  has to tell glibc not to keep large blocks.
- The files are read inside of the compositor. The decoders are written in Rust and
  their memory is limited, and only the user says which file it is.
- aura is built from 17 more crates.

## Alternatives

- **Only swaybg and the like.** No code at all, but one more thing to set up for
  something that nearly everybody wants.
- **Starting swaybg by itself, as with the locker.** The same dependency, only hidden.
- **gdk-pixbuf or glycin.** They know more formats, but aura could not start without
  them, and they bring a good part of GNOME along.
