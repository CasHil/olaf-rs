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

//! Streaming FFT front end (`olaf_spectral_frontend.c`, FFT grid only).
//!
//! Samples are fed one hop at a time. Each frame is the power spectrum of the
//! last 1024 samples, Hamming windowed, computed with [`crate::pffft`], a
//! bit-exact port of the PFFFT library the C version uses.

use alloc::{vec, vec::Vec};

use crate::cast::ToF32;
use crate::pffft::{Pffft, V4};
use crate::window::HAMMING_1024;

const FFT_SIZE: usize = 1024;

#[derive(PartialEq)]
enum Stage {
    Unprimed,
    Running,
    Finished,
}

#[allow(
    clippy::inline_always,
    reason = "AVX2 only reaches it when inlined: https://rust-lang.github.io/rust-clippy/master/index.html#inline_always"
)]
#[inline(always)]
fn power_of_four_bins(a: V4, b: V4) -> V4 {
    let (re, im) = V4::uninterleave2(a, b);
    re * re + im * im
}

/// Per-stream analysis state.
pub struct Spectral {
    hop: usize,
    amplitude: bool,
    flushed: bool,
    fft: Pffft,
    /// The last `FFT_SIZE` samples are `history[start..start + FFT_SIZE]`.
    /// The slack behind them lets the window slide without moving samples
    /// on every hop.
    history: Vec<f32>,
    start: usize,
    scalar_input: Vec<f32>,
    scalar_output: Vec<f32>,
    power: [f32; FFT_SIZE / 2],
    pending: Vec<f32>,
    offset: usize,
    count: usize,
    stage: Stage,
}

impl Spectral {
    /// A new FFT front end with the given hop. Returns `None` for a hop that is
    /// zero or longer than the FFT.
    #[must_use]
    pub fn new(hop: usize, sqrt_magnitude: bool) -> Option<Spectral> {
        if hop == 0 || hop > FFT_SIZE {
            return None;
        }
        let fft = Pffft::new(FFT_SIZE)?;
        let scalar_len = if fft.is_scalar() { FFT_SIZE } else { 0 };
        Some(Spectral {
            hop,
            amplitude: sqrt_magnitude,
            flushed: false,
            fft,
            history: vec![0.0; 2 * FFT_SIZE],
            start: 0,
            scalar_input: vec![0.0; scalar_len],
            scalar_output: vec![0.0; scalar_len],
            power: [0.0; FFT_SIZE / 2],
            pending: vec![0.0; hop],
            offset: 0,
            count: 0,
            stage: Stage::Unprimed,
        })
    }

    /// Appends fresh samples. Returns false after a flush, like the C version.
    pub fn feed(&mut self, samples: &[f32]) -> bool {
        if samples.is_empty() {
            return true;
        }
        if self.flushed {
            return false;
        }
        if self.offset != 0 && self.count != 0 {
            self.pending
                .copy_within(self.offset..self.offset + self.count, 0);
        }
        self.offset = 0;
        let need = self.count + samples.len();
        if self.pending.len() < need {
            self.pending.resize(need, 0.0);
        }
        self.pending[self.count..need].copy_from_slice(samples);
        self.count = need;
        true
    }

    fn shift(&mut self) {
        let hop = self.hop;
        let overlap = FFT_SIZE - hop;
        let take = self.count.min(hop);
        if self.start + hop + FFT_SIZE > self.history.len() {
            self.history
                .copy_within(self.start + hop..self.start + FFT_SIZE, 0);
            self.start = 0;
        } else {
            self.start += hop;
        }
        let window = &mut self.history[self.start..self.start + FFT_SIZE];
        window[overlap..overlap + take]
            .copy_from_slice(&self.pending[self.offset..self.offset + take]);
        window[overlap + take..].fill(0.0);
        self.offset += take;
        self.count -= take;
    }

    /// The next power spectrum, or `None` when more input (or a flush) is needed.
    #[expect(
        clippy::should_implement_trait,
        reason = "lends a borrow of self, which Iterator can't"
    )]
    pub fn next(&mut self) -> Option<&[f32; FFT_SIZE / 2]> {
        #[cfg(all(feature = "std", target_arch = "x86_64"))]
        if crate::cpu::avx2() {
            // SAFETY: the CPU has AVX2.
            return unsafe { self.next_avx2() };
        }
        self.next_body()
    }

    /// [`Self::next`] compiled for AVX2 (VEX encodings, eight-lane loops);
    /// the same IEEE operations, so the same results.
    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    #[target_feature(enable = "avx2")]
    unsafe fn next_avx2(&mut self) -> Option<&[f32; FFT_SIZE / 2]> {
        self.next_body()
    }

    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    fn next_body(&mut self) -> Option<&[f32; FFT_SIZE / 2]> {
        if self.stage == Stage::Finished {
            return None;
        }
        // v3.4 primes with one complete hop. An exact multiple of the hop ends
        // with a final zero-filled read, yielding floor(samples / hop) frames.
        if self.stage == Stage::Unprimed {
            if self.count < self.hop {
                return None;
            }
            self.shift();
            self.stage = Stage::Running;
        }
        if self.count < self.hop {
            if !self.flushed {
                return None;
            }
            self.stage = Stage::Finished;
        }
        self.shift();
        let frame = &self.history[self.start..self.start + FFT_SIZE];
        if self.fft.is_scalar() {
            for ((x, s), w) in self.scalar_input.iter_mut().zip(frame).zip(&HAMMING_1024) {
                *x = s * w;
            }
            self.fft
                .forward(&self.scalar_input, &mut self.scalar_output);
            for (p, c) in self
                .power
                .chunks_exact_mut(4)
                .zip(self.scalar_output.chunks_exact(8))
            {
                power_of_four_bins(V4::load(&c[..4]), V4::load(&c[4..])).store(p);
            }
        } else {
            let bins = self.fft.forward_windowed(frame, &HAMMING_1024);
            for (p, c) in self.power.chunks_exact_mut(4).zip(bins.chunks_exact(2)) {
                power_of_four_bins(c[0], c[1]).store(p);
            }
        }
        if self.amplitude {
            for p in &mut self.power {
                *p = crate::math::sqrt(f64::from(*p)).to_f32();
            }
        }
        Some(&self.power)
    }

    /// Signals the end of input.
    pub fn flush(&mut self) {
        self.flushed = true;
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    reason = "small test data, exact expected values"
)]
mod tests {
    use super::*;

    /// Frames from `samples` (fed in hops, then flushed); at most `limit`.
    fn frames(sqrt_magnitude: bool, samples: &[f32], limit: usize) -> Vec<Vec<f32>> {
        let mut s = Spectral::new(256, sqrt_magnitude).unwrap();
        let mut out = Vec::new();
        for hop in samples.chunks(256) {
            assert!(s.feed(hop));
            while let Some(p) = s.next() {
                out.push(p.to_vec());
                assert!(out.len() <= limit, "too many frames");
            }
        }
        s.flush();
        assert!(!s.feed(&[1.0]), "feeding after a flush fails");
        while let Some(p) = s.next() {
            out.push(p.to_vec());
            assert!(out.len() <= limit, "too many frames");
        }
        out
    }

    fn slides_like_a_shifted_array(hop: usize) {
        let mut s = Spectral::new(hop, false).unwrap();
        let samples: Vec<f32> = (0..hop * 40).map(|i| i as f32).collect();
        assert!(s.feed(&samples));
        let mut window = [0f32; FFT_SIZE];
        let mut start = 0;
        let mut fed = 0;
        for _ in 0..45 {
            s.shift();
            window.copy_within(hop.., 0);
            for w in &mut window[FFT_SIZE - hop..] {
                *w = samples.get(fed).copied().unwrap_or(0.0);
                fed += 1;
            }
            start = if start + hop + FFT_SIZE > 2 * FFT_SIZE {
                0
            } else {
                start + hop
            };
            assert_eq!(s.start, start, "hop {hop}");
            assert_eq!(s.history[s.start..s.start + FFT_SIZE], window, "hop {hop}");
        }
    }

    /// The window slides through its buffer and only moves samples when
    /// the next hop would run past the end, for hops that divide the FFT
    /// size and hops that don't.
    #[test]
    fn window_slides_like_a_shifted_array() {
        crate::test_util::time_limited(|| {
            for hop in [128, 300, 1000, 1024] {
                slides_like_a_shifted_array(hop);
            }
        });
    }

    fn assert_copies_agree(sqrt_magnitude: bool) {
        let samples: Vec<f32> = (0..4000)
            .map(|i| ((i * 7919 % 1013) as f32 - 506.0) / 300.0)
            .collect();
        let mut fast = Spectral::new(300, sqrt_magnitude).unwrap();
        let mut plain = Spectral::new(300, sqrt_magnitude).unwrap();
        assert!(fast.feed(&samples) && plain.feed(&samples));
        fast.flush();
        plain.flush();
        let mut n = 0;
        while let Some(a) = fast.next() {
            let a = a.map(f32::to_bits);
            let b = plain.next_body().expect("same frame count");
            assert_eq!(a, b.map(f32::to_bits), "frame {n}");
            n += 1;
            assert!(n < 30, "too many frames");
        }
        assert!(plain.next_body().is_none());
        assert!(n > 10);
    }

    /// `next` (the AVX2 copy on CPUs that have it) and the baseline copy
    /// give the same bits.
    #[test]
    fn dispatched_and_baseline_frames_agree() {
        crate::test_util::time_limited(|| {
            for sqrt_magnitude in [false, true] {
                assert_copies_agree(sqrt_magnitude);
            }
        });
    }

    #[test]
    fn one_frame_per_hop_and_amplitudes_are_roots() {
        crate::test_util::time_limited(|| {
            let samples: Vec<f32> = (0..2048)
                .map(|i| ((i * 37 % 101) as f32 - 50.0) / 64.0)
                .collect();
            let power = frames(false, &samples, 8);
            let amplitude = frames(true, &samples, 8);
            assert_eq!(power.len(), 8);
            assert_eq!(amplitude.len(), 8);
            for (p, a) in power.iter().flatten().zip(amplitude.iter().flatten()) {
                assert_eq!(a.to_bits(), (f64::from(*p).sqrt() as f32).to_bits());
            }
            assert!(power.iter().flatten().any(|&p| p > 1.0));
        });
    }
}
