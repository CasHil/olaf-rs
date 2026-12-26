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

//! Spectral peak detection on the linear FFT grid (`olaf_ep_extractor.c`).

use alloc::{vec, vec::Vec};
use core::cmp::Ordering;

use crate::config::Config;
use crate::max_filter::MaxFilter;

/// Number of FFT magnitude bins.
pub const BINS: usize = 512;
const MASK_BYTES: usize = BINS / 8;

/// One spectral peak and its fingerprint reuse count.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EventPoint {
    pub frequency_bin: i32,
    pub time_index: i32,
    pub magnitude: f32,
    pub usages: i32,
}

/// `olaf_ep_extractor_print_ep` without its newline.
impl core::fmt::Display for EventPoint {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "t:{}, f:{}, u:{}, mag:{}",
            self.time_index,
            self.frequency_bin,
            self.usages,
            crate::cfmt::fx(self.magnitude, 4)
        )
    }
}

/// Bit `k` is set when `values[k]` is at least `min` and equals `maxes[k]`
/// (8 bins). With SSE four bins per instruction; elsewhere one at a time,
/// which compiles better without vector registers.
#[inline]
fn peak_bits(values: &[f32], maxes: &[f32], min: f32) -> u8 {
    #[cfg(target_arch = "x86_64")]
    {
        use crate::pffft::V4;
        let min = V4::splat(min);
        // The halves don't overlap: adding them sets both.
        let bits = V4::load(&values[..4]).peak_bits(V4::load(&maxes[..4]), min)
            + (V4::load(&values[4..8]).peak_bits(V4::load(&maxes[4..8]), min) << 4);
        bits.to_le_bytes()[0] // the eight lanes
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        peak_bits_scalar(values, maxes, min)
    }
}

/// [`peak_bits`] one bin at a time.
#[cfg_attr(
    target_arch = "x86_64",
    allow(dead_code, reason = "tested against SSE")
)]
fn peak_bits_scalar(values: &[f32], maxes: &[f32], min: f32) -> u8 {
    let mut bits = 0u8;
    for k in 0..8 {
        bits |=
            u8::from(values[k] >= min && values[k].partial_cmp(&maxes[k]) == Some(Ordering::Equal))
                << k;
    }
    bits
}

/// Per-stream peak detector with a rolling history of filtered spectra.
pub struct EpExtractor {
    rows: usize,
    maxes: Vec<f32>,
    masks: Vec<u8>,
    latest: [f32; BINS],
    filter: MaxFilter,
    /// Active peaks, oldest first. Shared with the fingerprint extractor.
    pub event_points: Vec<EventPoint>,
    head: usize,
    filled: usize,
    /// Peaks dropped because `event_points` was full.
    pub overflows: usize,
    first: usize,
    max_bin: usize,
    half_time: i32,
    min_magnitude: f32,
    max_event_points: usize,
}

impl EpExtractor {
    /// A detector for these settings.
    #[must_use]
    pub fn new(c: &Config) -> EpExtractor {
        let rows = c.filter_size_time.cast_unsigned() as usize;
        EpExtractor {
            rows,
            maxes: vec![0.0; rows * BINS],
            masks: vec![0; rows * MASK_BYTES],
            latest: [0.0; BINS],
            filter: MaxFilter::new(),
            event_points: Vec::with_capacity(c.max_event_points.cast_unsigned() as usize),
            head: 0,
            filled: 0,
            overflows: 0,
            first: c.min_frequency_bin.max(9).cast_unsigned() as usize,
            max_bin: c.max_frequency_bin.cast_unsigned() as usize,
            half_time: c.half_filter_size_time,
            min_magnitude: c.min_event_point_magnitude,
            max_event_points: c.max_event_points.cast_unsigned() as usize,
        }
    }

    /// The most recent spectrum.
    #[must_use]
    pub fn magnitudes(&self) -> &[f32; BINS] {
        &self.latest
    }

    /// Loads the next power (or amplitude) spectrum for [`Self::extract`].
    pub fn set_input(&mut self, power: &[f32; BINS]) {
        self.latest = *power;
    }

    #[cfg(not(lean_engine))]
    pub(crate) fn spectrum_mut(&mut self) -> &mut [f32; BINS] {
        &mut self.latest
    }

    /// Processes the spectrum loaded with [`Self::set_input`] at hop `frame`.
    pub fn extract(&mut self, frame: i32) {
        #[cfg(all(feature = "std", target_arch = "x86_64"))]
        if crate::cpu::avx2() {
            // SAFETY: the CPU has AVX2.
            unsafe { self.extract_avx2(frame) };
            return;
        }
        self.extract_body(frame);
    }

    /// [`Self::extract`] compiled for AVX2: the max filter's passes and
    /// comparisons run on eight lanes. The same IEEE operations, so the
    /// same results.
    #[cfg(all(feature = "std", target_arch = "x86_64"))]
    #[target_feature(enable = "avx2")]
    unsafe fn extract_avx2(&mut self, frame: i32) {
        self.extract_body(frame);
    }

    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    fn extract_body(&mut self, frame: i32) {
        self.record_spectrum();
        self.head = (self.head + 1) % self.rows;
        self.filled = (self.filled + 1).min(self.rows);
        if self.filled == self.rows {
            self.collect_peaks(frame);
        }
    }

    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    fn record_spectrum(&mut self) {
        let (first, max_bin) = (self.first, self.max_bin);
        let row = &mut self.maxes[self.head * BINS..(self.head + 1) * BINS];
        let mask = &mut self.masks[self.head * MASK_BYTES..(self.head + 1) * MASK_BYTES];
        // Only bins first..=max_bin of the row and their mask bytes are
        // read, and the filter and the loop below write all of them; the
        // rest stays zero from the start.
        self.filter.apply(&self.latest, max_bin + 1, row);
        // A bin is a peak when it is loud enough and equals its
        // neighbourhood maximum. Built 8 bins at a time without branches.
        let (lo, hi) = (first / 8, max_bin / 8 + 1);
        let bins = lo * 8..hi * 8;
        for ((m, values), maxes) in mask[lo..hi]
            .iter_mut()
            .zip(self.latest[bins.clone()].chunks_exact(8))
            .zip(row[bins.clone()].chunks_exact(8))
        {
            *m = peak_bits(values, maxes, self.min_magnitude);
        }
        // Only bins first..=max_bin take part.
        mask[lo] &= 0xff << (first - lo * 8);
        mask[hi - 1] &= 0xff >> (7 - (max_bin - (hi - 1) * 8));
        // Peaks keep the input's own value: a maximum that only equals
        // it (0.0 for an input of -0.0) loses its sign. Peaks are few.
        for ((&peaks, values), maxes) in mask[lo..hi]
            .iter()
            .zip(self.latest[bins.clone()].chunks_exact(8))
            .zip(row[bins].chunks_exact_mut(8))
        {
            for k in set_bits(peaks) {
                maxes[k] = values[k];
            }
        }
    }

    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    fn collect_peaks(&mut self, frame: i32) {
        // head now points to the oldest row. With an even window the legacy
        // timestamp precedes the physical centre by one hop.
        let center = (self.head + self.half_time.cast_unsigned() as usize) % self.rows;
        for byte in 0..MASK_BYTES {
            for k in set_bits(self.masks[center * MASK_BYTES + byte]) {
                let bin = byte * 8 + k;
                self.add_if_loudest(bin, frame, self.maxes[center * BINS + bin]);
            }
        }
    }

    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    fn add_if_loudest(&mut self, bin: usize, frame: i32, value: f32) {
        if self.is_loudest_over_time(bin, value) {
            self.add_peak(bin, frame - self.half_time, value);
        }
    }

    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    fn is_loudest_over_time(&self, bin: usize, value: f32) -> bool {
        // C takes the column's maximum over time, starting from
        // -10000000, and compares it with this value. The column
        // holds this value, so the two are equal exactly when no
        // entry is larger and the value is at least the start
        // (NaN fails both tests, as it fails C's).
        value >= -10_000_000.0 && !self.maxes.chunks_exact(BINS).any(|row| row[bin] > value)
    }

    fn add_peak(&mut self, bin: usize, time_index: i32, magnitude: f32) {
        if self.event_points.len() == self.max_event_points {
            self.overflows += 1;
            return;
        }
        self.event_points.push(EventPoint {
            frequency_bin: i32::try_from(bin).unwrap_or(i32::MAX),
            time_index,
            magnitude,
            usages: 0,
        });
    }
}

#[inline]
fn set_bits(mut bits: u8) -> impl Iterator<Item = usize> {
    core::iter::from_fn(move || {
        if bits == 0 {
            return None;
        }
        let lowest = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        Some(lowest)
    })
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    clippy::similar_names,
    clippy::unreadable_literal,
    reason = "small test data, C's exact comparisons and constants"
)]
mod tests {
    use super::*;
    use crate::max_filter::max_filter_ordered;

    /// The detector as C writes it: every bin tested one by one, the column
    /// over time copied out and scanned in full.
    struct Reference {
        rows: Vec<Vec<f32>>,
        masks: Vec<Vec<bool>>,
        points: Vec<EventPoint>,
        overflows: usize,
    }

    impl Reference {
        fn extract(&mut self, c: &Config, spectrum: &[f32; BINS], frame: i32) {
            let (first, max_bin) = (
                c.min_frequency_bin.max(9) as usize,
                c.max_frequency_bin as usize,
            );
            let mut row = vec![0f32; BINS];
            max_filter_ordered(spectrum, max_bin + 1, &mut row);
            let mut mask = vec![false; BINS];
            let loud =
                |&j: &usize| spectrum[j] >= c.min_event_point_magnitude && spectrum[j] == row[j];
            let peaks: Vec<usize> = (first..=max_bin).filter(loud).collect();
            for j in peaks {
                mask[j] = true;
                row[j] = spectrum[j];
            }
            self.rows.push(row);
            self.masks.push(mask);
            let n = c.filter_size_time as usize;
            if self.rows.len() > n {
                self.rows.remove(0);
                self.masks.remove(0);
            }
            if self.rows.len() < n {
                return;
            }
            let center = c.half_filter_size_time as usize;
            let loudest = |&j: &usize| {
                let column = self.rows.iter().map(|r| r[j]);
                self.masks[center][j] && self.rows[center][j] == largest(column)
            };
            let peaks: Vec<usize> = (first..=max_bin).filter(loudest).collect();
            for j in peaks {
                self.add(c, j, frame - c.half_filter_size_time, self.rows[center][j]);
            }
        }

        fn add(&mut self, c: &Config, bin: usize, time_index: i32, magnitude: f32) {
            if self.points.len() == c.max_event_points as usize {
                self.overflows += 1;
                return;
            }
            self.points.push(EventPoint {
                frequency_bin: bin as i32,
                time_index,
                magnitude,
                usages: 0,
            });
        }
    }

    fn largest(column: impl Iterator<Item = f32>) -> f32 {
        let mut max = -10000000.0f32;
        for v in column {
            if v > max {
                max = v;
            }
        }
        max
    }

    fn lcg(seed: &mut u64) -> u32 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (*seed >> 33) as u32
    }

    fn agrees_with_the_reference(
        round: usize,
        (low, high, keep, min): (i32, i32, i32, f32),
        (special, rare): (bool, bool),
        seed: &mut u64,
    ) {
        let mut c = Config::default_desktop();
        c.min_frequency_bin = low;
        c.max_frequency_bin = high;
        c.max_event_points = keep;
        c.min_event_point_magnitude = min;
        let mut ep = EpExtractor::new(&c);
        // The baseline copy, which `extract` skips on AVX2 CPUs.
        let mut plain = EpExtractor::new(&c);
        let mut lean = crate::lean_peaks::LeanExtractor::new(&c);
        let mut reference = Reference {
            rows: Vec::new(),
            masks: Vec::new(),
            points: Vec::new(),
            overflows: 0,
        };
        for frame in 0..120i32 {
            let mut spectrum = [0f32; BINS];
            for v in &mut spectrum {
                // Coarse values give ties, some below the threshold,
                // and zeros of both signs.
                let r = lcg(seed) % 48;
                *v = match r {
                    44.. if special && !rare => -0.0,
                    44.. if rare => 0.0,
                    40.. => 0.0,
                    _ => r as f32 / 8.0 * 0.001,
                };
            }
            if special && frame as usize % 7 == round % 3 {
                spectrum[(lcg(seed) as usize) % BINS] = -0.0;
            }
            if rare && frame % 5 == 1 {
                spectrum[(lcg(seed) as usize) % BINS] = -0.0;
            }
            if rare && frame % 5 == 1 {
                spectrum[(lcg(seed) as usize) % BINS] = -0.0;
            }
            if special && frame % 11 == 3 {
                spectrum[(lcg(seed) as usize) % BINS] = f32::NAN;
            }
            ep.set_input(&spectrum);
            ep.extract(frame);
            plain.set_input(&spectrum);
            plain.extract_body(frame);
            *lean.spectrum_mut() = spectrum;
            lean.extract(frame);
            assert!(
                lean.magnitudes()
                    .iter()
                    .zip(&spectrum)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "lean magnitudes, round {round} frame {frame}"
            );
            reference.extract(&c, &spectrum, frame);
            let bits = |p: &[EventPoint]| {
                p.iter()
                    .map(|e| (e.frequency_bin, e.time_index, e.magnitude.to_bits()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                bits(&ep.event_points),
                bits(&reference.points),
                "round {round} frame {frame}"
            );
            assert_eq!(
                bits(&plain.event_points),
                bits(&reference.points),
                "baseline, round {round} frame {frame}"
            );
            assert_eq!(
                ep.overflows, reference.overflows,
                "round {round} frame {frame}"
            );
            assert_eq!(plain.overflows, reference.overflows);
            assert_eq!(
                bits(&lean.event_points),
                bits(&reference.points),
                "lean, round {round} frame {frame}"
            );
            assert_eq!(lean.overflows, reference.overflows);
            // Let the list drain sometimes, as the fingerprinter does.
            if frame % 9 == 0 {
                ep.event_points.clear();
                plain.event_points.clear();
                lean.event_points.clear();
                reference.points.clear();
            }
        }
        assert!(
            reference.overflows > 0 || keep >= 60,
            "round {round} overflows"
        );
    }

    #[test]
    fn matches_the_bin_by_bin_detector() {
        crate::test_util::time_limited(|| {
            let mut seed = 5;
            for (round, settings) in [
                (9, 470, 60, 0.001),
                (20, 255, 60, 0.001),
                (37, 100, 4, 0.001),
                (16, 511, 1000, 0.0),
                (0, 63, 2, -1.0),
            ]
            .into_iter()
            .enumerate()
            {
                for mode in [(true, false), (false, false), (false, true)] {
                    agrees_with_the_reference(round, settings, mode, &mut seed);
                }
            }
        });
    }

    #[test]
    fn peak_bits_match_scalar_comparisons() {
        let specials = [0.0f32, -0.0, 0.5, 1.0, 2.0, f32::NAN, f32::INFINITY, -1.0];
        let mut seed = 3u32;
        for _ in 0..2000 {
            let mut values = [0f32; 8];
            let mut maxes = [0f32; 8];
            for k in 0..8 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                values[k] = specials[(seed >> 8) as usize % specials.len()];
                let other = specials[(seed >> 12) as usize % specials.len()];
                maxes[k] = [values[k], other][(seed >> 20 & 1) as usize];
            }
            let min = specials[(seed >> 24) as usize % specials.len()];
            let mut want = 0u8;
            for k in 0..8 {
                want |= u8::from(values[k] >= min && values[k] == maxes[k]) << k;
            }
            assert_eq!(
                peak_bits(&values, &maxes, min),
                want,
                "{values:?} {maxes:?} {min}"
            );
            assert_eq!(
                peak_bits_scalar(&values, &maxes, min),
                want,
                "{values:?} {maxes:?} {min}"
            );
        }
    }
}
