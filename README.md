# aura

the tiling window manager

## Overview

aura is a tiling Wayland compositor in which windows are physical objects. Grab
one and it clings to its tile, tears free, tilts in depth as you carry it, and slams
into its new place like a pane of hard glass, and the windows around it feel the
impact. Let go while the mouse is still moving and you throw it.

None of these are canned animations. Every window is a small physical simulation,
so what happens follows from how you move it. If you prefer jelly to glass, six
lines in the [configuration](#configuration) make windows stretch, swing from the
cursor, squash and bounce.

The rest of the time aura is a keyboard-driven tiling window manager with ten
workspaces that are each three screens wide and three high, an overview of them,
tabs, floating and fullscreen windows, several monitors, and support for the usual
bars, launchers and input methods. It is for people who like tiling but want moving
a window to feel like something.

[docs/STATUS.md](docs/STATUS.md) says what works, how that was checked, and what
is missing.

## Getting Started

You need [Rust](https://rustup.rs) 1.88 or newer and the libraries libseat,
libinput, libxkbcommon, libgbm, libudev and Pango. On Arch Linux these come with:

```sh
sudo pacman -S --needed base-devel seatd libinput libxkbcommon mesa pango
```

If you have a touchpad, avoid libinput 1.33.0. On Arch Linux, `pacman -Q libinput`
tells you which version you have. A
[bug](https://gitlab.freedesktop.org/libinput/libinput/-/issues/1389) in it can end
the session when a palm or a light finger touches the touchpad, in aura as in other
desktops. Version 1.33.1 fixes it. Until you can update, `tap = false` under
`[input.touchpad]` in the [configuration](#configuration) avoids it, at the cost of
tapping to click.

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
The way out is `super+shift+e`, or ctrl+alt+backspace whatever the configuration says.
Neither works while the screen is locked.

If something goes wrong, the journal of systemd has the log, also when a login screen started
aura. `-b` is for since the computer was started, and `-p warning` for problems only:

```sh
journalctl -b -t aura
```

Without systemd, use `aura 2> aura.log`. `AURA_LOG=aura=debug` has it say more.

A login screen lists aura once it can find both the program and its session file:

```sh
cargo build --release
sudo install -Dm755 target/release/aura /usr/local/bin/aura
sudo install -Dm644 resources/aura.desktop /usr/share/wayland-sessions/aura.desktop
sudo install -Dm644 resources/aura-portals.conf /usr/share/xdg-desktop-portal/aura-portals.conf
```

While a large program is being built or starts, more wants to run than the computer has
processors, and windows move less smoothly. aura goes before other programs if you allow it
to. Do that again whenever you have installed it:

```sh
sudo setcap cap_sys_nice+ep "$(realpath "$(command -v aura)")"
```

### Keys

`mod` is super, or alt while aura runs in a window.

| Keys | |
|---|---|
| `mod` + left drag | grab a window to carry, drop or throw it |
| three fingers on a touchpad | the same, without a key |
| four fingers sideways, or up and down | go to the workspace beside this one, or see all nine screens of it |
| … onto the middle of a window, and wait until it gets darker | share its place, with a tab for each |
| click a tab, or drag it | show it, or pull it out |
| `mod` + right drag | resize, by the closest corner |
| `mod+return`, `mod+d` | open a terminal, a launcher |
| `mod+h` `j` `k` `l` or arrows | focus the window on that side |
| … with `shift` | move the window to that side, out of its tabs if it has any |
| … with `ctrl+shift` | make it a tab of the window on that side |
| `alt+tab` | go to the window you used before; keep alt down to choose from a list, which has live pictures with `previews = true` under `[switcher]` |
| `mod+tab` | show the next tab, with `shift` the previous one |
| `mod+ctrl+h` `j` `k` `l` | move the window's edge, for as long as you hold it |
| `mod+v` | put two tiles above each other instead of side by side, or back |
| `mod+space`, `mod+q` | float, close |
| `mod+p` | keep the window in view on every workspace, or leave it where it is |
| `mod+f` | fill the screen, but keep bars, margin and border |
| `mod+shift+f` | give the window the whole screen |
| `mod+1` to `0` | show one of ten workspaces, with `shift` send the window there |
| `mod+page down`, `page up` | go to the next workspace that has a window, or the previous one |
| `mod+b` | go back to the last workspace |
| `mod+alt` + arrows | take the workspace to the monitor on that side |
| `mod+s` | bring what is in the scratchpad, or put it away; with `shift` put the window there |
| `mod` + scroll, or `mod+ctrl` + arrows | go to another of the nine screens of the workspace |
| `mod+o` | see all nine: click one to go there, drag a window to another |
| `mod+z`, or `mod+ctrl` + mouse wheel | look closer at what is around the cursor, with `shift` or the other way round from further away |
| `print` | copy a picture of the screen, with `shift` of a part, with `mod` of the window |
| `mod+shift+escape`, `mod+shift+p` | lock the screen, switch the screens off until you touch something |
| `mod+u` | go to the window that wants attention |
| `mod+shift+/` | show all keys, as you have configured them |
| `mod+escape` | take the keys back from a program that gets all of them, such as a remote desktop |
| volume, brightness and media keys | what they say, also while the screen is locked |
| `mod+shift+r`, `mod+shift+e` | reload the configuration, quit |

### Configuration

```sh
mkdir -p ~/.config/aura
aura --default-config > ~/.config/aura/config.toml
```

The file explains every option. `[physics]` is about how windows feel. Changes apply as
soon as you save the file, so you can tune it with a window in reach. If there is a
mistake in it, a message at the top of the screen says where, and so does
`aura --check-config`. It can be spread over several files: `include = ["colours.toml"]`.

### From scripts

```sh
aura do workspace 3     # what a key can do; the configuration lists all actions
aura state              # screens, workspaces and windows, as JSON
aura watch              # the same again whenever something changes
```

Title of the focused window, for a bar:

```sh
aura watch | jq --unbuffered -r '.windows[] | select(.is_focused).title'
```

### Good to know

- X11 programs run if
  [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite) 0.7 or
  newer is installed when aura starts: `sudo pacman -S xwayland-satellite`.
- The keys for volume, brightness and players run `wpctl`, `brightnessctl` and
  `playerctl`, if those are installed, and the ones for pictures `grim`, `slurp` and
  `wl-copy`. `[binds]` in the configuration can change that.
- Carrying windows with a touchpad works when aura has the screen to itself, not
  in a window, and so does changing the workspace. `carry-fingers` and
  `workspace-fingers` in the configuration change the number of fingers.
- Other gestures can do everything that a key can do: `"swipe-3-up" = "scratchpad"` or
  `"mod+pinch-2-in" = "close"` under `[binds]`.
- Fingers on a touchscreen work in programs that know about them. Everywhere else, the first
  one is the mouse with its left button held: it drags tabs and what is in the overview,
  and together with `mod` whole windows.
- A pen on a drawing tablet has pressure and tilt in programs that know about them.
  Everywhere else it is the mouse. `[input.tablet]` in the configuration says which monitor
  the tablet stands for; without that, it is the one with the focus.
- Impacts can be heard if PipeWire (with `pipewire-pulse`) or PulseAudio is running.
  `[sound]` in the configuration makes them louder, softer or deeper, and
  `volume = 0` turns them off.
- Programs that go fullscreen, such as a browser with a video, leave bars and the
  margin visible as well. `mod+shift+f` gives them the whole screen, and
  `fullscreen = "real"` under `[layout]` in the configuration always does.
- Tiles are divided as in Hyprland's dwindle layout with `preserve_split`. A new window
  takes half of the focused one, across its longer side: the half on the side of the
  cursor. One that you drop takes half of the tile under the cursor in the same way, and
  goes back to where it was if you let go close to where you picked it up. One that you
  move with a key goes past its neighbour, or takes half of what is next to it there.
  `mod+shift+j` and `k` put a window below or above the one beside it, and `h` and `l` put
  it beside the one above or below it. Press again at the edge of the screen, and it goes
  past what is next to it there, up to the whole width or height.
- Every workspace is three screens wide and three high, and each of these nine screens has
  tiles of its own. You start in the middle. Hold `mod` and scroll with two fingers: the
  workspace follows them and stops at a screen when you let go. Each notch of a mouse
  wheel goes one screen up or down, and with `shift` to the left or right.
- `mod` and a direction goes on to the next of these screens that has a window, once there
  is none left on this one. With `shift`, the window goes on to the next screen when there
  is nothing left to go past.
- In the overview, `mod+o`, the arrow keys choose a screen as well, and `return` or
  `escape` goes there. A window that you carry can also be taken along: scroll while you
  hold it.
- The scratchpad keeps windows out of sight that you want now and then, such as a terminal or
  a music player. They float in front of whatever you are looking at, on any workspace. One
  that you make a tile, or send to a workspace, stays there.
- A window in the scratchpad can have a key of its own, which starts its program if need
  be. This line under `[binds]` does that for a terminal:
  `"mod+t" = "scratchpad notes kitty --class notes"`.
- `"mod+w" = "go-to firefox firefox"` goes to the window of a program instead, wherever it
  is, or starts the program.
- `[mode.resize.binds]` in the configuration is for keys that only count from the action
  `mode resize` until `escape`. And `"mod" = "launcher"` under `[binds]` does something when
  the key is only tapped.
- With several keyboard layouts, `"mod+backslash" = "layout next"` switches between them,
  and `layout-per-window = true` under `[input.keyboard]` keeps one for each window.
- A program that you start in a terminal, such as a video player, can take its place until it
  closes, with a rule: `app-id = "mpv"` and `in-place = true` under `[[rule]]`.
- Pull a tab out of a browser such as Chromium, and it is a window in your hand that you can
  drop or throw. To put it into another window of that browser, hold it over the tabs there.
- Hold something that you drag, such as a file, over a tab for a moment, and that tab comes to
  the front.
- A tile that you hold over the middle of another one for half a second makes that one
  darker: let go now, and both share the place, with a tab for each. If you let go
  earlier, or elsewhere, it is divided. Windows that have tabs already do not make you
  wait.
- A new window opens as a tab if the focused one is a tab. `mod+shift` and a
  direction takes it out again.
- `wallpaper = "~/Pictures/hills.jpg"` under `[theme]` in the configuration puts a
  picture behind the windows. JPEG, PNG and WebP files work, and each screen can have
  its own.
- Windows without the focus are a little transparent and darker, and what is behind them
  is blurred like behind frosted glass. `unfocused-opacity`, `unfocused-dim` and `blur`
  under `[theme]` in the configuration say how much, and `1.0`, `0` and `0` turn it off.
- Bars, launchers, notifications and menus are frosted glass as well where they are
  transparent, so give them a translucent background, such as `rgba(0, 0, 0, 0.3)` in the
  style of waybar or wofi. `frosted-panels = false` leaves what is behind them sharp.
- Programs can have a workspace of their own, float in a corner, stay in view on every
  workspace, or stay opaque without the focus, which is good for videos. See `[[rule]]` in
  the configuration, and the log for how a program calls itself.
- What nobody else should see can be left out of screenshots and shared screens, where it is
  black then. You see it as always. These lines in the configuration do that for a password
  manager:

  ```toml
  [[rule]]
  app-id = "org.keepassxc.KeePassXC"
  private = true
  ```

  Its title can still be read in tabs, in lists and in bars. With
  `panel = "notifications"` in place of `app-id` the same goes for notifications, and there
  is no trace of those in the pictures.
- A thin frame around the screen, or a border in that colour around a window, says that a
  program keeps taking pictures of it, as for a video call. Only you see the frame. `shared`
  under `[theme]` is its colour.
- Everything that a key can do, the other buttons of a mouse and its wheel can do as well:
  `"mouse-back" = "workspace last"` or `"mod+wheel-up" = "workspace next"` under `[binds]`.
- waybar shows the workspaces and switches between them with the module
  `ext/workspaces`, not with the ones for sway or Hyprland. Its configuration needs
  `"ext/workspaces": { "on-click": "activate" }`. Empty workspaces are left out
  unless you add `"ignore-hidden": false`.
- A program that wants attention does not take you away from what you are doing. Its window
  gets a red border, or a red title if it is a tab, and bars can mark its workspace.
  `mod+u` goes there.
- Locking the screen takes a program that does it, such as swaylock:
  `sudo pacman -S swaylock`. If it crashes, the screen turns dark red and stays
  locked, and `mod+shift+escape` starts it again.
- If several such programs are installed, `locker` in the configuration says which
  one to use, for example `locker = "hyprlock"`. If that one ends without locking the
  screen, because of a mistake in its own configuration for example, aura uses another one
  and tells you.
- The cursor is out of the way while you type, until you use the mouse again.
  `hide-while-typing = false` under `[cursor]` leaves it where it is.
- `lock-after` and `screens-off-after` under `[idle]` in the configuration lock the screen
  and switch it off when nobody has touched anything for so many seconds. Programs that
  show a video prevent that. For some, such as Firefox, that takes the file
  `resources/aura-portals.conf` from above. Programs such as swayidle work as well.
- The screen is also locked before the computer goes to sleep, when you close a laptop for
  example, and by `loginctl lock-session`. `lock-before-sleep = false` under `[idle]` turns
  the first one off.
- A lock is only as good as what is behind it. On a text console, start aura with
  `exec aura`, so that no shell is waiting there if aura ever crashes.
- Screenshots are taken with programs like grim. This line under `[binds]` lets you
  select a part of the screen with the mouse and copies it. It needs
  `sudo pacman -S grim slurp wl-clipboard`:
  `"print" = 'spawn grim -g "$(slurp)" - | wl-copy'`
- Sharing the screen in a video call takes
  `sudo pacman -S xdg-desktop-portal-wlr xdg-desktop-portal-gtk`, the file
  `resources/aura-portals.conf` installed as above or copied to
  `~/.config/xdg-desktop-portal/`. When the cursor turns into a cross, click on the
  monitor to share.
- To share a single window instead, the portal needs a program that shows a list, such as
  wofi. Put this into `~/.config/xdg-desktop-portal-wlr/config`, and it lists all monitors
  and windows from the next login on:

  ```ini
  [screencast]
  chooser_type=dmenu
  chooser_cmd=wofi --dmenu --insensitive --prompt=Share
  ```

  Only that window is seen, also while it is on another workspace or behind others.
- Monitors are configured under `[output.NAME]`: their mode, scale and place, and whether
  they stand on their side, with `transform = "90"`. kanshi, wdisplays and wlr-randr work,
  too, if aura has the screen to itself.
- Workspaces can belong to a monitor, with `workspaces = [9, 10]` under `[output.NAME]`. They
  are on that one whenever it is there.
- When you close a laptop that is connected to another monitor, everything on it goes to
  that monitor, and comes back when you open it.
- Programs such as wlsunset and gammastep can make the colours warmer at night, if aura has
  the screen to itself.
- Services started by D-Bus, such as notifications, sharing the screen and the file
  dialogs of sandboxed programs, open on aura if it has the screen to itself. While
  it is a window they stay with the desktop around it. If several desktops run at
  once, they go to the one that was started last.

## Documentation

See [docs/INDEX.md](docs/INDEX.md). Release history is in
[CHANGELOG.md](CHANGELOG.md).

## Project Policies

- [Security](SECURITY.md)
- [Contributing](CONTRIBUTING.md)
- [Support](SUPPORT.md)
