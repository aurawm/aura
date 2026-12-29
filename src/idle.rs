//! What happens when nobody has touched anything for a while.
//!
//! aura locks the screen and makes the screens dark by itself, after the times in the
//! configuration. Programs such as swayidle can ask to be told as well (ext-idle-notify),
//! and those that show a video can prevent all of it (idle-inhibit).

use std::time::Duration;

use smithay::backend::input::{
    InputBackend, InputEvent, KeyState, KeyboardKeyEvent, SwitchState, SwitchToggleEvent,
};
use smithay::desktop::layer_map_for_output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{LoopHandle, RegistrationToken};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{DisplayHandle, Resource};
use smithay::wayland::idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState};
use smithay::wayland::idle_notify::{IdleNotifierHandler, IdleNotifierState};
use tracing::{info, warn};

use crate::config::{self, Action};
use crate::handlers::{is_mapped, root_of};
use crate::rules::StayAwake;
use crate::state::Aura;

pub struct Idle {
    notifier: IdleNotifierState<Aura>,
    /// What programs show that do not want it to go dark.
    inhibitors: Vec<WlSurface>,
    is_inhibited: bool,
    /// When somebody has done something last, or the last program has stopped preventing it.
    since: f64,
    /// Whether that was after the programs were told the last time.
    was_touched: bool,
    /// Whether the locker was started since then. It may have failed, and would again.
    has_locked: bool,
    timer: Option<RegistrationToken>,
    /// What the timer does not wait for, because it was done when it was set.
    done: Done,
}

/// What does not have to be done any more while nobody is there.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Done {
    lock: bool,
    darken: bool,
}

/// What is to be done, and how many seconds from now something else is.
#[derive(Debug, PartialEq)]
struct Due {
    lock: bool,
    darken: bool,
    next: Option<f64>,
}

fn due(times: &config::Idle, idle_for: f64, done: Done) -> Due {
    let left = |after: u32, is_done: bool| {
        let is_wanted = after > 0 && !is_done;
        is_wanted.then(|| f64::from(after) - idle_for)
    };
    let lock = left(times.lock_after, done.lock);
    let darken = left(times.screens_off_after, done.darken);
    let is_due = |left: Option<f64>| left.is_some_and(|left| left <= 0.0);
    let later = [lock, darken]
        .into_iter()
        .flatten()
        .filter(|left| *left > 0.0);
    Due {
        lock: is_due(lock),
        darken: is_due(darken),
        next: later.min_by(f64::total_cmp),
    }
}

/// Whether an event means that somebody is there. Letting go of a key does not, because the
/// key that makes the screens dark has to come up again.
pub fn is_touch<B: InputBackend>(event: &InputEvent<B>) -> bool {
    match event {
        InputEvent::Keyboard { event } => event.state() == KeyState::Pressed,
        // Whoever opens a laptop wants to see something, and whoever closes it does not.
        InputEvent::SwitchToggle { event } => event.state() == SwitchState::Off,
        InputEvent::DeviceAdded { .. }
        | InputEvent::DeviceRemoved { .. }
        | InputEvent::Special(_) => false,
        _ => true,
    }
}

impl Idle {
    pub fn new(display: &DisplayHandle, event_loop: LoopHandle<'static, Aura>, now: f64) -> Self {
        // It needs no bookkeeping. Its global lives as long as the display.
        IdleInhibitManagerState::new::<Aura>(display);
        Self {
            notifier: IdleNotifierState::new(display, event_loop),
            inhibitors: Vec::new(),
            is_inhibited: false,
            since: now,
            was_touched: false,
            has_locked: false,
            timer: None,
            done: Done::default(),
        }
    }
}

impl Aura {
    /// Somebody is there. Says whether they could not see what they were doing, because the
    /// screens were dark.
    pub fn on_touch(&mut self) -> bool {
        self.idle.since = self.now();
        self.idle.was_touched = true;
        self.idle.has_locked = false;
        self.light_up()
    }

    /// Has the screens show something again, and says whether they did not.
    pub fn light_up(&mut self) -> bool {
        let was_dark = self.backend.is_dark();
        if was_dark {
            info!("the screens are on again");
            self.backend.set_dark(false);
            self.needs_redraw = true;
        }
        was_dark
    }

    pub fn darken(&mut self) {
        if !self.backend.is_nested() && !self.backend.is_dark() {
            info!("the screens are off");
            self.backend.set_dark(true);
        }
    }

    /// Runs after every batch of events.
    pub fn check_idle(&mut self) {
        self.idle.inhibitors.retain(Resource::is_alive);
        let is_inhibited = (self.idle.inhibitors.iter()).any(|surface| self.is_shown(surface))
            || (self.apps.iter()).any(|(id, app)| match app.stay_awake {
                Some(StayAwake::InView) => self.is_in_sight(*id),
                Some(StayAwake::Fullscreen) => {
                    self.shell.covers_screen(*id) && self.is_in_sight(*id)
                }
                None => false,
            });
        if is_inhibited != self.idle.is_inhibited {
            self.idle.is_inhibited = is_inhibited;
            self.idle.since = self.now();
            self.idle.notifier.set_is_inhibited(is_inhibited);
        }
        if std::mem::take(&mut self.idle.was_touched) {
            let seat = self.seat.clone();
            self.idle.notifier.notify_activity(&seat);
        }
        // Somebody has unlocked the screen or switched the screens on again. Until then the
        // timer had only waited for what was left, which can be hours away.
        if self.idle.timer.is_none() || self.idle.done != self.done() {
            self.await_idleness();
        }
    }

    fn done(&self) -> Done {
        Done {
            lock: self.idle.has_locked || self.lock.is_some(),
            darken: self.backend.is_dark(),
        }
    }

    /// Has to be called when the times have changed.
    pub fn await_idleness(&mut self) {
        if let Some(timer) = self.idle.timer.take() {
            self.event_loop.remove(timer);
        }
        let next = self.pass_time();
        self.idle.done = self.done();
        if let Some(next) = next {
            let timer = Timer::from_duration(next);
            // It is not set again whenever somebody moves the mouse. It finds out itself.
            let timer =
                self.event_loop
                    .insert_source(timer, |_, _, state| match state.pass_time() {
                        Some(next) => TimeoutAction::ToDuration(next),
                        None => {
                            state.idle.timer = None;
                            TimeoutAction::Drop
                        }
                    });
            match timer {
                Ok(timer) => self.idle.timer = Some(timer),
                Err(err) => warn!("cannot wait until nobody is there: {err}"),
            }
        }
    }

    /// Does what is due, and says when to come back.
    fn pass_time(&mut self) -> Option<Duration> {
        // The desktop around a window knows better whether somebody is there.
        if self.backend.is_nested() || self.idle.is_inhibited {
            return None;
        }
        let idle_for = self.now() - self.idle.since;
        let due = due(&self.config.idle, idle_for, self.done());
        if due.lock {
            info!("nobody is there, locking the screen");
            self.idle.has_locked = true;
            self.perform(Action::Lock);
        }
        if due.darken {
            self.darken();
        }
        due.next.map(|next| Duration::from_secs_f64(next.max(0.01)))
    }

    /// Whether somebody could be looking at a surface.
    fn is_shown(&self, surface: &WlSurface) -> bool {
        let root = root_of(surface);
        if let Some(lock) = &self.lock {
            return lock.shows(&root);
        }
        if let Some(id) = self.window_of(&root) {
            return self.is_in_sight(id);
        }
        let is_panel = |output| {
            let panels = layer_map_for_output(output);
            panels.layers().any(|panel| *panel.wl_surface() == root)
        };
        is_mapped(&root) && self.outputs.iter().any(is_panel)
    }
}

impl IdleNotifierHandler for Aura {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.idle.notifier
    }
}

impl IdleInhibitHandler for Aura {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle.inhibitors.push(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        // A program may have asked twice for the same one.
        let mut inhibitors = self.idle.inhibitors.iter();
        if let Some(index) = inhibitors.position(|other| *other == surface) {
            self.idle.inhibitors.remove(index);
        }
    }
}

smithay::delegate_idle_notify!(Aura);
smithay::delegate_idle_inhibit!(Aura);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_locks_and_goes_dark_when_it_is_time() {
        let times = config::Idle {
            lock_after: 300,
            screens_off_after: 360,
            ..Default::default()
        };
        let expect = |idle_for, is_locked, is_dark, lock, darken, next| {
            let expected = Due { lock, darken, next };
            let done = Done {
                lock: is_locked,
                darken: is_dark,
            };
            assert_eq!(due(&times, idle_for, done), expected);
        };
        expect(0.0, false, false, false, false, Some(300.0));
        expect(300.0, false, false, true, false, Some(60.0));
        // Whether the locker works or not, the screens go dark.
        expect(310.0, true, false, false, false, Some(50.0));
        expect(360.0, true, false, false, true, None);
        expect(400.0, true, true, false, false, None);
        // Somebody has made them dark already.
        expect(10.0, false, true, false, false, Some(290.0));
        // The computer slept.
        expect(9000.0, false, false, true, true, None);
    }

    #[test]
    fn nothing_happens_unless_it_is_configured() {
        let never = config::Idle::default();
        let expected = Due {
            lock: false,
            darken: false,
            next: None,
        };
        assert_eq!(due(&never, 1e6, Done::default()), expected);
    }
}
