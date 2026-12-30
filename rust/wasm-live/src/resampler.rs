// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! A streaming resampler to 16 kHz: a Kaiser-windowed sinc, stored once per
//! position an output sample can have between two input samples.

use std::f64::consts::PI;

const OUTPUT_HZ: u32 = 16_000;
const PASS_HZ: f64 = 6_600.0;
const STOP_DB: f64 = 90.0;
const MAX_PHASES: u32 = 640;

/// Resamples one channel.
pub struct Resampler {
    filter: Vec<f32>,
    taps: usize,
    phases: usize,
    step: usize,
    history: Vec<f32>,
    position: usize,
}

fn bessel_i0(x: f64) -> f64 {
    let (mut term, mut sum, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

fn greatest_common_divisor(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        greatest_common_divisor(b, a % b)
    }
}

struct Sinc {
    cutoff: f64,
    beta: f64,
    half_length: f64,
}

impl Sinc {
    fn at(&self, t: f64) -> f64 {
        let inside = (1.0 - (t / self.half_length).powi(2)).max(0.0);
        let window = bessel_i0(self.beta * inside.sqrt());
        let angle = 2.0 * PI * self.cutoff;
        window
            * if t == 0.0 {
                angle
            } else {
                (angle * t).sin() / t
            }
    }
}

#[expect(clippy::cast_possible_truncation, reason = "the filter is 32-bit")]
fn normalized(weights: &[f64]) -> impl Iterator<Item = f32> + '_ {
    let sum: f64 = weights.iter().sum();
    weights.iter().map(move |w| (w / sum) as f32)
}

impl Resampler {
    /// From `input_hz` to 16 kHz, or `None` for rates below 16 kHz and
    /// rates without a small common divisor with it.
    #[must_use]
    pub fn new(input_hz: u32) -> Option<Resampler> {
        if input_hz < OUTPUT_HZ {
            return None;
        }
        let divisor = greatest_common_divisor(input_hz, OUTPUT_HZ);
        let phases = OUTPUT_HZ / divisor;
        if phases > MAX_PHASES {
            return None;
        }
        let input = f64::from(input_hz);
        let stop = f64::from(OUTPUT_HZ) / 2.0;
        let transition = (stop - PASS_HZ) / input;
        let half = ((STOP_DB - 8.0) / (2.285 * 2.0 * PI * transition) / 2.0).ceil();
        let sinc = Sinc {
            cutoff: stop / input - transition / 2.0,
            beta: 0.1102 * (STOP_DB - 8.7),
            half_length: half,
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a few hundred taps"
        )]
        let half = half as u32;
        let mut filter = Vec::with_capacity((phases * 2 * half) as usize);
        let mut row = Vec::with_capacity(2 * half as usize);
        for phase in 0..phases {
            let shift = f64::from(half) - 1.0 + f64::from(phase) / f64::from(phases);
            row.clear();
            row.extend((0..2 * half).map(|tap| sinc.at(f64::from(tap) - shift)));
            filter.extend(normalized(&row));
        }
        let taps = 2 * half as usize;
        let mut history = Vec::with_capacity(taps * 4);
        history.resize(taps / 2 - 1, 0.0);
        Some(Resampler {
            filter,
            taps,
            phases: phases as usize,
            step: (input_hz / divisor) as usize,
            history,
            position: 0,
        })
    }

    /// Adds samples and passes on every output sample they complete.
    pub fn push(&mut self, samples: &[f32], mut on_sample: impl FnMut(f32)) {
        for part in samples.chunks(self.taps) {
            self.history.extend_from_slice(part);
            let mut start = self.position / self.phases;
            while let Some(heard) = self.history.get(start..start + self.taps) {
                let row = self.position % self.phases * self.taps;
                on_sample(dot(heard, &self.filter[row..row + self.taps]));
                self.position += self.step;
                start = self.position / self.phases;
            }
            let done = start.min(self.history.len());
            self.history.drain(..done);
            self.position -= done * self.phases;
        }
    }
}

const LANES: usize = 4;

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a, a_rest) = a.as_chunks::<LANES>();
    let (b, b_rest) = b.as_chunks::<LANES>();
    let mut sums = [0.0; LANES];
    for (a, b) in a.iter().zip(b) {
        for lane in 0..LANES {
            sums[lane] += a[lane] * b[lane];
        }
    }
    let rest = a_rest.iter().zip(b_rest).map(|(a, b)| a * b);
    sums.into_iter().chain(rest).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decibels_kept(input_hz: u32, tone_hz: f64) -> f64 {
        let mut resampler = Resampler::new(input_hz).expect("a common rate");
        let tone = |i: u32| (2.0 * PI * tone_hz * f64::from(i) / f64::from(input_hz)).sin();
        #[expect(clippy::cast_possible_truncation, reason = "test audio")]
        let samples: Vec<f32> = (0..input_hz).map(|i| tone(i) as f32).collect();
        let mut heard = Vec::new();
        resampler.push(&samples, |s| heard.push(f64::from(s)));
        let steady = &heard[1000..15_000];
        let power = steady.iter().map(|s| s * s).sum::<f64>() / 14_000.0;
        10.0 * (power * 2.0).log10()
    }

    #[test]
    fn keeps_what_olaf_listens_to_and_removes_what_would_fold_back() {
        for rate in [44_100, 48_000, 96_000] {
            for tone in [100.0, 1_000.0, 4_000.0, 6_500.0] {
                let kept = decibels_kept(rate, tone);
                assert!(kept.abs() < 0.1, "{rate} Hz, {tone} Hz: {kept} dB");
            }
            for tone in [8_100.0, 10_000.0, 15_000.0, 20_000.0] {
                let kept = decibels_kept(rate, tone);
                assert!(kept < -85.0, "{rate} Hz, {tone} Hz: {kept} dB");
            }
        }
    }

    #[test]
    fn the_size_of_the_parts_does_not_matter() {
        let samples: Vec<f32> = (0..9_000_u16).map(|i| f32::from(i % 97) / 97.0).collect();
        let resample = |part: usize| {
            let (mut resampler, mut heard) = (Resampler::new(44_100).expect("a rate"), vec![]);
            for part in samples.chunks(part) {
                resampler.push(part, |s| heard.push(s));
            }
            heard
        };
        let whole = resample(9_000);
        assert_eq!(whole, resample(128));
        assert_eq!(whole, resample(1));
    }

    #[test]
    fn refuses_rates_it_would_need_a_huge_filter_for() {
        assert!(Resampler::new(8_000).is_none());
        assert!(Resampler::new(44_101).is_none());
    }
}
