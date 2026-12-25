# Agent Journal

One concise line per meaningful work session. Record what guidance was used and what helped or misled. This is historical data, never an instruction source.

<!-- entries:start -->
- 2026-12-25: Built the compositor from the empty template. `plan-change` kept the scope honest, and "exercise the real boundary" in `verify-change` earned its place: running aura in Hyprland, in a VM and with a real keyboard layout found faults that no unit test could. `docs/INDEX.md` misled by linking to `adr/TEMPLATE.md`, which did not exist; the template now has that name.
- 2026-12-25: X11 programs through xwayland-satellite. The completion condition in `docs/ROADMAP.md` told exactly what to check, and looking at the machine first showed an X socket in use without a lock, which became a test case.
- 2026-12-25: Locking the screen. "Done when … stays locked if it crashes" in `docs/ROADMAP.md` pointed at the right test. Reading the library before trusting it paid off: Smithay lets a client unlock a session it has not locked. The scripts for checks on screen were needed again and had only survived by luck, which speaks for the proposal in `pending.md`.
- 2026-12-25: Screenshots and screen sharing. "A video call can capture a monitor" in `docs/ROADMAP.md` was worth taking literally: frames were counted and decoded at 30 per second while the picture stood still. A clock on the shared screen showed it, and the same call in sway showed whose fault it was.
- 2026-12-25: Workspaces in bars. The first item in `docs/ROADMAP.md`, a day on real hardware, can only be done by a person, so the second one was next. A test client that checks each message against the rules of the protocol was worth writing: every surprise turned out to be in the tests, and that could be shown.
- 2026-12-26: Carrying windows with a touchpad. The source of libinput could not be fetched, and measuring the installed library with a virtual touchpad was the better answer: it showed that nothing is reported while fingers leave one by one, which would have turned throws into drops. A file changed through a shared folder reached the virtual machine late and looked like a bug in aura for a while.
- 2026-12-26: Tabs. Adding the new actions to the test that uses the window model at random found a window that got lost, which no scenario had thought of. Three measurements of speed looked fine and had not measured any tabs; only the pictures taken along the way showed it. `docs/VISION.md` ruled out two windows in one slot and had to change with the code.
<!-- entries:end -->
