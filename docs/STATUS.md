# Project Status

Last reviewed: 2026-12-29

## Current State

aura 0.1.0 is a working compositor. It tiles, floats, carries and throws windows,
runs in a window of another desktop or directly on the screen, and ordinary
Wayland and X11 programs work in it. It is brand new: scripts have used it far more
than people, and there is no release.

## Verified

- **Simulation, layout and window model** by unit tests (`cargo test`). One of them
  performs thousands of random actions on several screens and checks after each
  that every window is in exactly one place.
- **Dividing tiles like Hyprland.** A script used Hyprland 0.57.2 at random: it opened,
  moved, dragged, resized, floated and closed windows, turned splits and sent windows to
  another workspace, some 1,000 steps with gaps of 0, 8 and 10 px. The window model of
  aura did the same, and every window was in the same place, within 5 px because the two
  share out gaps differently. There were two exceptions. A window that is moved with a key
  to exactly between two others goes to the upper or left one, and in Hyprland to the
  older one. And with gaps Hyprland does not resize a window by the half that faces the
  edge of the screen, while aura moves the opposite edge, as both do without gaps. Since
  then aura also goes its own way when a key moves a window that is at the edge of the
  screen already, or would stay in its row or column: it goes past what is next to it. A
  unit test does that to all four sides in every layout of up to five windows, until the
  window has the whole width or height, and a script pressed the keys with two and with
  three windows in a headless sway.
- **Handling windows.** Scripts moved a virtual pointer and pressed keys in a
  headless sway, and the resulting pictures were looked at: tearing a tile out,
  swinging, making room, landing, throwing, bouncing off edges, resizing, floating,
  fullscreen, workspaces, and a program that dies while its window is carried.
- **Hard and soft windows.** A window was carried by its corner, dropped and thrown at
  the edge of the screen, as hard as it is by default and with the example for soft
  windows. The hard one stayed upright in every picture, tilted in depth and bent its
  edges as it should for the way it was moved, was flat when it landed, and stopped
  there. Most other checks on this page were made while windows were still soft by
  default.
- **Fullscreen**, both kinds, next to waybar. A test program wrote down its sizes and
  what it was told. Firefox kept its toolbar when a key made it larger, hid it when it
  went fullscreen by itself, and went back to the size it had before. A GTK dialog opened
  over a window with either kind, which kept its size and had the focus again afterwards.
  A program that activated its window with a token could be seen, and got the keys.
- **Resizing and held keys.** A test program named edges and corners, and only those
  moved; pictures show the cursor for them. Keys that resize and that move a floating window
  went on while they were held and stopped when they came up. For the volume, brightness and
  media keys stand-ins wrote down which commands ran, also while the screen was locked. In
  the virtual machine a key that was held while the console switched did not go on, neither
  there nor after coming back.
- **Carrying with a touchpad**, in the virtual machine with a copy of an Elantech
  touchpad that a script moved its fingers on. Windows were carried, thrown and
  pulled out of fullscreen, also when the fingers left one after the other. No
  window stayed in the hand when a finger was lifted early, the console switched,
  the screen locked, the touchpad unplugged or the window closed meanwhile.
- **Tabs.** Windows were put together, taken apart and put in another order with the
  mouse, the keyboard and the copy of a touchpad, across two monitors, and at a
  scale of 1.5. Test programs wrote down what they were told: each had the right
  size also while hidden, and clicks and keys only reached the one that was shown.
  Menus of Firefox opened in the right place, and tabs went fullscreen, closed
  while one was pulled out, and came back with a monitor that was unplugged. A tile
  held over the middle of another one made that darker and became a tab, and one that
  was dropped at once divided it.
- **Wallpapers**, in a window and in the virtual machine, at a scale of 1, 1.5 and 2:
  JPEG, PNG and WebP files, all four modes, one of its own for a screen, one that can
  be seen through, changed by reloading, and after the window of aura got another
  size. A JPEG of 6048×3725 pixels is there after about half a second. A file that is
  missing leaves the plain colour and a warning.
- **What is left out of a frame.** Some 450 frames of windows that were carried, thrown,
  shuffled, opened and closed were drawn a second time without leaving out what is
  hidden. No colour was off by more than 1 of 255, and that in 8 pixels at most.
- **Frosted glass**, unfocused windows and opacity: tiles, floating windows on top of each
  other, one in the hand, tabs and both kinds of fullscreen, at a scale of 1 and 1.5, and
  in the virtual machine across two monitors. In some 2,300 frames nothing differed
  between drawing only what had changed and drawing all of it, also while a terminal and
  the background behind the glass kept changing. What is left out because it is hidden
  made a difference of 2 of 255 at most, as before. With all of it turned off the
  pictures are the same as before there was any, and reloading changes every option.
- **Panels, leaning and crossing over.** waybar, wofi, menus, terminals and a program that
  draws all the time came, went, moved and changed workspaces, at a scale of 1 and 1.5.
  In some 2,000 frames nothing differed between drawing only what had changed and drawing
  all of it, and in 1,700 what is left out because it is hidden, now also behind tilted
  windows, made a difference of 2 of 255 at most. Pictures of each frame were looked at:
  a launcher that opens, workspaces that change once and twice in a row, a window that
  closes, tiles that get another size, tabs, and a menu that closes. Notifications of
  dunst slid in and faded out, and slurp was left alone. In the virtual machine windows
  were carried across two monitors, one of which was unplugged, but no panels were tried.
  Later a test program had panels on both: the one on the lost monitor was told to close,
  and so was one that a program wanted to open there afterwards. wofi and rofi came up in
  front of a window with the whole screen, and showed what was typed.
- **Monitors of different scale**, in the virtual machine: a test program was told the new
  scale when its window was carried from one to the other, and it and a panel when the
  configuration was reloaded with another one.
- **Windows that have not filled their new size**, with terminals one can see through, a
  bright one, and a program that keeps its size and changes its colour. Splitting, moving,
  opening and dropping were filmed, and what was missing had the colour of the window. In
  some 1,400 frames nothing differed between drawing only what had changed and drawing all
  of it, at a scale of 1 and 1.5.
- **Rules for windows.** A test program wrote down what it was told, for each thing
  a rule can say: its first size was the right one already, and a window that opened
  elsewhere changed neither the focus nor a pixel. Among real programs, kitty,
  Firefox and a GTK program were taken to their workspace, and took the user along
  when they had been started with a key, or kitty from wofi, but not from
  `autostart`. A dialog opened with its window, and the small video window of
  Firefox in a corner. On two monitors in the virtual machine windows opened on the
  other one, at its scale. Rules work for X11 programs, too, by their class.
- **Sounds**, by recording a virtual sound card of PipeWire 1.6.12. Landings and
  bounces were heard within about 30 ms of the moment aura works them out for, from
  the right side, and no louder than the usual sounds of a desktop. Nothing was
  heard with the volume at 0 or from behind a lock. A sound server that was
  missing, frozen or killed held nothing up, and was used again once it was back.
  When nothing is carried aura is not connected to it.
- **Programs.** kitty, Firefox with its menus and drop-down lists and with text
  dragged out of it, a GTK dialog, waybar, wofi, swaybg, wl-clipboard, and Japanese
  input with fcitx5 and mozc. fcitx5 switches that on and off for each window by itself,
  because aura lists the windows, unless its own `ShareInputState` is `All`.
- **Workspaces in bars** with waybar 0.16.0 and quickshell 0.3.2, by clicking and,
  in waybar, by scrolling. On two monitors in the virtual machine each bar showed
  its own workspaces, also after one monitor was unplugged and came back. A script
  followed every message and found none that contradicted another, and requests
  that break the rules did no harm. Bars do not slow down a drag.
- **X11 programs** with xwayland-satellite 0.8.3, in a window and in the virtual
  machine. A terminal was started from the launcher, typed into, carried and
  thrown; Firefox opened its menus and went fullscreen; a dialog floated; text was
  copied in both directions; and at a scale of 1.5 everything stayed sharp. If the
  satellite crashes, the next program gets a new one. So it does, in a window, after the socket
  in `/tmp` was deleted, also many times in a row and together with its directory and the lock,
  while the windows of before stayed. A number that somebody else had taken meanwhile was left
  to them. Java programs, jconsole and one of our own with Swing, filled their tile, opened a
  menu and heard keys and clicks.
- **Many real programs**, in a window without a GPU: 27, from terminals, browsers, file
  managers and media players to LibreOffice, GIMP, Krita, VS Code and Thunderbird, opened, had a
  picture, floated, had the whole screen, went to another workspace and back, and closed. About
  500 random movements of the mouse, keys and windows that opened or died meanwhile left no tile
  on top of another one. Neither did programs that were frozen, or killed in the hand, 30 windows
  at once, and some 50 other settings while windows were open.
- **Locking the screen** with swaylock 1.8.6, in a window and in the virtual
  machine, down to the password, and with hyprlock 0.9.8 in a window. While it
  was locked, scripts typed, clicked, used key bindings, opened windows,
  switched consoles, and plugged a monitor in and out. The screen was locked in
  the middle of a drag, with a menu open, and while fcitx5 had the keyboard and
  did not respond. swaylock was killed at different moments, and a hostile
  program tried to unlock the screen, to cover the lock and to type the
  password. No picture showed a window, and no window got a key.
- **Screenshots** with grim 1.5.0 and slurp, of everything, of a part, and of two
  monitors at once, compared with what was on the screen. A window in the hand, a
  fullscreen window and the cursor are in them as well. At scale 1.5 grim leaves
  out one row of pixels, as it does in sway; the picture aura hands over has it.
- **Sharing the screen** in a call between two ends inside one Firefox 162, through
  xdg-desktop-portal-wlr 0.8.4 and PipeWire. The other end got 30 pictures per
  second that kept up with a clock. The call went on when the screen was locked,
  and showed the lock, and when it changed its size. Scripts that wait for changes
  got each one and nothing in between, also across a switch of consoles, and were
  told when their monitor was unplugged. Requests that break the rules did no harm.
- **Logging out and in again**, in the virtual machine, with a systemd of the user that stays:
  xdg-desktop-portal 1.22.2 named monitors and windows as things to share after the second
  login as after the first, and OBS found them. Also when that portal had been set up for
  Hyprland before. The message bus was dbus-daemon, not dbus-broker.
- **Recording with OBS** 33.0.3, through the same portal, in a window of sway at 58.8 Hz
  with something that moves all the time: 55 to 57 different pictures per second, and 57 in
  sway itself. With aura from before there were 53 to 55, and some 25 of 300 came late
  instead of 2 to 4. The frame that says that somebody records is not in the recording.
  Pictures of which only parts were drawn were compared with whole ones: some 280 from the
  GPU and as many without it, and 200 on turned screens in the virtual machine, were the
  same.
- **Scrolling and the overview**, in a window and in the virtual machine, with a copy of a
  real touchpad there: slow pulls, flicks, pulls that are not far enough, a held one, a
  wheel, keys, and a window that is carried meanwhile. In the overview, windows were
  clicked, carried to other cells and to another monitor with another scale, one monitor
  was unplugged, the screen locked, and a bar and a launcher used. Programs were never
  told another size, and got no clicks or keys that were not for them. More than a
  thousand runs of random use found one fault, which is fixed. Carrying, throwing and moving windows is
  the same as before, compared frame by frame. On an Intel HD 4600, a frame takes 4 ms while
  it scrolls between two cells with three terminals each, and 5 ms while the overview opens
  with twelve. None came late.
- **Programs that hang or are slow**, in a window, each next to aura from before. A kitty
  that was stopped for 12 s while the mouse moved over it at 125 Hz went on afterwards; it
  had lost its connection within 8 s. A client that needs 100 ms for each size was sent 21
  in 2 s of resizing instead of 122 and was done when the hand let go, not 10 s later. One
  that needs 1 ms still gets one for every frame. With the mouse and with a held key, all
  ended with the size of their window. With room for 160 files, 160 programs connected, which
  had ended aura.
- **In a window** of sway 1.12 and of Hyprland 0.57.2. aura ends when they do.
- **On the screen** of a virtual machine with seatd, drawn by the GPU and without
  one: typing, dragging, switching consoles, both ways to quit, plugging a second
  monitor in and out, and changing its mode, scale and position.
- **From a login screen on real hardware**, once so far: SDDM started it on a laptop
  with an Intel HD 4600 and a screen of 1600×900. The log shows two kitty, wofi and
  WezTerm being opened, and no error from aura.
- **Services started by D-Bus**, in the virtual machine. Without any setup, a
  notification made D-Bus start dunst, which showed it on the screen of aura. A
  D-Bus that is missing does not delay the start, and one that is frozen does so for
  two seconds. In a window aura left D-Bus alone.
- **Speed** of the release build on an Intel HD 4600 from 2013, in a window of
  1600×900 and of 2560×1440. Swinging a tile over five others keeps up with the 60 Hz
  of the host at a tenth of one CPU core, and 99 % of the frames come within 25 ms of
  the last. The GPU needs about 1.3 ms for a frame of 1600×900 and 2 ms while a
  landing shakes all windows, with or without a wallpaper. While the screen is shared
  that stays true, but single frames took up to 42 ms, and up to 82 ms for programs
  that want the pictures in main memory. Sharing takes another fortieth of a core with
  buffers on the GPU, which the video call used, and a ninth of a core with main
  memory. At rest there is no measurable CPU time. Carrying a tab is as fast, and
  titles that change 120 times a second take a twentieth of a core. aura takes 81 MB
  of memory, and 84 MB with a wallpaper. Blur came later and was only measured at
  1600×900: the GPU needs 2.7 ms instead of 1.5 ms while a window is carried and 2.4
  ms instead of 2.1 ms for a landing, the CPU another fiftieth of a core while a
  window swings, and there are 6 MB more to hold. The frames come as evenly as before.
  Then tiles began to lean, and the blur behind a carried window was only drawn again when
  something behind it changes. With five terminals and the configuration of one user, half
  of the frames need less than 1.6 ms of the GPU while a window is carried (2.7 ms before),
  2.1 ms while tiles trade places (1.7), 2.3 to 2.7 ms for landings (1.7) and 2.6 ms while
  workspaces change (1.3). The slowest one took 12 ms. With `tiles = 0` the last three are
  what they were.
- **The configuration while it is edited**, in a window: put in the place of the old one,
  written over, as a link and behind one, removed and back again. Pictures show the message
  about a mistake after a typo, a number out of range and an unknown action, at the start,
  over a window that has the whole screen, and at a scale of 1.5.
- **Pictures with the print key**, with the real `grim`, `slurp` and `wl-copy`: the screen,
  the focused window and a part had the right size when they were pasted.
- **Gestures**, in the virtual machine with the copy of a touchpad: a test program heard of
  pinching, resting fingers and a swipe with four, and of none that carries a window. Four
  fingers now go to the next workspace, to an empty one after the last and back, slowly and
  with a flick, and open and close the overview. Pictures show it following them.
- **The scratchpad**, in a window: a tile and a floating window put away and brought back, on
  another workspace, in front of a fullscreen window, and made a tile again. The test that
  uses the shell at random does all of that as well, and passed with 200 more seeds. One
  with a key of its own was started by it, put away, and brought to two other workspaces.
- **Tabs that are pulled out of a browser**, in a window, with Helium, which is Chromium:
  dropped, thrown, held over the other window until that made room, put back among its
  tabs, dropped on another workspace and out of the overview. The only tab of a window took
  its window along, a lock put it back, and nothing was left when the browser was killed.
  In the virtual machine with the GPU of the computer it was pulled out and dropped as well.
- **Title bars**, in a window: Thunar and the volume control drew one of their own before.
- **Lists of windows** with waybar 0.16.0 and rofi, by clicking and typing, and with a
  test program that asks for everything the protocol has.
- **Locking the cursor**, in the virtual machine: a test program heard how the mouse moved
  while the cursor stayed, also with a button held. Keys and the overview freed it, it was
  locked again afterwards, and went on from where the program said. Kept inside a part of
  a window, it got to the edges and along them.
- **The command line**, in a window: every kind of request and of mistake, a request in two
  parts, nonsense without an end, and a program that asks to be told and then never reads.
- **Choosing a window**, in a window: with a tap and from the list, the other way round, from
  an empty workspace, and while one of them closes. No program heard of the keys meanwhile.
  From titles and from pictures, which were switched on and off while aura ran: with the keys,
  the wheel and a click, with 4 and with 26 windows, and titles at a scale of 1, 1.25 and 1.5
  as well. For titles, a window that nobody could see did not go on drawing.
- **Icons in the list of windows**, in a window, at a scale of 1, 1.25 and 1.5, with
  breeze-dark and hicolor, a theme that is not there, and programs without an icon. They took
  about 45 ms and were there when the list appeared. All 2,011 that were installed for
  programs could be drawn, and those of 46 desktop files that are SVG looked as rsvg-convert
  draws them, but for that of rofi, which has letters.
- **Nobody there**, in the virtual machine: the screen was locked with swaylock and switched
  off at the right times, and a movement, a key or another console brought it back. A lock
  in the dark was confirmed, a crashed one stayed closed, and aura used no processor time
  until then. Both happened again as soon after somebody had been there as the first time,
  also with a long time between the two settings. The same after swaylock was told by a
  signal to unlock, which is as close to a fingerprint as it gets there: the screens came
  on, and it locked again after the usual time. A test program heard when it should, as
  swayidle would. Firefox kept the screen on for a video with sound while that could be
  seen, also with D-Bus and portals.
- **Going to sleep**, in the virtual machine, with a stand-in for logind: the screen was
  locked with swaylock before the computer slept, some 40 ms after it was to, also while it
  was dark, on another console, with a window in the hand and after a locker had crashed. A
  locker that is missing or does nothing held it up for five seconds and was reported. A bar
  that locks the screen by itself and swaylock did not get in each other's way. aura ran on
  without a system bus, without logind, and when the bus went away. The real logind accepted
  what aura asks it for.
- **Lockers that fail.** hyprlock without a configuration, and a command that ends at once,
  left the screen open in silence before. Now swaylock took over, on a key, before the
  computer slept and when nobody was there, the last two in the virtual machine, and a
  message said so afterwards. Without another locker the message came at once. If another
  program had locked the screen meanwhile, nothing else was started.
- **A disk that is full.** With a log that cannot be written aura ended at once before, and
  now it runs.
- **A log that stays**, on a console made for the test, with the real journal of systemd 263 and
  without any screen: a warning, a complaint of a program that aura had started, a crash made
  for the test and the reason why aura ended were in the journal, and the reason on the console
  as well. Without systemd, and into a file, it said everything where it did before. Started by
  a login screen, greetd with dms-greeter, on a real monitor, its log was in the journal, too.
- **Sharing a window**, in a window. A test program got its picture on another workspace,
  behind a fullscreen window and with its menus, nothing while the screen was locked, and was
  told when it closed. In a call inside one Firefox, through xdg-desktop-portal-wlr 0.8.4 and
  chosen with wofi, the other end saw the window, also after it had moved to another
  workspace and changed its size, and until it was closed.
- **Closing a laptop**, in the virtual machine, with two monitors and a lid that a script
  closed: workspaces went to the other monitor and came back, also after a switch of
  consoles and when that monitor was unplugged meanwhile. Closing did not light up dark
  screens, and opening did. Without another monitor the screen went dark, and one that was
  plugged in then was on.
- **Single screens off and on**, in the virtual machine with two monitors, by what the kernel
  said and with a test program: one stayed off while somebody worked on the other, and a
  touch brought both back once all were off. The program heard of every change.
- **Ending by a signal**, in a window and in the virtual machine, with SIGTERM, SIGINT and
  SIGHUP: the log said so, the sockets were gone, and aura could start again at once. A
  signal that was to be ignored when aura was started, as with `nohup`, still was.
- **Turned monitors**, in the virtual machine: windows, the overview, the list of windows, a
  wallpaper and a locked screen looked the same as on a monitor that has this shape by itself.
  Pictures by grim, and by a test program with both protocols, matched the screen for `90`,
  `270` and `flipped-90`.
- **Programs that arrange monitors**, in the virtual machine with two, by a test program that
  also broke the rules, and with wlr-randr 0.5.0, kanshi 1.9.0 and wdisplays 1.3.0: turned,
  moved, scaled, another mode, off and on, unplugged, and after a switch of consoles.
- **Private windows**, in a window: a program took some 2,000 pictures while a private window
  was a tile, floated, had the whole screen, opened menus, was behind glass, shared a slot,
  changed workspaces and closed. Nothing of it was seen, while the user saw it. A program that
  shared only this window got black pictures, also when it became private meanwhile. In the
  virtual machine with the GPU of the computer that was so as well while the kernel showed the
  window without a copy. A private panel below the windows left no trace in the glass of a tile
  over it, or of one right next to it, in pictures taken with grim.
- **Windows that stay in view, buttons and the wheel with actions, live pictures in the list of
  windows, and tabs that come to the front under a drag**, in a window with test programs.
- **Fullscreen windows without a copy**, in the virtual machine with the GPU of the computer:
  the kernel said that the buffers on the screen were those of the window, and pictures of
  it were right, also after a switch of consoles, with the cursor over it and on the way to
  another workspace. When showing one was made to fail, the window was copied from then on.
- **Warmer colours**, in the virtual machine with a virtual screen that has some, by what the
  kernel said they were: they stayed after the dark and a switch of consoles, and were
  as usual once the program or aura had ended. Files that are too short and pipes that
  nobody writes to were refused.
- **What logind knows about the lock**, with a stand-in: once for each change, also before
  sleep, and nothing new when a locker crashed.
- **Programs from a sandbox**, in a window, with a test program: it opened a window, did not
  hear of the protocols for the whole session, and was thrown out when it guessed one.
- **Clicking for the user**, in a window, with a test program: moving, clicking, scrolling,
  leaving with a button held, and nothing of it while the screen was locked.
- **Windows that want attention**, in a window, with a test program: marked with the focus
  elsewhere, on another workspace and behind another tab, and not any more once the user was
  there. A test program that acts like a bar heard about the workspace. One that was being
  used could still pass the focus on.
- **The page with the keys**, in a window, at a scale of 1 and 1.5 and with the configuration
  of one user. Keys and clicks that closed it reached the program, except for escape.
- **Dialogs of other programs**, in a window, with a test program that uses what portals do:
  it opened in front of the window it belongs to, and stayed when that one was closed.
- **When pictures could be seen**, in a window and in the virtual machine. There a test
  program was told within 0.6 ms of the refresh, for every picture that was seen, also after a
  switch of consoles. Those that came too fast were reported as not seen. One that had
  drawn nothing new was not left waiting.
- **Num lock and the cursor while typing**, in the virtual machine: the light of the
  keyboard followed the key and the configuration, and pictures show the cursor go and come.
- **Programs that get all keys**, in a window, with a test program.
- **Keyboard layouts** from the system's settings, the configuration and the
  environment, by the characters that arrive in a program.
- **Busy processors**, in the virtual machine with the GPU of the computer. While a window was
  carried, 8 programs calculated without a pause and 4 others started programs all the time,
  on 4 processors. In 6 seconds, 410 of some 450 possible pictures were shown when aura was
  allowed to go first, and 205 when it was not. As an ordinary user with the permission on
  the file it went first as well, and what it started did not.
- **Settings of touchpads and mice**, in the virtual machine with copies of a touchpad and of
  a mouse on USB: scrolling at another speed, at the edge and with a button, tapping, clicking
  by areas and by fingers, switching the touchpad off with its key and by plugging in a
  mouse, and the cursor that hides after a while.
- **Actions for gestures**, in the virtual machine with the copy of a touchpad: swipes and
  pinches with and without a modifier, too short ones, and ones that nothing is bound to,
  which programs still heard of.
- **Buttons that maximize a window**, in a window, with a test program. It was only maximized
  after it had been clicked or typed in, and not when it asked by itself.
- **Private notifications**, in a window, with dunst 1.13.2: some 480 pictures for programs
  while notifications came, grew and went, over tiles, a fullscreen window and the overview.
  One could not tell from any of them that there was a notification.
- **The frame around what is shared**, in a window, with both protocols: it was there for
  recordings and not for screenshots, on none of the pictures that the program got, and
  gone once that had ended.
- **Workspaces that belong to a monitor**, by unit tests, one of them at random, and in the
  virtual machine with two monitors, one of which came and went. Rules that name a monitor.
- **A configuration in several files**, in a window: an included file was saved, had a mistake
  in it, was missing and came back. What programs found in their environment.
- **Touchscreens**, in the virtual machine with a copy of one that a script moved its fingers
  on, on a turned screen as well: taps in programs that know about fingers and in ones that
  do not, two fingers, tabs, a title bar that was pulled, windows carried with `mod` and in
  the overview, menus, dragging something to another program, and unplugging it with a finger
  down.
- **Drawing tablets**, in the virtual machine with a copy of one: a test program and GTK 4
  heard of pressure, tilt and buttons, also when a line left the window. Elsewhere the pen was
  the mouse, in menus, title bars, the overview and with `mod`. It was unplugged while it drew,
  switched off, kept in proportion, and used for a turned screen.
- **Changes in the overview**, in the virtual machine: a program that changed a corner of its
  window without anything else moving. Before, it could not be seen.
- **Switching keyboard layouts**, in a window, with an English, a Russian and a German one: by
  every form of the action, by an option of xkb, and with one for each window. `mod+h` went on
  working while the letters were Russian, and no program got the key that switches.
- **Modes and the options of bindings**, in a window: what counts in a mode and what does not,
  leaving it in every way, keys and buttons that wait until they come up, that repeat or do
  not, and that work behind the lock. A modifier did something when it was tapped, and nothing
  when it was held for a key, a click or a second.
- **Going to a program**, in a window: to the last window of it and from there to the next, and
  to one that had to be started, once even if the key was pressed twice.
- **The bell and dialogs that have to be answered**, in a window: with a test program and
  kitty, and with GTK 4, by the borders that lit up and by where the keys went.
- **Staying awake by rule**, in the virtual machine, by when its screen went off.
- **Opening in place of the terminal**, in a window, with kitty: in the same slot, with the
  whole screen handed over and given back, and from a terminal on another workspace. After a
  program that had gone fullscreen by itself the terminal was as large as before.
- **Pictures ahead of time**, in a window and in the virtual machine. A test program handed in
  30 at once, and each could be seen for one refresh. Others were seen at the first refresh
  after the time they had asked for. Behind another window it went on once per second. vkcube
  ran on, and SDL 3.4.22 chose Wayland by itself, and X11 with aura from before.
- **The magnifier**, in a window and on a turned screen in the virtual machine: what is under
  the cursor stays there and can be clicked, everything is as before afterwards, and grim does
  not show it.
- **Panels that hide and come back**, in a window, with a test program: the windows get the
  room meanwhile, and the panel hears its size again. It kept the keyboard while keys started
  programs and changed the layout, and lost it to a key for another window.
- **A layout for every window**, in a window, by keys that go from one to the other.
- **What hangs from the cursor**, in a window: a picture that is dragged is where its program
  wants it to be. Of two dialogs for one window the other one is asked when one hides.
- **Fullscreen on a certain monitor**, in the virtual machine with two: a window that was open
  already and a new one went to the one that their program had named. A GTK program that did
  so while it was used kept the focus when the mouse moved afterwards, also when a dock had
  asked for it. Another one stayed where it was while somebody used the monitor it wanted,
  but not when it had been clicked just before and only the mouse was there already. What
  the user had made large was still so on the other monitor and afterwards. A cursor at the
  edge between them could be seen on both.
- **Programs that nobody can see**, in the virtual machine: with the screens dark, and with
  another console in front, a test program could draw once per second.
- **The list of windows while two fingers scroll**, in the virtual machine: programs scroll as
  before afterwards.
- **What is behind a translucent fullscreen window**, in a window: with kitty at half its
  opacity the wallpaper was the same after `mod+shift+f` as after `mod+f` and on the way there,
  and neither the bar nor the other tile could be seen. It was black behind a test program that
  had asked for fullscreen itself. In the virtual machine an opaque kitty was still shown
  without a copy, at a scale of 1 and 1.25.
- **Rust 1.88**, the oldest version it claims to support, compiles it.

## Partial or Missing

- X11 programs need xwayland-satellite, which has to be installed separately.
- X11 programs do not take you along to the workspace a rule sends them to, because
  xwayland-satellite does not pass on who started them.
- Rules cannot name a cell, only a workspace or a monitor, and bars do not show which cell
  one looks at.
- Of Hyprland's options and commands for the dwindle layout, aura only has what
  `preserve_split` and `togglesplit` do.
- A window that has the whole screen has no border, so nothing on the screen says that it is
  being shared by itself.
- Which program takes pictures is not said anywhere.
- Locking the screen needs a program for it. If that takes longer than logind waits, usually
  five seconds, the computer sleeps unlocked, and aura only says so afterwards.
- The titles of private windows can still be read in tabs, lists and bars.
- Letters in an SVG icon are not drawn, unless they are shapes. The icons that programs hand
  over themselves, with `xdg-toplevel-icon`, are not asked for.
- Bars made for `hyprctl` or `niri msg` do not know `aura watch`.
- When nobody is there all screens go dark together.
- A program that is ended by force gives its screens back as they are, so if aura is, the
  colours of the night stay until somebody changes them.
- In a window of another desktop games cannot lock the cursor.
- Gestures with fingers on a touchscreen do nothing by themselves, and one that takes the
  place of the mouse cannot scroll.
- Of drawing tablets only the pen works: not the buttons, rings and strips on the tablet, nor a
  mouse that belongs to it. Programs are not told when a tablet is unplugged, and something
  that is dragged with a pen out of a program that knows about pens does not come along.
- A window that opens in place cannot always tell where it was started from: X11 programs do
  not say, and if a terminal has several windows, it is the one that was used last.
- The magnifier shows a smaller picture larger, so text does not get any sharper, and a finger
  on a touchscreen hits what would be there without it.
- Firefox does not attach a window to a tab that is pulled out of it, so that one only opens
  where it is dropped.
- Only windows that were in the hand make a sound, because the others are moved
  without an impact.
- A slot with tabs cannot be carried as a whole, only one window at a time. Floating
  windows cannot have tabs.
- Only the monitors of one GPU are used. There is no variable refresh rate or HDR.
- When a window shrinks, its old picture can stick out for a frame or two.

## Unverified

- **Real hardware without another desktop in between**, beyond that first login:
  how it looks, feels and sounds there, starting from a text console, and GPUs from
  AMD and NVIDIA.
- Services that systemd starts. What aura tells it was only checked with a stand-in.
- How hard windows and their swing feel in the hand of a person.
- Whether leaning tiles, the glow and contents that cross over please anybody for long.
- Whether text in unfocused windows is comfortable to read for hours, on bright
  wallpapers above all.
- How much blur costs with a background that moves all the time, such as a video.
- Games and video players in pseudo fullscreen, and real games that lock the cursor.
- Fullscreen windows without a copy on a real screen. aura writes "shows a window without
  copying it" into its log when that happens.
- The lid of a real laptop, wlsunset and gammastep, wlopm, Flatpak, and wayvnc.
- Locking the screen while a finger or a pen touches it, and unplugging a monitor while a
  program asks for it. Without aura, a test program was thrown out when a screen was removed at
  once, and went on when that was only done later.
- Changing the workspace with real fingers: how far they have to go, and how it feels.
- Docks other than the taskbar of waybar.
- Real presentations and video players that choose their monitor, and real panels that hide
  without closing.
- Unlocking with a real fingerprint.
- Turned monitors on real hardware.
- Real touchscreens, gestures with an action done by real fingers, and resizing with a finger
  by the edge of a program that draws its own.
- Whether windows move more smoothly on a busy computer outside of the virtual machine once
  aura may go first.
- Switching real monitors off and on, and swayidle itself.
- Real remote desktops, games and virtual machines that ask for all keys.
- Carrying and throwing with real fingers on a touchpad, touchpad and mouse
  settings on real devices, and the lights of keyboards.
- The volume, brightness and media keys of a real keyboard with the real programs.
- What impacts sound like to somebody who listens, and on real speakers. Only
  measurements of them were looked at. PulseAudio itself, instead of PipeWire.
- What real programs look like while they are carried between monitors of different scale.
- X11 games, and dragging something from an X11 program to a Wayland
  one or back.
- Locking the screen with gtklock or waylock.
- Real programs that ask for attention, real portals that open a dialog for a window, and
  video players that go by when their pictures were seen.
- A computer that really goes to sleep, and elogind.
- Sharing the screen with Chromium, and in a call over a network.
- Real drawing tablets, and drawing programs other than GTK 4.
- Whether the bell sounds pleasant. It was not listened to.
- Real games that hand in their pictures ahead of time.
- Long sessions. The longest so far took minutes.

This file describes present reality, not planned work. Keep plans in
[ROADMAP.md](ROADMAP.md), and avoid treating a passing test as evidence for
behavior the test does not exercise.
