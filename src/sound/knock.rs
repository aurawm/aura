//! What an impact sounds like.
//!
//! A window is a skin stretched over a frame of its own size, so it rings in the
//! tones such a skin has: the larger the deeper, and a long one differently than
//! a square one. A harder hit is louder and brighter, and tightens the skin, which
//! makes the tone fall. On top of that comes the noise of the contact itself.

use std::f64::consts::{FRAC_PI_2, TAU};

use crate::config;
use crate::geom::Vec2;

/// In Hz.
pub const RATE: u32 = 48_000;

/// The speed of an impact, in px/s, from which on it does not get any louder.
const LOUDEST: f64 = 7_300.0;
/// How many tones there are along each side.
const TONES: i32 = 8;
/// How much weaker a tone is the higher it is, as a power, after the softest and
/// after the hardest hit on the hardest surface.
const DULL: f64 = -2.6;
const BRIGHT: f64 = -0.6;
/// A tone is over, in terms of its share of the volume at the start.
const SILENCE: f64 = 0.001;
/// How far the hardest hit bends a tone up, and how long that lasts, in seconds.
const BEND: f64 = 0.6;
const BEND_TIME: f64 = 0.018;
/// Seconds until a sound has its full volume. Anything faster is a click.
const ATTACK: f64 = 0.0008;
/// How loud the contact is next to the tones, and how long it lasts, in seconds.
const CONTACT: f64 = 0.7;
const CONTACT_TIME: f64 = 0.005;
/// How far the hardest hit goes beyond what can be played, which rounds it off.
const DRIVE: f64 = 3.5;
/// How far to the side a sound goes, of what is possible.
const WIDTH: f64 = 0.6;

/// One window hitting something.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knock {
    /// Speed lost, in px/s.
    pub speed: f64,
    /// Relative to the screen.
    pub size: Vec2,
    /// The width of the screen divided by its height.
    pub aspect: f64,
    /// From 0 on the left to 1 on the right.
    pub place: f64,
}

impl Knock {
    pub fn sound(&self, style: &config::Sound) -> Ringing {
        let limit = |value: f64, min: f64, max: f64| match value.is_finite() {
            true => value.clamp(min, max),
            false => min,
        };
        // Ears hear ratios, so even a gentle landing has to count for something.
        let force = (limit(self.speed, 0.0, LOUDEST) / LOUDEST).sqrt();
        let &config::Sound {
            volume,
            pitch,
            length,
            hardness,
        } = style;
        let brightness = hardness * (0.4 + 0.6 * force);

        let aspect = limit(self.aspect, 0.1, 10.0);
        let w = limit(self.size.x, 0.05, 1.0) * aspect;
        let h = limit(self.size.y, 0.05, 1.0);
        let deepest = (1.0 / aspect).hypot(1.0);
        let mut tones: Vec<_> = (1..=TONES)
            .flat_map(|m| (1..=TONES).map(move |n| (f64::from(m), f64::from(n))))
            .map(|(m, n)| {
                let tone = (m / w).hypot(n / h);
                let height = tone / (1.0 / w).hypot(1.0 / h);
                Tone {
                    frequency: pitch * tone / deepest,
                    share: height.powf(DULL + (BRIGHT - DULL) * brightness),
                    decay: (SILENCE.ln() * height.sqrt() / length / f64::from(RATE)).exp(),
                }
            })
            .filter(|tone| tone.frequency < f64::from(RATE) / 3.0)
            .collect();
        let total: f64 = tones.iter().map(|tone| tone.share).sum();
        for tone in &mut tones {
            tone.share /= total;
        }

        let side = 0.5 + (limit(self.place, 0.0, 1.0) - 0.5) * WIDTH;
        let (right, left) = (side * FRAC_PI_2).sin_cos();
        let muffled = -TAU * (300.0 + 6_000.0 * brightness) / f64::from(RATE);
        Ringing {
            tones,
            bend: BEND * force,
            drive: DRIVE * force.powf(1.5),
            sides: [left * volume, right * volume],
            clarity: 1.0 - muffled.exp(),
            noise: 0.0,
            seed: 0x9e37_79b9,
            played: 0,
            samples: (length * f64::from(RATE)) as u32,
        }
    }
}

#[derive(Debug, Clone)]
struct Tone {
    /// In Hz.
    frequency: f64,
    /// Of the volume, right now.
    share: f64,
    /// What is left of it after one sample.
    decay: f64,
}

/// The sound of an impact: the samples for the left and the right side. They are
/// worked out only when they are needed, so that even a long one starts at once.
#[derive(Debug, Clone)]
pub struct Ringing {
    tones: Vec<Tone>,
    bend: f64,
    drive: f64,
    sides: [f64; 2],
    /// How much of the noise gets through. A soft surface muffles it.
    clarity: f64,
    noise: f64,
    seed: u32,
    played: u32,
    samples: u32,
}

impl Iterator for Ringing {
    type Item = [f32; 2];

    fn next(&mut self) -> Option<[f32; 2]> {
        if self.played == self.samples {
            return None;
        }
        let t = f64::from(self.played) / f64::from(RATE);
        self.played += 1;

        let bent = t + self.bend * BEND_TIME * (1.0 - (-t / BEND_TIME).exp());
        let mut ringing = 0.0;
        for tone in &mut self.tones {
            ringing += tone.share * (TAU * tone.frequency * bent).sin();
            tone.share *= tone.decay;
        }

        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let white = f64::from(self.seed) / f64::from(u32::MAX) * 2.0 - 1.0;
        self.noise += (white - self.noise) * self.clarity;
        let contact = CONTACT * self.noise * (-t / CONTACT_TIME).exp();

        let sample = (ringing + contact) * (1.0 - (-t / ATTACK).exp());
        let sample = (self.drive * sample).tanh();
        Some(self.sides.map(|side| (sample * side) as f32))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = (self.samples - self.played) as usize;
        (left, Some(left))
    }
}

impl ExactSizeIterator for Ringing {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vec2;

    const HALF: Knock = Knock {
        speed: 1_600.0,
        size: Vec2 { x: 0.5, y: 1.0 },
        aspect: 16.0 / 9.0,
        place: 0.5,
    };

    fn loudness(samples: &[[f32; 2]]) -> [f64; 2] {
        let sum = |side: usize| samples.iter().map(|s| f64::from(s[side]).powi(2)).sum();
        [0, 1].map(|side| f64::sqrt(sum(side)))
    }

    /// Where most of the sound is, in Hz.
    fn height(samples: &[[f32; 2]]) -> f64 {
        let strength = |frequency: f64| {
            let (mut re, mut im) = (0.0, 0.0);
            for (index, sample) in samples.iter().enumerate() {
                let angle = TAU * frequency * index as f64 / f64::from(RATE);
                re += f64::from(sample[0]) * angle.cos();
                im += f64::from(sample[0]) * angle.sin();
            }
            re.hypot(im)
        };
        let candidates = (0..160).map(|step| 40.0 * 1.03_f64.powi(step));
        candidates
            .max_by(|a, b| strength(*a).total_cmp(&strength(*b)))
            .unwrap()
    }

    #[test]
    fn harder_is_louder_and_larger_is_deeper() {
        let style = config::Sound::default();
        let soft = Knock {
            speed: 400.0,
            ..HALF
        };
        let [soft, hard] =
            [soft, HALF].map(|knock| loudness(&knock.sound(&style).collect::<Vec<_>>())[0]);
        assert!(hard > soft * 2.0, "{hard} and {soft}");

        let sizes = [
            vec2(1.0, 1.0),
            vec2(0.5, 1.0),
            vec2(0.5, 0.5),
            vec2(0.2, 0.2),
        ];
        let heights =
            sizes.map(|size| height(&Knock { size, ..HALF }.sound(&style).collect::<Vec<_>>()));
        assert!(heights.is_sorted_by(|a, b| a < b), "{heights:?}");
        assert!((80.0..130.0).contains(&heights[0]), "{heights:?}");
    }

    #[test]
    fn it_comes_from_where_the_window_is() {
        let style = config::Sound::default();
        let sides = |place| loudness(&Knock { place, ..HALF }.sound(&style).collect::<Vec<_>>());
        let ([left, right], middle) = (sides(0.0), sides(0.5));
        assert!(left > right * 1.5);
        assert!((middle[0] - middle[1]).abs() < 1e-6);
    }

    #[test]
    fn nothing_starts_or_ends_with_a_click() {
        for hardness in [0.0, 0.4, 1.0] {
            let style = config::Sound {
                volume: 1.0,
                hardness,
                ..config::Sound::default()
            };
            let loudest = Knock {
                speed: LOUDEST,
                ..HALF
            }
            .sound(&style)
            .collect::<Vec<_>>();
            let peak = loudest
                .iter()
                .flatten()
                .fold(0.0, |max: f32, s| max.max(s.abs()));
            assert!((0.3..=1.0).contains(&peak), "{peak} at {hardness}");
            assert!(loudest[0][0].abs() < 0.02);
            assert!(loudest[loudest.len() - 1][0].abs() < 0.002);
        }
    }

    #[test]
    fn nothing_can_break_it() {
        let style = |volume, pitch, length, hardness| config::Sound {
            volume,
            pitch,
            length,
            hardness,
        };
        let styles = [style(0.0, 20.0, 0.02, 0.0), style(1.0, 2_000.0, 3.0, 1.0)];
        let values = [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e-9, 1e9];
        for (style, value) in (styles.iter()).flat_map(|style| values.map(|value| (style, value))) {
            for size in [value, 1.0] {
                let knock = Knock {
                    speed: value,
                    size: vec2(size, 0.001),
                    aspect: 0.4,
                    place: value,
                };
                let samples = knock.sound(style).collect::<Vec<_>>();
                assert!(samples.iter().flatten().all(|s| s.abs() <= 2.0), "{value}");
            }
        }
    }
}
