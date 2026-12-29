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

//! The Gabor path of `olaf_spectral_frontend.c`: [`crate::gbr::grid::Grid`]
//! frames, cut to the bands within the frequency limits and reversed into
//! ascending frequency order.

use alloc::{vec, vec::Vec};

use crate::gbr::{Grid, GridConfig};

/// One spectrum in ascending frequency order (`Olaf_Spectral_Frame`).
pub struct Frame<'a> {
    /// Power, or amplitude when the frontend was made with `amplitude`.
    pub power: &'a [f32],
    /// Frame position in hops.
    pub frame_index: i64,
    /// Input position in samples.
    pub sample_time: i64,
}

/// Per-stream Gabor analysis state (`Olaf_Spectral_Frontend` with `gabor`).
pub struct Frontend {
    grid: Grid,
    first_band: usize,
    frequencies: Vec<f64>,
    power: Vec<f32>,
    amplitude: bool,
    flushed: bool,
    failed: bool,
}

impl Frontend {
    /// A frontend for bands between `minimum` and `maximum` Hz, inclusive.
    /// `None` for invalid settings or when no band is in range.
    #[must_use]
    pub fn new(
        sample_rate: i32,
        hop: i32,
        bands_per_octave: f64,
        minimum: f64,
        maximum: f64,
        reference: f64,
        amplitude: bool,
    ) -> Option<Frontend> {
        if sample_rate <= 0 || hop <= 0 {
            return None;
        }
        if !(minimum > 0.0 && minimum < maximum && maximum < f64::from(sample_rate) * 0.5) {
            return None;
        }
        let mut grid = Grid::new(&GridConfig {
            sample_rate: f64::from(sample_rate),
            bands_per_octave,
            f_min: minimum,
            f_ref: reference,
            hop_samples: hop,
        })?;
        let mut first_band = 0;
        let mut count = 0;
        for i in 0..grid.n_bands() {
            let hz = grid.band_frequency(i);
            if hz < minimum || hz > maximum {
                continue;
            }
            // The last native band in range has the lowest frequency.
            first_band = usize::try_from(i).ok()?;
            count += 1;
        }
        if count == 0 {
            return None;
        }
        let highest = i32::try_from(first_band + 1 - count).ok()?;
        let lowest = i32::try_from(first_band).ok()?;
        grid.read_only(highest..lowest + 1);
        let frequencies = (0..count)
            .map(|i| grid.band_frequency(i32::try_from(first_band - i).unwrap_or(-1)))
            .collect();
        Some(Frontend {
            grid,
            first_band,
            frequencies,
            power: vec![0.0; count],
            amplitude,
            flushed: false,
            failed: false,
        })
    }

    /// Band centres in Hz, ascending.
    #[must_use]
    pub fn frequencies(&self) -> &[f64] {
        &self.frequencies
    }

    /// Number of bins in each frame.
    #[must_use]
    pub fn bin_count(&self) -> usize {
        self.frequencies.len()
    }

    /// Analysis look-ahead in samples.
    #[must_use]
    pub fn latency_samples(&self) -> i64 {
        self.grid.latency_samples()
    }

    /// Block size in samples.
    #[must_use]
    pub fn block_samples(&self) -> i64 {
        self.grid.block_samples()
    }

    /// The grid's analyzer.
    #[must_use]
    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// Whether processing failed.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Appends samples. `false` on error or for input after a flush; the
    /// frontend then stays failed.
    pub fn feed(&mut self, samples: &[f32]) -> bool {
        if self.failed {
            return false;
        }
        if samples.is_empty() {
            return true;
        }
        if self.flushed || !self.grid.feed(samples) {
            self.failed = true;
            return false;
        }
        true
    }

    /// Ends the input. Drain the remaining frames with [`Self::next`].
    pub fn flush(&mut self) -> bool {
        if self.failed {
            return false;
        }
        if !self.flushed {
            self.flushed = true;
            self.grid.flush();
        }
        true
    }

    /// The next ready frame. On `None`, check [`Self::failed`].
    #[expect(
        clippy::should_implement_trait,
        reason = "lends a buffer the iterator trait can't"
    )]
    pub fn next(&mut self) -> Option<Frame<'_>> {
        if self.failed {
            return None;
        }
        let Some(f) = self.grid.next() else {
            self.failed = self.grid.failed();
            return None;
        };
        for (i, p) in self.power.iter_mut().enumerate() {
            let mag = f.mags[self.first_band - i];
            *p = if self.amplitude { mag } else { mag * mag };
        }
        Some(Frame {
            power: &self.power,
            frame_index: f.frame_index,
            sample_time: f.sample_time,
        })
    }
}

#[cfg(test)]
#[allow(
    clippy::float_cmp,
    clippy::cast_possible_truncation,
    reason = "exact checks"
)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_settings() {
        crate::test_util::time_limited(|| {
            assert!(Frontend::new(0, 128, 24.0, 100.0, 4000.0, 440.0, false).is_none());
            assert!(Frontend::new(16000, 0, 24.0, 100.0, 4000.0, 440.0, false).is_none());
            assert!(Frontend::new(16000, 128, 24.0, 0.0, 4000.0, 440.0, false).is_none());
            assert!(Frontend::new(16000, 128, 24.0, 400.0, 300.0, 440.0, false).is_none());
            assert!(Frontend::new(16000, 128, 24.0, 100.0, 8000.0, 440.0, false).is_none());
            assert!(
                Frontend::new(16000, 128, 24.0, 101.0, 102.0, 440.0, false).is_none(),
                "no band in range"
            );
        });
    }

    #[test]
    fn axis_ascends_within_limits() {
        crate::test_util::time_limited(|| {
            let f = Frontend::new(16000, 128, 24.0, 100.0, 4000.0, 440.0, false).unwrap();
            let hz = f.frequencies();
            assert!(hz.windows(2).all(|w| w[0] < w[1]));
            assert!(hz[0] >= 100.0 && *hz.last().unwrap() <= 4000.0);
            assert!(hz.iter().any(|&h| (h - 440.0).abs() < 1e-9));
            assert_eq!(f.bin_count(), hz.len());
        });
    }

    #[test]
    fn power_squares_amplitude_and_flush_ends_input() {
        crate::test_util::time_limited(|| {
            let tone: Vec<f32> = (0..40000)
                .map(|i| {
                    (f64::from(i) * 2.0 * core::f64::consts::PI * 440.0 / 16000.0).sin() as f32
                })
                .collect();
            let mut a = Frontend::new(16000, 128, 24.0, 100.0, 4000.0, 440.0, true).unwrap();
            let mut p = Frontend::new(16000, 128, 24.0, 100.0, 4000.0, 440.0, false).unwrap();
            for f in [&mut a, &mut p] {
                assert!(f.feed(&tone) && f.feed(&[]) && f.flush() && f.flush());
                assert!(!f.feed(&[0.0]) && f.failed() && !f.flush());
            }
            let mut a = Frontend::new(16000, 128, 24.0, 100.0, 4000.0, 440.0, true).unwrap();
            assert!(a.feed(&tone) && a.flush());
            assert!(p.next().is_none());
            let mut p = Frontend::new(16000, 128, 24.0, 100.0, 4000.0, 440.0, false).unwrap();
            assert!(p.feed(&tone) && p.flush());
            let mut n = 0;
            while let Some(fa) = a.next() {
                let (index, time, amp) = (fa.frame_index, fa.sample_time, fa.power.to_vec());
                let fp = p.next().unwrap();
                assert_eq!((fp.frame_index, fp.sample_time), (index, time));
                assert_eq!(time, index * 128);
                let squares: Vec<f32> = amp.iter().map(|x| x * x).collect();
                assert_eq!(squares, fp.power);
                n += 1;
            }
            assert_eq!(n, 40000 / 128 + 1);
            assert!(p.next().is_none() && !a.failed());
        });
    }
}
