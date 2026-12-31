# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Record user-visible behavior changes here; omit internal refactors, chores, and
documentation fixes that users cannot observe. Add new entries under
`Unreleased`, describe the outcome rather than the implementation, and move
entries into a dated version section when a release is tagged. Remove section
headings that have no entries for a release.

## [Unreleased]

### Added

- A tiling Wayland compositor that runs in a window on another desktop or takes
  over the screen when started from a text console.
- Windows have weight and momentum. They tear out of their tile when pulled, slam
  into the place where they are dropped, and stop dead like panes of hard glass.
- A carried window tilts in depth as you move it: its leading edge goes away from you
  and the other one comes closer. The pull also stretches it along the way it moves and
  bends its edges a little. `max-angle`, `stretch` and `bend` under `[physics.swing]`
  say how much, and `frequency` how quickly it answers to your hand.
- A floating window keeps its size when you pick it up. A tile gets smaller, so that you
  can see where it will land.
- A window that tilts reflects the light, like the glass it is made of. `glare` under
  `[theme]` says how strongly, and 0 turns it off.
- Windows are frosted glass: where one can see through them, what is behind is blurred.
  That goes for programs that are transparent by themselves, too. `blur` under `[theme]`
  says how much, and 0 turns it off.
- Windows without the focus are more transparent and darker than the one with it.
  `focused-opacity`, `unfocused-opacity` and `unfocused-dim` under `[theme]` say how
  much. Borders stay opaque, and a window in your hand looks focused on every monitor.
- A new window fades in while it grows to its size, and one that is closed shrinks while
  it fades out.
- Bars, launchers, notifications and menus come and go like that, too: they slide in from
  the edge of the screen they belong to, or grow if they are in the middle. Where they are
  transparent they are frosted glass. `frosted-panels = false` under `[theme]` leaves what
  is behind them sharp.
- Tiles on their way to another place, and whole workspaces, lean a little in depth and
  catch the light. `tiles` under `[physics.swing]` says how much, and 0 keeps them flat.
  They set off gently, and are level again when they get there. `travel` under
  `[physics.tile]` says how fast that is.
- The border of the window with the focus shines on what is around it, and so does that of
  a window that is hit. `glow` under `[theme]` says how strongly, and 0 turns it off.
- When a window gets another size or shows another tab, its old contents turn into the new
  ones instead of being replaced from one frame to the next. Until the program has filled
  the new size, the rest looks like the window does at its right edge, and one can see
  through it as well.
- Windows leave the screen all the way, even if you switch on to the next workspace before
  they are gone.
- A picture behind the windows, with `wallpaper` under `[theme]`, and one of its own for
  each screen. It covers the screen, fits into it, keeps its size or repeats.
- Windows can be soft instead: an example in the configuration makes them stretch,
  swing from the point they are held at, squash when they land, and bounce.
- A landing sends a shock wave through the other windows, which are jolted and
  light up at the border.
- A window that is let go in motion is thrown: a tile lands where it was headed,
  a floating window glides until it comes to rest or hits the edge of the screen.
- Landings and hits on the edge of the screen can be heard: the harder the louder, the larger the window
  the deeper, and from the side where it happens. `volume = 0` under `[sound]` in
  the configuration turns that off.
- Three fingers on a touchpad carry and throw the window under the cursor. The
  number of fingers can be configured.
- Tiles are divided as in Hyprland's dwindle layout with `preserve_split`. A window that
  opens or is dropped takes the half at the cursor of the focused tile, or of the one
  under it, across its longer side. `move` takes a tile past its neighbour or into what
  is next to it. At the edge of the screen it takes a tile past what is beside it, or
  above or below it, up to the whole width or height. Resizing moves only the edge in
  your hand, and `mod+v` puts two tiles above each other or side by side. If windows open,
  close or change places while you pull at an edge, it goes on from where it is by then.
- While a tile is carried the others close the gap and wait until it is dropped. With
  `drop-preview = true` under `[layout]` they make room under the cursor instead, and
  an outline shows where it would land.
- Several windows can share a slot, with a tab for each. A key binding puts them
  together, and so does the mouse: hold a tile over the middle of another one until that
  gets darker, and let go. If there are tabs already, nobody has to wait. Pull at a tab
  to take a window out.
- The tab that a window lands on fades while the window comes down, so nothing gets brighter
  all at once.
- Rules in the configuration for the windows of certain programs: the workspace
  they open on, and whether they float, where, and how large.
- The window under the cursor gets the focus whenever the cursor moves, also after a key,
  a menu, a panel or a new window has taken it away, and when a button that was held in
  another window is let go over it. While a launcher is open, the focus behind it stays
  where it is. `focus-follows-mouse = false` under `[input]` leaves that to clicks and
  keys.
- The cursor goes to the middle of a window that is focused, moved or made a tab with a
  key, or that a program hands the focus to, and to a workspace on another screen, as in
  Hyprland. `cursor-follows-focus = false` under `[input]` leaves it where it is.
- When the focused tile closes or is sent to another workspace, the tile that takes its
  place gets the focus, as in Hyprland. A floating window that closes gives it back to the
  last window that had it.
- An open menu closes when a key moves the focus, when a launcher opens, and when another
  window is clicked, which gets the focus at once.
- The cursor moves along with its monitor when monitors are rearranged, and goes to the
  focused window when its monitor is unplugged.
- Ten workspaces, floating and fullscreen windows, and key bindings to focus,
  move and resize them. An empty workspace opens on the monitor from which you send a
  window there. A floating window always stays within reach, whether you or its program
  change its size or place.
- A scratchpad: `mod+shift+s` puts the focused window away, and `mod+s` brings everything
  from there in front of whatever you are looking at, or puts it away again.
- A key of its own for a window in the scratchpad: `scratchpad <program> <command>` brings
  the window of that program, starts the program if there is none, and puts it away again.
- A tab that you pull out of a browser is a window in your hand at once, which swings,
  lands and can be thrown like any other. Hold it over the tabs of another window of that
  browser to put it there.
- `alt+tab` goes to the window you used before, on any workspace. Keep alt down, and a list
  shows all windows with the icons of their programs, the last used one first. The arrow keys
  and the mouse choose one. With `previews = true` under `[switcher]` there is a live picture
  of each window instead of its icon. The icons are those that GTK programs are set to, or
  those of `icon-theme` under `[theme]`.
- A window can stay in view: it floats and comes along to every workspace and cell that its
  screen shows, with `mod+p` or `sticky = true` in a rule.
- `private = true` in a rule leaves a window, its menus and its dialogs out of all pictures
  that programs take, such as screenshots and shared screens. They are black there.
- A window that floats again gets back the size and place it had when it floated last.
- A dialog opens in front of the window it belongs to, and leaves that one fullscreen if it
  was.
- The focus never goes to a window that a fullscreen one hides. If a program brings up such
  a tile, or you send one there, it ends the fullscreen. A floating window comes to the
  front instead, also of a window that has the whole screen.
- A program that lets you pull at an edge of its window moves that edge. While you resize,
  the cursor shows which way the edges can go.
- The keys that resize, and those that move a floating window, go on for as long as they are
  held, with `repeat-rate` and `repeat-delay` of `[input.keyboard]`.
- The keys for volume, brightness and players work without any setup, also while the screen
  is locked, if `wpctl`, `brightnessctl` and `playerctl` are installed.
- Fullscreen keeps bars, the margin and the border, on `mod+f` and for programs that
  ask for it. `mod+shift+f` gives a window the whole screen, and `fullscreen =
  "real"` under `[layout]` makes that the default. A launcher comes up in front of either.
  Keys do not move or resize a fullscreen window, nor the tiles that it hides.
- Several monitors, which can be plugged in and out. Each one's mode, scale and
  position can be configured, and whether it is turned or mirrored. Programs hear about
  a new scale at once, and bars and launchers close along with their monitor.
- Notifications, screen sharing and other services that D-Bus or systemd start find
  aura without any setup when it has the screen to itself.
- Bars, launchers, wallpapers and notifications through the layer-shell protocol,
  clipboard managers, and input methods such as fcitx5.
- Every workspace is three screens wide and three high. `mod` and scrolling moves around
  in it: it follows two fingers and stops at a screen, and a mouse wheel goes from one to
  the next. So do the new action `look` with `mod+ctrl` and the arrow keys, and `focus`
  and `move` at the edge of a screen.
- An overview shows all nine screens of a workspace, with `mod+o`. Click one to go there, or
  drag a window from one to another. Only the window that is pointed at has a border there.
- Bars such as waybar show the workspaces of each monitor and switch between them.
- Docks, bars and launchers can list the windows, bring one to the front, put it away or
  close it. What they call minimized is in the scratchpad.
- X11 programs, if xwayland-satellite 0.7 or newer is installed. It starts
  together with the first of them.
- Locking the screen with swaylock and similar programs, on `mod+shift+escape`. If
  the program crashes the screen stays locked, and the same keys start it again.
- Screenshots with grim and similar programs, and sharing a monitor in video calls
  through xdg-desktop-portal-wlr. What is behind a locked screen stays hidden.
- A single window can be shared as well, wherever it is. [README.md](README.md) says how to
  choose one.
- Closing a laptop that is connected to another monitor moves its workspaces there, and
  opening it brings them back. Without another monitor its screen goes dark.
- Programs such as kanshi, wdisplays and wlr-randr can arrange the monitors. What they want
  counts until `[output]` in the configuration changes. If the only monitor that they have left
  on is unplugged, the others come back.
- `mod+alt` and an arrow key take a workspace to the monitor on that side.
- Programs such as wlopm can switch single monitors off and on.
- Programs such as wlsunset and gammastep can make the colours warmer at night.
- A window that has the whole screen, on `mod+shift+f`, is shown without being copied first
  if the screen can do that, which leaves more of the GPU to games and videos.
- Remote desktops such as wayvnc can use the mouse, except while the screen is locked.
- Programs in a sandbox, such as those from Flatpak, cannot take pictures of the screen,
  read what others copy, type and click for you, or see and close other windows. They have
  to ask through a portal.
- `loginctl` and programs that ask logind know whether the screen is locked.
- A documented configuration file whose changes apply as soon as it is saved.
  Nothing has to be configured, and the keyboard layout is the one of the system. A
  file with a mistake or a number out of range is not used, and a message at the top of the
  screen says what is wrong and where, until it is put right.
- A message says so if a key or `autostart` runs a program that is not installed. `alert`
  under `[theme]` is the colour around messages.
- The print key copies a picture of the screen, with `shift` of a part that you choose, and
  with `mod` of the focused window, if `grim`, `slurp` and `wl-copy` are installed. Commands
  of your own find the screen and the window in `$AURA_OUTPUT` and `$AURA_WINDOW`.
- Four fingers on a touchpad go to the workspace beside this one, which follows them, or
  open and close the overview. `workspace-fingers` under `[input.touchpad]` changes how many.
- Programs hear of gestures on a touchpad, so one can pinch to zoom in a browser. Swipes with
  as many fingers as carry a window or change the workspace are left out.
- `aura do` does from a terminal or a script what a key can do, `aura state` prints the
  screens, workspaces and windows as JSON, and `aura watch` does so whenever they change.
- aura can lock the screen and switch the screens off when nobody has touched anything for a
  while, with `lock-after` and `screens-off-after` under `[idle]`, unless a program shows a
  video. `mod+shift+p` switches them off at once. swayidle and similar programs work, too.
- The screen is locked before the computer goes to sleep, so that nobody finds an open
  session when they open a closed laptop. The computer waits for that. It takes a program
  that locks the screen, and `lock-before-sleep = false` under `[idle]` turns it off.
  `loginctl lock-session` locks the screen as well.
- Remote desktops, games and virtual machines can ask for all keys, `alt+tab` for example.
  `mod+escape` takes the keys back.
- `mod+shift+/` shows what all the keys do, as they are configured. `about` beside an action
  describes a key in your own words.
- The buttons of a mouse and its wheel can have actions like keys, for example `mouse-back` and
  `mod+wheel-up`.
- Hold something that you drag over a tab, and that comes to the front.
- GTK programs that would draw a title bar only because nobody else does, such as Thunar,
  leave it out.
- If the session ends or somebody stops aura with a signal, it closes everything as it does
  on `mod+shift+e`, and gives the screens back with their usual colours.
- aura goes on when it cannot write its log, for example because the disk is full.
- A program that hangs for a while keeps its windows, also when the mouse moves over them.
- However many windows and programs are open, aura does not run out of files. Programs that
  it starts have the same limit as without it.
- A program that is slow to draw keeps up while its window is resized, because it is only
  told another size once it has drawn the last one.
- `mod+page down` and `mod+page up` go to the next and the previous workspace that has a
  window, and `mod+b` goes back to the last one.
- A window that asks for attention gets a border in the colour of `alert`, its tab a title in
  that colour, and bars and `aura state` hear about it. `mod+u` goes there. The focus stays
  where it is.
- If the program that should lock the screen ends without doing so, another one that is
  installed takes its place, and a message says so. If there is none, the message says that
  the screen is not locked.
- The cursor is hidden while you type, until the mouse is used again.
  `hide-while-typing = false` under `[cursor]` turns that off.
- `opacity` in a rule says how opaque certain windows are, whether they have the focus or not.
- `num-lock = true` under `[input.keyboard]` turns num lock on from the start.
- A dialog that another program opens for a window, such as a portal that asks for a file,
  floats in front of that window.
- Programs hear when exactly their pictures could be seen, which helps video players to keep
  picture and sound together.
- Games can lock the cursor and go by how the mouse moves, and other programs can keep it
  inside their window. Any key that leads to another window frees it.
- aura goes before other programs when the processors are busy, if it is allowed to, so that
  windows move smoothly while something large is being built. `sudo setcap cap_sys_nice+ep` on
  the program allows it. The README says more.
- Touchpads and mice can be set up like in other desktops. New under `[input.touchpad]`: `off`,
  `off-with-mouse`, `scroll-speed`, `scroll`, `tap-buttons`, `tap-and-drag`, `drag-lock`,
  `click`, `left-handed` and `middle-emulation`. Under `[input.mouse]`: `scroll-speed`,
  `scroll-button`, `left-handed` and `middle-emulation`.
- The key for the touchpad that many laptops have switches it off and on, as does
  `toggle-touchpad`.
- `hide-after` under `[cursor]` hides the cursor when the mouse has not been used for so many
  seconds.
- `middle-click-paste = false` under `[input]` keeps the middle button from pasting what is
  marked.
- Swipes and pinches with fingers on a touchpad can do what keys can do, for example
  `"swipe-3-up" = "scratchpad"` or `"mod+pinch-2-in" = "close"` under `[binds]`.
- The buttons of programs that maximize their window work. They do what `mod+f` does. When a
  program asks for that by itself, because it was large the last time, nothing happens.
- Rules can be for bars, launchers and notifications, with `panel` in place of `app-id`.
  `private = true` leaves them out of pictures without a trace, and `frosted` says whether they
  are frosted glass. `aura state` lists what is there under `panels`.
- A frame around the screen, or the border of a window, shows that a program keeps taking
  pictures of it. The pictures do not show the frame. `shared` under `[theme]` is its colour,
  and `aura state` says it with `is_shared`.
- Workspaces can belong to a monitor: `workspaces = [9, 10]` under `[output.NAME]`. They go
  there as soon as it is connected.
- `output` in a rule opens windows on a certain monitor.
- The configuration can be spread over several files with `include`. Saving any of them is
  enough.
- `[environment]` says what programs find in their environment.
- `aura --check-config` says whether there is a mistake in the configuration, and where.
- Touchscreens work. Programs that know about fingers hear of all of them, and elsewhere the
  first one does what the mouse does. `[input.touchscreen]` switches them off, or says which
  monitor they are part of.
- Drawing tablets work. Programs that know about pens hear of pressure, tilt and buttons, and
  elsewhere a pen does what the mouse does. `[input.tablet]` says which monitor it stands
  for, whether circles stay circles, and whether it lies the other way round.
- Recordings and shared screens are as smooth as the screen. Only what has changed is drawn
  into them, and programs hear at once that there is a new picture.
- What changes in the windows can be seen in the overview while it happens. Before, a video
  there stood still until something moved.
- Keyboard layouts can be switched: `layout next`, `layout previous` and `layout 2` are
  actions for keys. The screen shows the name for a moment, also if an xkb option such as
  `grp:alt_shift_toggle` has switched, and `aura state` says it under `keyboard`. They work
  while the screen is locked, for the password. `layout-per-window = true` under
  `[input.keyboard]` has each window remember its own.
- Keys can have modes: what is in `[mode.resize.binds]` counts from `mode resize` until
  `escape` or `mode off`. The screen shows the mode, and `aura state` says it. With
  `once = true` a mode ends after one key.
- A modifier on its own can do something when it is tapped: `"mod" = "launcher"` under
  `[binds]`. Nothing happens if it was held for another key, a click or the wheel.
- Actions can have more to them: `release` does something when the key comes up, `repeat`
  says whether it goes on while the key is held, and `while-locked` lets it happen while the
  screen is locked.
- `go-to firefox` goes to the window of a program that was used last, wherever it is, or to
  its next one, and starts the program if there is none.
- A program that rings the bell is marked like one that asks for attention, a border that has
  the focus already lights up, and a quiet knock can be heard. `bell = false` under
  `[sound]` leaves the knock out.
- A window whose dialog has to be answered first hands the focus on to that dialog, and
  gets it back afterwards.
- `stay-awake` in a rule keeps the screens on and unlocked as long as a certain window can be
  seen, or only while it is fullscreen. That is for programs that do not ask for it
  themselves.
- `in-place = true` in a rule opens a window as a tab in front of the one that it was started
  from, such as a video player in front of its terminal, which is back when it closes. If the
  player was fullscreen by itself, the terminal is as large as before.
- Programs can hand over their pictures ahead of time and say when each is to be seen
  (`fifo-v1` and `commit-timing-v1`), so that games and videos run evenly. Programs that use
  SDL 3 run without the detour through X11 for that reason.
- A magnifier: `mod+z`, or `mod+ctrl` and the mouse wheel, makes everything around the cursor
  larger, also while the screen is locked. With `shift`, or the other way round, it gets
  smaller again. Pictures of the screen and calls do not show it.
- A program can choose the monitor that it is fullscreen on, as presentations and video
  players do. The window goes there, and stays there afterwards. If somebody uses another
  program on that monitor, it is fullscreen where it is instead, unless they have clicked or
  typed in this one just before. A window that they had made large stays large.
- Whoever types into a bar or another panel goes on doing so after a key that has nothing to
  do with windows, such as those for the volume or the keyboard layout.
- Programs go on once per second while the screens are dark or another console is in front,
  instead of waiting until somebody is back.
- Unlocking the screen counts as somebody being there even without a key or the mouse, such as
  with a fingerprint. The screens are on then, and lock again after the usual time.
- OBS and other programs that ask the portal for the screen still find it after somebody has
  logged out and soon in again, also if another desktop was used before.
- The wallpaper can be seen through a translucent window, such as a terminal, also after
  `mod+shift+f` has given it the whole screen. It was black behind it before.
- A private bar or widget stays out of pictures also when a window is in front of it or right
  next to it through which one can see. A blurred trace of it was left in the frosted glass.
- Locking the screen takes a finger or a pen that is touching it away from programs as well, and
  whatever a finger was dragging at that moment is gone from the screen.
- Unplugging a monitor no longer throws out a program that asks for it in the same moment.
- What aura has to say is no longer lost when it has the screen to itself: `journalctl -t aura`
  shows it, also after a crash and when a login screen started it. A log that is written to a
  file has no codes for colours in it any more.
- X11 programs can still be started after something has deleted their socket in `/tmp`, such as
  a script that tidies up. Those that are open stay open. Before, none started until the next
  login, and the log did not say why.
- Java programs show what is in their windows, which stayed empty before.
- `aura state` and `aura watch` no longer count a window that has just closed as one of its
  workspace.
