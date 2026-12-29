//! Programs that hand in pictures ahead of time.
//!
//! Some want each of their pictures to be seen before the next one takes its place (fifo),
//! and some say when it is supposed to be seen (commit-timing). Games do so through Vulkan
//! and SDL. A picture that has to wait is held back here, and with it whatever comes after.
//! So nothing may wait for good, not even in a window that nobody can see.

use std::time::Duration;

use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Monotonic, Time};
use smithay::wayland::commit_timing::{
    CommitTimerBarrierStateUserData, CommitTimerStateUserData, Timestamp,
};
use smithay::wayland::compositor::{CompositorHandler, with_states};
use smithay::wayland::fifo::{FifoBarrierCachedState, FifoCachedState};
use tracing::warn;

use crate::state::Aura;

/// How long after a refresh aura looks again. By then the screen has said that it is over.
const SLACK: Duration = Duration::from_micros(200);

/// The surfaces that are concerned. Most programs do none of this.
#[derive(Default)]
pub struct Pace {
    /// Those that wait for their last picture to be seen.
    queues: Vec<Queue>,
    /// Those with a picture for later.
    timed: Vec<WlSurface>,
    /// When aura looks at those again.
    timer: Option<(Duration, RegistrationToken)>,
}

struct Queue {
    surface: WlSurface,
    /// Whether nothing has been drawn on its screen since aura looked the last time.
    is_stuck: bool,
}

impl Aura {
    /// Has to be called before a surface is committed, and before Smithay looks at it.
    pub fn note_pace(&mut self, surface: &WlSurface) {
        let (waits, timestamp) = with_states(surface, |states| {
            let mut fifo = states.cached_state.get::<FifoCachedState>();
            let timer = states.data_map.get::<CommitTimerStateUserData>();
            let timestamp = timer.and_then(|timer| timer.borrow().timestamp);
            (fifo.pending().wait_barrier, timestamp)
        });
        if waits && !(self.pace.queues.iter()).any(|queue| queue.surface == *surface) {
            self.pace.queues.push(Queue {
                surface: surface.clone(),
                is_stuck: false,
            });
        }
        if let Some(timestamp) = timestamp {
            if !self.pace.timed.contains(surface) {
                self.pace.timed.push(surface.clone());
            }
            self.await_pictures(timestamp);
        }
    }

    /// Has to be called when `output` has been drawn: the next pictures may come.
    pub fn show_next_pictures(&mut self, output: &Output) {
        self.pace.queues.retain(|queue| queue.surface.is_alive());
        for index in 0..self.pace.queues.len() {
            if self.shows(output, &self.pace.queues[index].surface) {
                self.pace.queues[index].is_stuck = false;
                self.go_on(index);
            }
        }
    }

    /// Has to be called from time to time, for the surfaces that nobody can see and for
    /// screens on which nothing is drawn.
    pub fn show_hidden_pictures(&mut self) {
        for index in 0..self.pace.queues.len() {
            let surface = &self.pace.queues[index].surface;
            let is_shown = (self.outputs.iter()).any(|output| self.shows(output, surface));
            if !is_shown || self.pace.queues[index].is_stuck {
                self.go_on(index);
            }
            self.pace.queues[index].is_stuck = true;
        }
    }

    fn go_on(&mut self, index: usize) {
        let surface = self.pace.queues[index].surface.clone();
        let barrier = with_states(&surface, |states| {
            let mut state = states.cached_state.get::<FifoBarrierCachedState>();
            state.current().barrier.take()
        });
        if let Some(barrier) = barrier {
            barrier.signal();
            self.apply_waiting(&surface);
        }
    }

    fn apply_waiting(&mut self, surface: &WlSurface) {
        if let Some(client) = surface.client() {
            let display = self.display.clone();
            self.client_compositor_state(&client)
                .blocker_cleared(self, &display);
        }
    }

    // --- pictures for later ------------------------------------------------

    /// Makes sure that aura looks again in time.
    fn await_pictures(&mut self, timestamp: Timestamp) {
        let now = Duration::from(self.clock.now());
        let due = Duration::from(Time::<Monotonic>::from(timestamp));
        let refreshes = self.outputs.iter();
        let intervals = refreshes.filter_map(|output| self.backend.refresh_after(output, now));
        let longest = intervals.map(|(_, interval)| interval).max();
        self.look_at(due.saturating_sub(longest.unwrap_or_default()).max(now));
    }

    fn look_at(&mut self, time: Duration) {
        let now = Duration::from(self.clock.now());
        // Another picture may be due before this one.
        if (self.pace.timer).is_some_and(|(earlier, _)| earlier <= time) {
            return;
        }
        if let Some((_, timer)) = self.pace.timer.take() {
            self.event_loop.remove(timer);
        }
        let timer = Timer::from_duration(time.saturating_sub(now));
        let timer = self.event_loop.insert_source(timer, |_, _, state| {
            state.pace.timer = None;
            state.show_timed_pictures();
            TimeoutAction::Drop
        });
        match timer {
            Ok(timer) => self.pace.timer = Some((time, timer)),
            Err(err) => warn!("cannot wait for a picture: {err}"),
        }
    }

    /// Lets go of every picture that is not seen too early if it is drawn now.
    fn show_timed_pictures(&mut self) {
        let now = Duration::from(self.clock.now());
        let mut next: Option<Duration> = None;
        for surface in std::mem::take(&mut self.pace.timed) {
            if !surface.is_alive() {
                continue;
            }
            let output = self.outputs.iter().find(|it| self.shows(it, &surface));
            let output = output.or(self.outputs.first());
            let refresh = output.and_then(|output| self.backend.refresh_after(output, now));
            // As far as anybody can tell it is seen at once otherwise.
            let seen = refresh.map_or(now, |(refresh, _)| refresh);
            let (is_due, deadline) = with_states(&surface, |states| {
                let Some(barriers) = states.data_map.get::<CommitTimerBarrierStateUserData>()
                else {
                    return (false, None);
                };
                let mut barriers = barriers.lock().unwrap();
                let is_due = barriers.signal_until(Time::<Monotonic>::from(seen));
                let deadline = barriers.next_deadline().map(Time::<Monotonic>::from);
                (is_due, deadline.map(Duration::from))
            });
            if let Some(deadline) = deadline {
                let again = refresh.map_or(deadline, |(refresh, interval)| {
                    look_again(deadline, refresh, interval)
                });
                next = Some(next.map_or(again, |next| next.min(again)));
                self.pace.timed.push(surface.clone());
            }
            if is_due {
                self.apply_waiting(&surface);
            }
        }
        if let Some(next) = next {
            self.look_at(next);
        }
    }
}

/// When to look again after something that has to be seen at `deadline` at the earliest, if
/// the screen can show something new at `refresh` and then at every `interval`.
fn look_again(deadline: Duration, refresh: Duration, interval: Duration) -> Duration {
    // Whatever is drawn after the refresh before that is seen in time.
    let missing = deadline.saturating_sub(refresh).as_nanos();
    let more = missing.saturating_sub(1) / interval.as_nanos().max(1);
    let more = u32::try_from(more).unwrap_or(u32::MAX);
    (refresh.saturating_add(interval.saturating_mul(more))).saturating_add(SLACK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_drawn_for_the_first_refresh_that_is_late_enough() {
        let ms = Duration::from_millis;
        let again = |deadline| look_again(deadline, ms(100), ms(10)) - SLACK;
        // The refresh at 110 is late enough, and what is drawn after 100 is seen then.
        assert_eq!(again(ms(101)), ms(100));
        assert_eq!(again(ms(110)), ms(100));
        assert_eq!(again(ms(111)), ms(110));
        assert_eq!(again(ms(135)), ms(130));
        // Whatever a program says, it does not overflow.
        assert!(look_again(Duration::MAX, ms(100), ms(10)) > ms(1_000_000));
    }
}

smithay::delegate_fifo!(Aura);
smithay::delegate_commit_timing!(Aura);
