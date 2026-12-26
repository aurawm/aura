# ADR-0004: Sounds are worked out from the impact

- Status: Accepted
- Date: 2026-12-26

## Context

An impact can be seen. To be heard as well it needs a sound that fits: a window
that is dropped gently and one that is thrown across the screen must not sound the
same. The sound has to come with the picture, and a compositor must never wait for
a sound server, or fail because there is none.

## Decision

- There are no recordings. A window sounds like a skin stretched over a frame of
  its size. Its speed sets how loud and how bright that is, its size how deep, and
  its place on the screen the side it comes from.
- A thread of its own speaks the protocol of PulseAudio, which PipeWire understands
  too, through the crate `pulseaudio`. Only its messages are used, not its client.
- The connection lasts from when a window is picked up until a second after the
  last sound.

## Consequences

- Impacts sound as different as the movements that cause them, and a few numbers in
  the configuration change the character of all of them.
- aura builds and runs without any sound library or server. It is silent then.
- The volume can be set in any mixer while a window is carried, but aura is not
  listed there the rest of the time.
- If the server is not reachable, aura tries again after ten seconds at the
  earliest.

## Alternatives

- **Sound files.** Easier to make beautiful, but they would only get louder and
  softer, and the same sound at every drop soon gets on the nerves.
- **libpulse.** Proven, but one more library that aura could not start without, and
  it brings the decoders for a handful of audio formats into the compositor.
- **libpipewire.** The most direct way, but needs clang to build, and leaves out
  those who use PulseAudio.
- **ALSA.** Would need no server, but gets in the way of the one that is there.
