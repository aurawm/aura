# aura

the tiling window manager

## Overview

aura is a tiling Wayland compositor in which windows are physical objects. Grab
one and it stretches against its tile, tears free, swings from the cursor and
slams into its new place, and the windows around it feel the impact. Let go while
the mouse is still moving and you throw it.

None of these are canned animations. Every window is a small soft-body
simulation, so what happens follows from where you hold it and how you move.

The rest of the time aura is a keyboard-driven tiling window manager with
workspaces, floating and fullscreen windows, several monitors, and support for
the usual bars, launchers and input methods. It is for people who like tiling but
want moving a window to feel like something.

[docs/STATUS.md](docs/STATUS.md) says what works, how that was checked, and what
is missing.

## Getting Started

You need [Rust](https://rustup.rs) 1.88 or newer and the libraries libseat,
libinput, libxkbcommon, libgbm and libudev. On Arch Linux these come with:

```sh
sudo pacman -S --needed base-devel seatd libinput libxkbcommon mesa
```

Try it in a window on your current desktop first:

```sh
cargo run --release
```

Press `alt+return` for a terminal, or a few of them, then hold `alt` and drag one
with the left mouse button.

### As your desktop

```sh
cargo install --locked --path .
```

Switch to a text console, for example with ctrl+alt+F3, log in and run `aura`.
Use the log if something goes wrong: `aura 2> aura.log`. The way out is
`super+shift+e`, or ctrl+alt+backspace whatever the configuration says. Neither
works while the screen is locked.

A login screen lists aura once it can find both the program and its session file:

```sh
cargo build --release
sudo install -Dm755 target/release/aura /usr/local/bin/aura
sudo install -Dm644 resources/aura.desktop /usr/share/wayland-sessions/aura.desktop
```

### Keys

`mod` is super, or alt while aura runs in a window.

| Keys | |
|---|---|
| `mod` + left drag | grab a window to carry, drop or throw it |
| `mod` + right drag | resize |
| `mod+return`, `mod+d` | open a terminal, a launcher |
| `mod+h` `j` `k` `l` or arrows | focus the window on that side |
| … with `shift` | move the window to that side |
| `mod+ctrl+h` `j` `k` `l` | move the window's edge |
| `mod+space`, `mod+f`, `mod+q` | float, fullscreen, close |
| `mod+1` to `9` | show a workspace, with `shift` send the window there |
| `mod+shift+escape` | lock the screen |
| `mod+shift+r`, `mod+shift+e` | reload the configuration, quit |

### Configuration

```sh
mkdir -p ~/.config/aura
aura --default-config > ~/.config/aura/config.toml
```

The file explains every option. `[physics]` is about how windows feel, and
`mod+shift+r` applies changes at once, so you can tune it with a window in reach.

### Good to know

- X11 programs run if
  [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite) 0.7 or
  newer is installed when aura starts: `sudo pacman -S xwayland-satellite`.
- Locking the screen takes a program that does it, such as swaylock:
  `sudo pacman -S swaylock`. If it crashes, the screen turns dark red and stays
  locked, and `mod+shift+escape` starts it again.
- hyprlock crashes in aura unless its configuration says
  `animations { enabled = false }`, because its animations need screenshots. With
  that, set `locker = "hyprlock"` to use it.
- A lock is only as good as what is behind it. On a text console, start aura with
  `exec aura`, so that no shell is waiting there if aura ever crashes.
- Services started by D-Bus, such as the file dialogs of sandboxed programs, only
  find aura after you run
  `dbus-update-activation-environment --systemd WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP`
  inside it. Do not do that while aura is a window on another desktop, whose
  services would then turn to aura.

## Documentation

See [docs/INDEX.md](docs/INDEX.md). Release history is in
[CHANGELOG.md](CHANGELOG.md).

## Project Policies

- [Security](SECURITY.md)
- [Contributing](CONTRIBUTING.md)
- [Support](SUPPORT.md)
