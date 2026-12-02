//! Voice changer presets, run on the processed mic so everyone (and the mic
//! test) hears them.

use std::f32::consts::TAU;

use serde::{Deserialize, Serialize};

use crate::{FRAME, RATE};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceEffect {
    #[default]
    None,
    Deep,
    Chipmunk,
    Robot,
    Radio,
    Cave,
    Giant,
}

impl VoiceEffect {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::Deep,
        Self::Chipmunk,
        Self::Robot,
        Self::Radio,
        Self::Cave,
        Self::Giant,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Deep => "Deep",
            Self::Chipmunk => "Chipmunk",
            Self::Robot => "Robot",
            Self::Radio => "Radio",
            Self::Cave => "Cave",
            Self::Giant => "Giant",
        }
    }
}

/// The state for one effect; rebuilt when the effect changes.
pub(crate) struct Changer {
    pub(crate) effect: VoiceEffect,
    shifter: Shifter,
    reverb: Reverb,
    phase: f32,
    hp: [OnePole; 2],
    lp: [OnePole; 2],
}

impl Changer {
    pub(crate) fn new(effect: VoiceEffect) -> Self {
        let ratio = match effect {
            VoiceEffect::Deep => 0.75,
            VoiceEffect::Chipmunk => 1.6,
            VoiceEffect::Giant => 0.6,
            _ => 1.0,
        };
        Self {
            effect,
            shifter: Shifter::new(ratio),
            reverb: Reverb::new(if effect == VoiceEffect::Giant {
                0.7
            } else {
                0.84
            }),
            phase: 0.0,
            hp: [OnePole::new(300.0); 2],
            lp: [OnePole::new(3000.0); 2],
        }
    }

    pub(crate) fn process(&mut self, frame: &mut [i16; FRAME]) {
        for s in frame.iter_mut() {
            let x = f32::from(*s) / 32768.0;
            let y = match self.effect {
                VoiceEffect::None => x,
                VoiceEffect::Deep | VoiceEffect::Chipmunk => self.shifter.next(x),
                VoiceEffect::Robot => {
                    self.phase = (self.phase + 50.0 / RATE as f32) % 1.0;
                    x * (TAU * self.phase).sin() * 1.6
                }
                VoiceEffect::Radio => {
                    let mut y = x;
                    for (hp, lp) in self.hp.iter_mut().zip(&mut self.lp) {
                        y -= hp.next(y);
                        y = lp.next(y);
                    }
                    (y * 6.0).tanh() * 0.6
                }
                VoiceEffect::Cave => x * 0.7 + self.reverb.next(x) * 0.45,
                VoiceEffect::Giant => {
                    let y = (self.shifter.next(x) * 3.0).tanh() * 0.7;
                    y + self.reverb.next(y) * 0.3
                }
            };
            *s = (y * 32768.0).clamp(-32768.0, 32767.0) as i16;
        }
    }
}

/// A delay line read by two heads sliding at `1 - ratio` samples per sample,
/// half a window apart and crossfaded so each one's jump back is silent.
struct Shifter {
    buf: Vec<f32>,
    write: usize,
    ratio: f32,
    phase: f32,
}

/// ~43 ms: long enough for low voices, short enough not to lag.
const WINDOW: f32 = 2048.0;

impl Shifter {
    fn new(ratio: f32) -> Self {
        Self {
            buf: vec![0.0; 4096],
            write: 0,
            ratio,
            phase: 0.0,
        }
    }

    fn next(&mut self, x: f32) -> f32 {
        let n = self.buf.len();
        self.buf[self.write] = x;
        self.phase = (self.phase + (1.0 - self.ratio) / WINDOW).rem_euclid(1.0);
        let mut y = 0.0;
        for p in [self.phase, (self.phase + 0.5) % 1.0] {
            let delay = p * WINDOW;
            let pos = self.write as f32 + n as f32 - delay;
            let (i, frac) = (pos as usize, pos.fract());
            let tap = self.buf[i % n] * (1.0 - frac) + self.buf[(i + 1) % n] * frac;
            y += tap * (1.0 - (2.0 * p - 1.0).abs());
        }
        self.write = (self.write + 1) % n;
        y
    }
}

/// Far below an i16 step, far above `f32::MIN_POSITIVE`.
const DENORMAL: f32 = 1e-20;

/// Four parallel feedback combs (Schroeder), tunings from Freeverb.
struct Reverb {
    combs: [(Vec<f32>, usize); 4],
    feedback: f32,
}

impl Reverb {
    fn new(feedback: f32) -> Self {
        let comb = |len: usize| (vec![0.0; len * RATE as usize / 44_100], 0);
        Self {
            combs: [comb(1557), comb(1617), comb(1491), comb(1422)],
            feedback,
        }
    }

    fn next(&mut self, x: f32) -> f32 {
        let mut y = 0.0;
        for (buf, i) in &mut self.combs {
            let out = buf[*i];
            // DENORMAL keeps a decaying tail out of slow subnormal floats.
            buf[*i] = x + out * self.feedback + DENORMAL;
            *i = (*i + 1) % buf.len();
            y += out;
        }
        y / 4.0
    }
}

/// A one-pole low-pass; `x - lp(x)` is the matching high-pass.
#[derive(Clone, Copy)]
struct OnePole {
    a: f32,
    z: f32,
}

impl OnePole {
    fn new(cutoff: f32) -> Self {
        Self {
            a: 1.0 - (-TAU * cutoff / RATE as f32).exp(),
            z: 0.0,
        }
    }

    fn next(&mut self, x: f32) -> f32 {
        self.z += self.a * (x - self.z) + DENORMAL;
        self.z
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One second of a 200 Hz sine through `effect`, after a second to settle.
    fn run(effect: VoiceEffect) -> Vec<i16> {
        let mut c = Changer::new(effect);
        let mut out = Vec::new();
        for f in 0..200 {
            let mut frame = [0i16; FRAME];
            for (k, s) in frame.iter_mut().enumerate() {
                let t = (f * FRAME + k) as f32 / RATE as f32;
                *s = ((TAU * 200.0 * t).sin() * 8000.0) as i16;
            }
            c.process(&mut frame);
            if f >= 100 {
                out.extend(frame);
            }
        }
        out
    }

    fn hz(samples: &[i16]) -> f32 {
        let ups = samples.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        ups as f32 * RATE as f32 / samples.len() as f32
    }

    #[test]
    fn pitch_presets_shift_the_pitch() {
        for (effect, want) in [(VoiceEffect::Deep, 150.0), (VoiceEffect::Chipmunk, 320.0)] {
            let got = hz(&run(effect));
            assert!((got - want).abs() < want * 0.1, "{effect:?}: {got} Hz");
        }
        assert!((hz(&run(VoiceEffect::None)) - 200.0).abs() < 2.0);
    }

    #[test]
    fn every_preset_makes_sound_and_keeps_silence_silent() {
        for effect in VoiceEffect::ALL {
            let loud = run(effect).iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!(loud > 1000, "{effect:?} is silent");
            let mut c = Changer::new(effect);
            let mut frame = [0i16; FRAME];
            c.process(&mut frame);
            assert_eq!(frame, [0; FRAME], "{effect:?}");
        }
    }
}
