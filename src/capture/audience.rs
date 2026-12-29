//! Who keeps looking at a screen or a window, and how one sees that.
//!
//! A program that takes a single picture was most likely asked to. One that goes on is a
//! video call, a recording, or something nobody knows of. As long as it does there is a
//! frame around what it sees, or the border of the window has another colour. Its pictures
//! do not show the frame.

use std::time::Duration;

use smithay::backend::renderer::element::Id;
use smithay::backend::renderer::element::Kind;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::utils::{Physical, Rectangle};

use super::{Captures, Extent, Request, Subject};
use crate::config::Color;
use crate::shell::WindowId;
use crate::state::Aura;

/// For how long a program has to go on before it counts.
const LASTING: Duration = Duration::from_secs(1);
/// How long it may make a pause without having stopped.
const PAUSE: Duration = Duration::from_secs(2);
/// How often to look whether that has changed while there is no other reason to.
const LOOK: Duration = Duration::from_millis(500);
/// How fast a frame comes and goes, per second.
const SPEED: f64 = 12.0;

/// When a program asked for pictures.
#[derive(Debug, Clone, Copy)]
struct Habit {
    first: Duration,
    last: Duration,
}

impl Habit {
    fn new(now: Duration) -> Self {
        let (first, last) = (now, now);
        Self { first, last }
    }

    fn is_over(&self, now: Duration) -> bool {
        now.saturating_sub(self.last) > PAUSE
    }

    /// Has to be called when it asks, when it gets a picture, and while it waits for one.
    fn go_on(&mut self, now: Duration) {
        match self.is_over(now) {
            true => *self = Self::new(now),
            false => self.last = now,
        }
    }

    fn is_lasting(&self, now: Duration) -> bool {
        !self.is_over(now) && self.last.saturating_sub(self.first) >= LASTING
    }
}

#[derive(Debug)]
struct Viewer {
    client: ClientId,
    extent: Extent,
    seen: Seen,
    habit: Habit,
    /// Whether it gets the next picture as soon as there is something new.
    is_waiting: bool,
}

impl Viewer {
    /// Whether it still waits for an answer to this.
    fn has_asked(&self, request: &Request) -> bool {
        request.view.subject == self.seen.subject
            && request
                .frame
                .client()
                .is_some_and(|client| client == self.client)
    }
}

/// What a program sees, in physical px.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    subject: Subject,
    area: Rectangle<i32, Physical>,
}

/// The frame around what somebody sees of a screen.
#[derive(Debug)]
struct Mark {
    seen: Seen,
    sides: [Id; 4],
    /// From 0 to 1.
    presence: f64,
}

#[derive(Debug, Default)]
pub struct Audience {
    viewers: Vec<Viewer>,
    /// What those see who go on.
    seen: Vec<Seen>,
    marks: Vec<Mark>,
    /// Whether there is a timer to look again.
    is_checked: bool,
}

impl Audience {
    /// Has to be called when a program asks for a picture and when it gets one.
    pub(super) fn note(&mut self, request: &Request, now: Duration) {
        let Some(client) = request.frame.client() else {
            return;
        };
        let view = &request.view;
        match (self.viewers.iter_mut()).find(|viewer| viewer.has_asked(request)) {
            Some(viewer) => {
                viewer.habit.go_on(now);
                // Somebody may look at one part after the other.
                viewer.seen.area = match viewer.extent == view.extent {
                    true => viewer.seen.area.merge(view.area),
                    false => view.area,
                };
                viewer.extent = view.extent;
            }
            None => self.viewers.push(Viewer {
                client,
                extent: view.extent,
                seen: Seen {
                    subject: view.subject.clone(),
                    area: view.area,
                },
                habit: Habit::new(now),
                is_waiting: false,
            }),
        }
    }

    pub(super) fn forget(&mut self, subject: &Subject) {
        self.viewers
            .retain(|viewer| viewer.seen.subject != *subject);
        self.marks.retain(|mark| mark.seen.subject != *subject);
    }

    /// Lets the frames come and go. Returns whether one is still about to.
    pub fn animate(&mut self, dt: f64) -> bool {
        for seen in &self.seen {
            let is_marked = self.marks.iter().any(|mark| mark.seen == *seen);
            if matches!(seen.subject, Subject::Screen(_)) && !is_marked {
                self.marks.push(Mark {
                    seen: seen.clone(),
                    sides: std::array::from_fn(|_| Id::new()),
                    presence: 0.0,
                });
            }
        }
        let mut moves = false;
        self.marks.retain_mut(|mark| {
            let target = f64::from(u8::from(self.seen.contains(&mark.seen)));
            mark.presence += (target - mark.presence) * (1.0 - (-SPEED * dt).exp());
            if (target - mark.presence).abs() < 0.01 {
                mark.presence = target;
            }
            moves |= mark.presence != target;
            mark.presence > 0.0 || target > 0.0
        });
        moves
    }

    /// The frames on an output, `width` px wide.
    pub fn frames(
        &self,
        output: &Output,
        width: i32,
        color: Color,
    ) -> Vec<SolidColorRenderElement> {
        let is_here =
            |mark: &&Mark| matches!(&mark.seen.subject, Subject::Screen(it) if it == output);
        let mut elements = Vec::new();
        for mark in self.marks.iter().filter(is_here) {
            let [r, g, b, a] = color.0;
            let alpha = a * mark.presence as f32;
            // The colour counts as a version, because it is all that ever changes.
            let version = [r, g, b, alpha].map(|part| (part * 255.0).round() as u8);
            let version = u32::from_ne_bytes(version) as usize;
            for (id, side) in mark.sides.iter().zip(sides(mark.seen.area, width)) {
                let color = [r, g, b, alpha];
                elements.push(SolidColorRenderElement::new(
                    id.clone(),
                    side,
                    version,
                    color,
                    Kind::Unspecified,
                ));
            }
        }
        elements
    }
}

/// The four sides of a frame inside of an area. No pixel belongs to two of them.
fn sides(area: Rectangle<i32, Physical>, width: i32) -> [Rectangle<i32, Physical>; 4] {
    let (x, y, w, h) = (area.loc.x, area.loc.y, area.size.w, area.size.h);
    let width = width.min(w / 2).min(h / 2);
    let between = h - 2 * width;
    [
        Rectangle::new((x, y).into(), (w, width).into()),
        Rectangle::new((x, y + h - width).into(), (w, width).into()),
        Rectangle::new((x, y + width).into(), (width, between).into()),
        Rectangle::new((x + w - width, y + width).into(), (width, between).into()),
    ]
}

impl Captures {
    /// Whether a program goes on looking at this screen, or at a part of it.
    pub fn is_screen_seen(&self, output: &Output) -> bool {
        let is_it = |seen: &Seen| matches!(&seen.subject, Subject::Screen(it) if it == output);
        self.audience.seen.iter().any(is_it)
    }

    /// Whether a program goes on looking at this window by itself.
    pub fn is_window_seen(&self, id: WindowId) -> bool {
        (self.audience.seen.iter()).any(|seen| seen.subject == Subject::Window(id))
    }
}

impl Aura {
    /// Finds out who still looks. Runs after every batch of events.
    pub fn check_audience(&mut self) {
        let now = Duration::from(self.clock.now());
        let Captures {
            waiting, audience, ..
        } = &mut self.captures;
        for viewer in &mut audience.viewers {
            viewer.is_waiting = waiting.iter().any(|request| viewer.has_asked(request));
            if viewer.is_waiting {
                viewer.habit.last = now;
            }
        }
        let display = self.display.backend_handle();
        let is_there = |client: &ClientId| display.get_client_data(client.clone()).is_ok();
        (audience.viewers).retain(|viewer| !viewer.habit.is_over(now) && is_there(&viewer.client));
        let mut seen: Vec<Seen> = Vec::new();
        for viewer in &audience.viewers {
            if viewer.habit.is_lasting(now) && !seen.contains(&viewer.seen) {
                seen.push(viewer.seen.clone());
            }
        }
        if seen != audience.seen {
            audience.seen = seen;
            self.needs_redraw = true;
        }

        // Whoever waits and is known to go on does so until something happens.
        let is_settled = |viewer: &Viewer| viewer.is_waiting && viewer.habit.is_lasting(now);
        if audience.is_checked || audience.viewers.iter().all(is_settled) {
            return;
        }
        let timer = Timer::from_duration(LOOK);
        let source = (self.event_loop).insert_source(timer, |_, _, state: &mut Aura| {
            state.captures.audience.is_checked = false;
            TimeoutAction::Drop
        });
        self.captures.audience.is_checked = source.is_ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn a_single_picture_is_nothing_to_worry_about() {
        let mut habit = Habit::new(ms(5000));
        habit.go_on(ms(5030));
        for now in (5030..9000).step_by(100) {
            assert!(!habit.is_lasting(ms(now)), "{now}");
        }
        assert!(habit.is_over(ms(7100)));
        // Neither is another one some time later.
        habit.go_on(ms(9000));
        assert!(!habit.is_lasting(ms(9000)));
    }

    #[test]
    fn one_after_the_other_is_until_they_stop() {
        let mut habit = Habit::new(ms(0));
        for now in (0..=3000).step_by(500) {
            habit.go_on(ms(now));
            assert_eq!(habit.is_lasting(ms(now)), now >= 1000, "{now}");
        }
        assert!(habit.is_lasting(ms(4900)));
        assert!(!habit.is_lasting(ms(5100)));
    }

    #[test]
    fn a_frame_covers_every_pixel_at_the_edge_once() {
        let area = Rectangle::new((10, 20).into(), (30, 12).into());
        for width in [1, 3, 6, 50] {
            let sides = sides(area, width);
            let count = |x, y| sides.iter().filter(|side| side.contains((x, y))).count();
            for x in 0..60 {
                for y in 0..60 {
                    let depth = (x - 10).min(39 - x).min(y - 20).min(31 - y);
                    let expected = usize::from((0..width.min(6)).contains(&depth));
                    assert_eq!(count(x, y), expected, "{x} {y} {width}");
                }
            }
        }
    }
}
