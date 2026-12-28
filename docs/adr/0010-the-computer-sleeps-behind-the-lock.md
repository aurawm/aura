# ADR-0010: The computer sleeps behind the lock

- Status: Accepted
- Date: 2026-12-28

## Context

A laptop that is closed goes to sleep, and whoever opens it again found the session as it
was. Programs such as swayidle can start a locker before that, but one has to know about
them and set them up. Others lock the screen before the computer sleeps but do not have it
wait, so it may sleep with the session still on the screen.

logind says when the computer is about to sleep, and waits for programs that have asked it
to, five seconds unless it is configured otherwise. It speaks D-Bus, which aura did not.

## Decision

aura asks logind itself. Before the computer sleeps it starts the `locker`, and lets go as
soon as the screen is locked and no monitor shows anything else. `lock-before-sleep` under
`[idle]` turns that off; it is on by default.

- D-Bus comes from `gio`, which was a part of aura already, because Pango needs it.
- A thread of its own listens, because `gio` has an event loop of its own. It decides
  nothing and only passes on what it hears.
- aura makes its own connection to the system bus. The one that `gio` shares would end aura
  together with the bus.
- Without logind, or in a window of another desktop, nothing of this happens.
- `loginctl lock-session` arrives by the same way and locks the screen as well.

## Consequences

- A session cannot be seen after waking up, not even for a moment, whichever program locks
  it. That includes programs that do so by themselves: the first one gets the lock.
- Whoever has a locker installed has to type a password after waking the computer up, from
  this version on and without having asked for it.
- If the locker does not work, the computer sleeps some seconds later and unlocked. aura
  says so after waking up.
- Four more threads wait in the background, three of them made by `gio`. They take 0.4 MB
  and no processor time.

## Alternatives

- **Leave it to swayidle.** It works today, but a session that is open after waking up is
  nothing one should have to find out about.
- **`zbus`.** It is written in Rust, but brings 33 more crates.
- **Run `systemd-inhibit` or `gdbus` and read what they print.** No new code for D-Bus, but
  programs that have to be there and whose output is meant for people.
