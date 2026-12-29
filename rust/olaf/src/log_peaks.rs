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

//! Local power maxima on a logarithmic frequency axis (`olaf_log_peaks.c`).

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    reason = "conversions and exact comparisons follow the C code"
)]

use alloc::{vec, vec::Vec};

/// Windows up to this radius use direct passes, wider ones a monotone queue.
const DIRECT_RADIUS: usize = 16;

/// Per-stream peak detector (`Olaf_Log_Peaks`): a ring of the last `time`
/// frames and their frequency maxima.
pub struct LogPeaks {
    bins: usize,
    radius: usize,
    length: usize,
    before: usize,
    after: usize,
    indices: Vec<i64>,
    deque: Vec<usize>,
    power: Vec<f32>,
    maxima: Vec<f32>,
    threshold: f32,
    first: usize,
    pending: usize,
    past: usize,
    closed: bool,
}

/// Whether the deque's last value gives way to a new one. Giving way on
/// ties too would keep a later index with the same value, and only the
/// value of the window maximum is used.
fn dominated(back: f32, new: f32) -> bool {
    back < new
}

fn larger_of_two_numbers(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

fn all_finite_and_nonnegative(power: &[f32]) -> bool {
    let is_bad = |p: &f32| u32::from(!p.is_finite() || *p < 0.0);
    power.iter().map(is_bad).sum::<u32>() == 0
}

fn direct_maxima(maxima: &mut [f32], power: &[f32], radius: usize) {
    let n = power.len();
    maxima.copy_from_slice(power);
    for k in 1..=radius {
        for (m, &p) in maxima[k..].iter_mut().zip(power) {
            *m = larger_of_two_numbers(*m, p);
        }
        for (m, &p) in maxima[..n - k].iter_mut().zip(&power[k..]) {
            *m = larger_of_two_numbers(*m, p);
        }
    }
}

fn sliding_maxima(maxima: &mut [f32], power: &[f32], radius: usize, deque: &mut [usize]) {
    let n = power.len();
    let (mut head, mut tail, mut right) = (0, 0, 0);
    for (i, maximum) in maxima.iter_mut().enumerate() {
        while right < n && right <= i + radius {
            while head < tail && dominated(power[deque[tail - 1]], power[right]) {
                tail -= 1;
            }
            deque[tail] = right;
            tail += 1;
            right += 1;
        }
        // C drops indices left of the window before adding new ones,
        // checking that the deque isn't empty. Dropping them after
        // gives the same maxima, and the deque then always holds
        // `right - 1`, which is at least `i`, so it can't run empty.
        while deque[head] + radius < i {
            head += 1;
        }
        *maximum = power[deque[head]];
    }
}

impl LogPeaks {
    /// `olaf_log_peaks_new`: `width` is a positive odd neighbourhood width
    /// of at most `bins`, `time` at least two frames, and peaks must be
    /// strictly above the nonnegative `threshold`.
    #[must_use]
    pub fn new(bins: usize, width: i32, time: i32, threshold: f32) -> Option<LogPeaks> {
        if bins == 0
            || bins > i32::MAX as usize
            || width <= 0
            || width & 1 == 0
            || width as usize > bins
            || time < 2
            || !threshold.is_finite()
            || threshold < 0.0
        {
            return None;
        }
        let length = time as usize;
        let size = length.checked_mul(bins)?;
        let radius = width as usize / 2;
        let before = length / 2;
        Some(LogPeaks {
            bins,
            radius,
            length,
            before,
            after: length - 1 - before,
            indices: vec![0; length],
            deque: if radius > DIRECT_RADIUS {
                vec![0; bins]
            } else {
                Vec::new()
            },
            power: vec![0.0; size],
            maxima: vec![0.0; size],
            threshold,
            first: 0,
            pending: 0,
            past: 0,
            closed: false,
        })
    }

    /// Frequency maxima of `power` into ring row `row`. `false` for a
    /// negative or non-finite value.
    fn filter(&mut self, row: usize, power: &[f32]) -> bool {
        if !all_finite_and_nonnegative(power) {
            return false;
        }
        let maxima = &mut self.maxima[row * self.bins..(row + 1) * self.bins];
        if self.radius <= DIRECT_RADIUS {
            direct_maxima(maxima, power, self.radius);
        } else {
            sliding_maxima(maxima, power, self.radius, &mut self.deque);
        }
        true
    }

    /// Ties go to the earliest frame, then the lowest bin, and a peak needs
    /// contrast even at truncated edges.
    fn is_peak(&self, bin: usize, value: f32) -> bool {
        let lo = bin.saturating_sub(self.radius);
        let hi = (bin + self.radius).min(self.bins - 1);
        let mut contrast = false;
        for k in 0..self.past + self.pending {
            let offset = ((self.first + k) % self.length) * self.bins;
            let max = self.maxima[offset + bin];
            let row = &self.power[offset + lo..=offset + hi];
            if max > value
                || (max == value && k < self.past)
                || (k == self.past && row[..bin - lo].contains(&value))
            {
                return false;
            }
            // C also sets contrast when max < value. The maxima cover the
            // same window, so the scan below finds that contrast anyway.
            contrast = contrast || row.iter().any(|&x| x < value);
        }
        contrast
    }

    fn emit(&mut self, cb: &mut dyn FnMut(i64, i32, f32) -> bool) -> bool {
        let center = (self.first + self.past) % self.length;
        for i in 0..self.bins {
            let pos = center * self.bins + i;
            let value = self.power[pos];
            if value > self.threshold
                && self.maxima[pos] == value
                && self.is_peak(i, value)
                && !cb(self.indices[center], i as i32, value)
            {
                self.closed = true;
                return false;
            }
        }
        self.pending -= 1;
        if self.past < self.before {
            self.past += 1;
        } else {
            // C keeps `first` below `length`; every read here reduces it
            // modulo `length`, so it just counts on.
            self.first += 1;
        }
        true
    }

    /// `olaf_log_peaks_feed`: add one frame (`power`, `bins` values, at hop
    /// `frame`) and report ready peaks as `(frame, bin, power)`. `false` for
    /// invalid input, a closed detector or a callback that stops.
    pub fn feed(
        &mut self,
        power: &[f32],
        frame: i64,
        cb: &mut dyn FnMut(i64, i32, f32) -> bool,
    ) -> bool {
        if self.closed || power.len() != self.bins {
            return false;
        }
        let row = (self.first + self.past + self.pending) % self.length;
        if !self.filter(row, power) {
            return false;
        }
        self.power[row * self.bins..(row + 1) * self.bins].copy_from_slice(power);
        self.indices[row] = frame;
        self.pending += 1;
        self.pending <= self.after || self.emit(cb)
    }

    /// `olaf_log_peaks_flush`: report the remaining peaks at the end.
    pub fn flush(&mut self, cb: &mut dyn FnMut(i64, i32, f32) -> bool) -> bool {
        if self.closed {
            return self.pending == 0;
        }
        self.closed = true;
        while self.pending != 0 {
            if !self.emit(cb) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
#[allow(clippy::cast_precision_loss, reason = "small test values")]
mod tests {
    use super::*;

    fn run(width: i32, time: i32, frames: &[Vec<f32>]) -> Vec<(i64, i32, f32)> {
        let mut p = LogPeaks::new(frames[0].len(), width, time, 0.5).unwrap();
        let mut out = Vec::new();
        for (t, f) in frames.iter().enumerate() {
            assert!(p.feed(f, t as i64, &mut |t, b, v| {
                out.push((t, b, v));
                true
            }));
        }
        assert!(p.flush(&mut |t, b, v| {
            out.push((t, b, v));
            true
        }));
        assert!(p.flush(&mut |_, _, _| true));
        assert!(!p.feed(&frames[0], 99, &mut |_, _, _| true));
        out
    }

    fn frames(n: usize, bins: usize, peaks: &[(usize, usize, f32)]) -> Vec<Vec<f32>> {
        let mut f = vec![vec![0.1; bins]; n];
        for &(t, b, v) in peaks {
            f[t][b] = v;
        }
        f
    }

    struct Signal {
        state: u32,
        ramps: bool,
        v: f32,
        dir: f32,
    }

    impl Signal {
        fn next(&mut self) -> f32 {
            self.state ^= self.state << 13;
            self.state ^= self.state >> 17;
            self.state ^= self.state << 5;
            let r = self.state % 64;
            match r {
                _ if self.ramps => self.ramp(r),
                63 => -0.0,
                0..48 => (r % 6) as f32 / 8.0,
                _ => (r - 40) as f32,
            }
        }

        fn ramp(&mut self, r: u32) -> f32 {
            match r {
                0..3 => self.dir = -self.dir,
                3..5 => self.v = r as f32,
                5 => self.dir = if self.dir == 0.0 { 0.125 } else { 0.0 },
                _ => {}
            }
            self.v += self.dir;
            if self.v < 0.0 {
                self.v = 0.0;
                self.dir = 0.125;
            }
            if self.v > 30.0 {
                self.v = 30.0;
                self.dir = -0.125;
            }
            self.v
        }
    }

    type Settings = (usize, i32, i32, f32, bool);

    fn record(out: &mut String, c: usize, (bins, width, time, threshold, ramps): Settings) {
        use std::fmt::Write as _;
        let mut signal = Signal {
            state: 2_463_534_242u32 + c as u32,
            ramps,
            v: 4.0,
            dir: 0.125,
        };
        let mut p = LogPeaks::new(bins, width, time, threshold).unwrap();
        writeln!(out, "config {c}").unwrap();
        let mut print = |t: i64, b: i32, v: f32| {
            writeln!(out, "{t} {b} {:08x}", v.to_bits()).unwrap();
            true
        };
        for t in 0..40 {
            let power: Vec<f32> = (0..bins).map(|_| signal.next()).collect();
            assert!(p.feed(&power, t, &mut print), "config {c}");
        }
        assert!(p.flush(&mut print));
    }

    /// The spectra `rust/bench/gabor/log_peaks_cases.c` generates: ties,
    /// plateaus, zeros and negative zeros, and ramps whose maxima sit at the
    /// window edges. Recorded from C in `rust/gabor-cases/log_peaks.txt`.
    #[test]
    fn match_c_on_ties_plateaus_zeros_and_ramps() {
        crate::test_util::time_limited(|| {
            let configs: [Settings; 16] = [
                (20, 3, 2, 0.0, false),
                (20, 5, 4, 0.25, false),
                (40, 9, 6, 0.5, false),
                (60, 35, 4, 0.25, false),
                (60, 41, 8, 0.0, false),
                (33, 33, 3, 0.0, false),
                (50, 13, 32, 0.25, false),
                (7, 1, 2, 0.0, false),
                (64, 63, 5, 0.5, false),
                (80, 35, 4, 0.0, true),
                (120, 41, 6, 0.25, true),
                (100, 35, 3, 0.0, true),
                (64, 63, 5, 0.0, true),
                (40, 33, 4, 0.0, true),
                (40, 9, 4, 0.0, true),
                (200, 101, 4, 0.0, true),
            ];
            let mut out = String::new();
            for (c, &config) in configs.iter().enumerate() {
                record(&mut out, c, config);
            }
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../gabor-cases/log_peaks.txt");
            assert_eq!(out, std::fs::read_to_string(path).unwrap());
        });
    }

    #[test]
    fn finds_isolated_peaks_with_either_filter() {
        crate::test_util::time_limited(|| {
            let f = frames(
                12,
                60,
                &[(2, 5, 3.0), (6, 40, 2.0), (6, 42, 1.5), (10, 59, 4.0)],
            );
            for width in [3, 5, 35, 41] {
                let got = run(width, 4, &f);
                assert!(got.contains(&(2, 5, 3.0)), "{width}: {got:?}");
                assert!(got.contains(&(6, 40, 2.0)), "{width}");
                assert!(got.contains(&(10, 59, 4.0)), "{width}");
                assert_eq!(got.contains(&(6, 42, 1.5)), width < 5, "{width}");
            }
        });
    }

    #[test]
    fn peaks_must_exceed_the_threshold() {
        crate::test_util::time_limited(|| {
            // run() uses a threshold of 0.5.
            let f = frames(8, 20, &[(3, 5, 0.5), (3, 14, 0.75)]);
            assert_eq!(run(3, 4, &f), vec![(3, 14, 0.75)]);
        });
    }

    #[test]
    fn ties_go_to_the_earliest_frame_and_lowest_bin() {
        crate::test_util::time_limited(|| {
            let f = frames(8, 20, &[(3, 7, 2.0), (3, 9, 2.0), (4, 7, 2.0)]);
            assert_eq!(run(5, 4, &f), vec![(3, 7, 2.0)]);
            let flat = vec![vec![1.0; 20]; 6];
            assert!(run(3, 3, &flat).is_empty(), "a plateau has no contrast");
        });
    }

    #[test]
    fn validates_input() {
        crate::test_util::time_limited(|| {
            assert!(LogPeaks::new(0, 3, 4, 0.0).is_none());
            assert!(LogPeaks::new(10, 4, 4, 0.0).is_none());
            assert!(LogPeaks::new(10, 11, 4, 0.0).is_none());
            assert!(LogPeaks::new(10, 3, 1, 0.0).is_none());
            assert!(LogPeaks::new(10, 3, 4, -1.0).is_none());
            assert!(LogPeaks::new(10, 3, 4, f32::NAN).is_none());
            assert!(LogPeaks::new(10, -1, 4, 0.0).is_none());
            let mut p = LogPeaks::new(4, 3, 2, 0.0).unwrap();
            assert!(!p.feed(&[1.0, 2.0], 0, &mut |_, _, _| true));
            assert!(!p.feed(&[1.0, -2.0, 0.0, 0.0], 0, &mut |_, _, _| true));
            let mut wide = LogPeaks::new(40, 39, 2, 0.0).unwrap();
            let mut bad = vec![0.0; 40];
            bad[30] = f32::INFINITY;
            assert!(!wide.feed(&bad, 0, &mut |_, _, _| true));
        });
    }

    #[test]
    fn a_stopping_callback_closes_the_detector() {
        crate::test_util::time_limited(|| {
            let f = frames(6, 10, &[(1, 3, 2.0), (2, 8, 2.0)]);
            let mut p = LogPeaks::new(10, 3, 2, 0.5).unwrap();
            let mut stop = |_: i64, _: i32, _: f32| false;
            assert!((0..).zip(&f).any(|(t, x)| !p.feed(x, t, &mut stop)));
            assert!(!p.flush(&mut |_, _, _| true));
        });
    }
}
