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

use alloc::{boxed::Box, vec::Vec};
use core::ops::Range;

use crate::config::Config;
use crate::ep_extractor::{EventPoint, BINS};
use crate::lean_kernels::block_tops;
use crate::max_filter::{max_filter_ordered, window_of, TRANSITION};

const BLOCK: usize = 8;
const BLOCKS: usize = BINS / BLOCK;
const MASKS: usize = BINS / 32;
const INFINITY_BITS: u32 = 0x7f80_0000;

struct Row {
    values: [f32; BINS],
    tops: [u32; BLOCKS],
    peaks: [u32; MASKS],
    filtered: bool,
}

pub struct LeanExtractor {
    rows: Vec<Row>,
    unfiltered: Option<Box<[f32; BINS]>>,
    pub event_points: Vec<EventPoint>,
    pub overflows: usize,
    head: usize,
    latest: usize,
    filled: usize,
    first: usize,
    count: usize,
    half_time: i32,
    loud: u32,
    min_magnitude: f32,
    max_event_points: usize,
}

impl Row {
    #[inline]
    fn bits(&self, bin: usize) -> u32 {
        self.values[bin].to_bits()
    }

    fn find_tops(&mut self, count: usize) -> u32 {
        let (blocks, rest) = self.values[..count].as_chunks();
        let highest = block_tops(blocks, &mut self.tops[..blocks.len()]);
        if rest.is_empty() {
            return highest;
        }
        let top = rest.iter().fold(0, |top, v| top.max(v.to_bits()));
        self.tops[blocks.len()] = top;
        highest.max(top)
    }

    #[inline(never)]
    fn exceeds(&self, value: u32, bin: usize, (low, high): (usize, usize)) -> bool {
        let louder = |values: &[f32]| values.iter().any(|v| v.to_bits() > value);
        let (from, to) = (low.div_ceil(BLOCK), high / BLOCK);
        if from >= to {
            return louder(&self.values[low..high]);
        }
        let full = &self.tops[from..to];
        full.get((bin / BLOCK).wrapping_sub(from))
            .is_some_and(|&top| top > value)
            || full.iter().any(|&top| top > value)
            || louder(&self.values[low..from * BLOCK])
            || louder(&self.values[to * BLOCK..high])
    }

    fn mark(&mut self, bin: usize) {
        self.peaks[bin / 32] |= 1 << (bin % 32);
    }

    fn mark_if_loudest(&mut self, bin: usize, value: u32, count: usize) {
        if !self.exceeds(value, bin, window_of(bin, count)) {
            self.mark(bin);
        }
    }

    fn find_peaks(&mut self, first: usize, count: usize, loud: u32) {
        self.peaks = [0; MASKS];
        let near_end = TRANSITION.next_multiple_of(BLOCK).min(count);
        self.find_near_peaks(first, near_end, count, loud);
        self.find_far_peaks(near_end.max(first), count, loud);
    }

    #[inline(never)]
    fn find_near_peaks(&mut self, first: usize, end: usize, count: usize, loud: u32) {
        let (mut before, mut value) = (0, self.bits(first));
        for bin in first..end {
            let after = if bin + 1 < count {
                self.bits(bin + 1)
            } else {
                0
            };
            if value >= after && value >= before && value >= loud {
                self.mark_if_loudest(bin, value, count);
            }
            (before, value) = (value, after);
        }
    }

    #[inline(never)]
    fn find_far_peaks(&mut self, first: usize, count: usize, loud: u32) {
        let last = count.div_ceil(BLOCK);
        let mut before = 0;
        for block in first / BLOCK..last {
            let top = self.tops[block];
            let after = if block + 1 < last {
                self.tops[block + 1]
            } else {
                0
            };
            if top >= after && top >= before && top >= loud {
                let bins = (block * BLOCK).max(first)..((block + 1) * BLOCK).min(count);
                self.mark_loudest_of(bins, top, count);
            }
            before = top;
        }
    }

    fn mark_loudest_of(&mut self, bins: Range<usize>, top: u32, count: usize) {
        for bin in bins {
            if self.bits(bin) == top {
                self.mark_if_loudest(bin, top, count);
            }
        }
    }

    #[allow(clippy::float_cmp, reason = "a peak equals its filtered value")]
    fn filter_in_order(
        &mut self,
        values: &[f32; BINS],
        first: usize,
        count: usize,
        min_magnitude: f32,
    ) {
        self.peaks = [0; MASKS];
        max_filter_ordered(values, count, &mut self.values);
        for (bin, &value) in values.iter().enumerate().take(count).skip(first) {
            if value >= min_magnitude && value == self.values[bin] {
                self.values[bin] = value;
                self.mark(bin);
            }
        }
    }
}

impl LeanExtractor {
    #[must_use]
    pub fn new(c: &Config) -> LeanExtractor {
        let rows = c.filter_size_time.cast_unsigned() as usize;
        let min = c.min_event_point_magnitude;
        LeanExtractor {
            rows: (0..rows)
                .map(|_| Row {
                    values: [0.0; BINS],
                    tops: [0; BLOCKS],
                    peaks: [0; MASKS],
                    filtered: false,
                })
                .collect(),
            unfiltered: None,
            event_points: Vec::with_capacity(c.max_event_points.cast_unsigned() as usize),
            overflows: 0,
            head: 0,
            latest: 0,
            filled: 0,
            first: c.min_frequency_bin.max(9).cast_unsigned() as usize,
            count: c.max_frequency_bin.cast_unsigned() as usize + 1,
            half_time: c.half_filter_size_time,
            loud: if min > 0.0 { min.to_bits() } else { 0 },
            min_magnitude: min,
            max_event_points: c.max_event_points.cast_unsigned() as usize,
        }
    }

    pub fn spectrum_mut(&mut self) -> &mut [f32; BINS] {
        self.latest = self.head;
        let row = &mut self.rows[self.head];
        row.filtered = false;
        &mut row.values
    }

    pub fn magnitudes(&self) -> &[f32; BINS] {
        let row = &self.rows[self.latest];
        match &self.unfiltered {
            Some(spectrum) if row.filtered => spectrum,
            _ => &row.values,
        }
    }

    pub fn extract(&mut self, frame: i32) {
        let row = &mut self.rows[self.head];
        row.filtered = row.find_tops(self.count) > INFINITY_BITS;
        if row.filtered {
            let spectrum = self.unfiltered.get_or_insert_with(|| Box::new([0.0; BINS]));
            **spectrum = row.values;
            row.filter_in_order(spectrum, self.first, self.count, self.min_magnitude);
        } else {
            row.find_peaks(self.first, self.count, self.loud);
        }
        self.latest = self.head;
        self.head += 1;
        if self.head == self.rows.len() {
            self.head = 0;
        }
        self.filled = (self.filled + 1).min(self.rows.len());
        if self.filled == self.rows.len() {
            self.collect_peaks(frame);
        }
    }

    fn collect_peaks(&mut self, frame: i32) {
        let center = (self.head + self.half_time.cast_unsigned() as usize) % self.rows.len();
        for word in 0..MASKS {
            let mut peaks = self.rows[center].peaks[word];
            while peaks != 0 {
                let bin = word * 32 + peaks.trailing_zeros() as usize;
                peaks &= peaks - 1;
                self.collect_if_loudest(center, bin, frame - self.half_time);
            }
        }
    }

    fn collect_if_loudest(&mut self, center: usize, bin: usize, time_index: i32) {
        let magnitude = self.rows[center].values[bin];
        if self.is_loudest_over_time(center, bin, magnitude) {
            self.add_peak(bin, time_index, magnitude);
        }
    }

    fn is_loudest_over_time(&self, center: usize, bin: usize, magnitude: f32) -> bool {
        let window = window_of(bin, self.count);
        let rows = self.rows.len();
        let louder = |at: usize| {
            let row = &self.rows[at];
            if row.filtered {
                row.values[bin] > magnitude
            } else if magnitude.to_bits() <= INFINITY_BITS {
                row.exceeds(magnitude.to_bits(), bin, window)
            } else {
                row.values[window.0..window.1]
                    .iter()
                    .any(|&v| v > magnitude)
            }
        };
        let (mut before, mut after) = (center, center);
        for _ in 0..rows / 2 {
            after = if after + 1 == rows { 0 } else { after + 1 };
            before = if before == 0 { rows - 1 } else { before - 1 };
            if louder(after) || louder(before) {
                return false;
            }
        }
        magnitude >= -10_000_000.0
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

#[cfg(test)]
mod tests {
    use super::{LeanExtractor, BINS};
    use crate::config::Config;

    const FRAMES: i32 = 24;

    fn config(max_bin: i32) -> Config {
        let mut c = Config::default_desktop();
        c.max_frequency_bin = max_bin;
        c
    }

    fn bins_found(c: &Config, spectrum: &[f32; BINS]) -> Vec<i32> {
        let mut lean = LeanExtractor::new(c);
        for frame in 0..FRAMES {
            *lean.spectrum_mut() = *spectrum;
            lean.extract(frame);
        }
        let mut bins: Vec<i32> = lean.event_points.iter().map(|p| p.frequency_bin).collect();
        bins.sort_unstable();
        bins
    }

    fn flat(level: f32, peaks: &[(usize, f32)]) -> [f32; BINS] {
        let mut spectrum = [level; BINS];
        for &(bin, value) in peaks {
            spectrum[bin] = value;
        }
        spectrum
    }

    #[test]
    fn a_lone_peak_in_the_near_region_is_found_once() {
        let c = config(470);
        let mut lean = LeanExtractor::new(&c);
        for frame in 0..FRAMES {
            *lean.spectrum_mut() = flat(0.0, &[(40, 1.0)]);
            lean.extract(frame);
        }
        assert_eq!(lean.event_points.len(), 1);
        let point = &lean.event_points[0];
        assert_eq!(point.frequency_bin, 40);
        assert_eq!(point.time_index, FRAMES - 1 - c.half_filter_size_time);
        assert!((point.magnitude - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_lone_peak_in_the_far_region_is_found() {
        let c = config(470);
        for bin in [100, 299, 300, 301, 447] {
            assert_eq!(
                bins_found(&c, &flat(0.0, &[(bin, 1.0)])),
                [i32::try_from(bin).unwrap()],
                "bin {bin}"
            );
        }
    }

    #[test]
    fn peaks_further_apart_than_the_filter_are_all_found() {
        let c = config(470);
        let spectrum = flat(0.0, &[(20, 1.0), (150, 2.0), (290, 1.5), (440, 3.0)]);
        assert_eq!(bins_found(&c, &spectrum), [20, 150, 290, 440]);
    }

    #[test]
    fn the_louder_peak_within_reach_wins() {
        let c = config(470);
        assert_eq!(bins_found(&c, &flat(0.0, &[(200, 1.0), (230, 2.0)])), [230]);
        assert_eq!(bins_found(&c, &flat(0.0, &[(30, 1.0), (50, 2.0)])), [50]);
    }

    #[test]
    fn equal_neighbours_across_a_block_edge_are_both_peaks() {
        let c = config(470);
        assert_eq!(
            bins_found(&c, &flat(0.0, &[(303, 1.0), (304, 1.0)])),
            [303, 304]
        );
    }

    #[test]
    fn the_last_bin_can_be_a_peak_in_the_near_region() {
        let c = config(60);
        let spectrum = flat(0.0, &[(60, 1.0), (61, 2.0), (62, 3.0)]);
        assert_eq!(bins_found(&c, &spectrum), [60]);
    }

    #[test]
    fn the_last_bin_can_be_a_peak_in_the_far_region() {
        let c = config(300);
        let spectrum = flat(0.0, &[(300, 1.0), (301, 2.0), (302, 3.0)]);
        assert_eq!(bins_found(&c, &spectrum), [300]);
    }

    #[test]
    fn a_peak_below_the_minimum_magnitude_is_ignored() {
        let c = config(470);
        let quiet = c.min_event_point_magnitude / 2.0;
        assert!(bins_found(&c, &flat(0.0, &[(40, quiet), (300, quiet)])).is_empty());
        let exact = c.min_event_point_magnitude;
        assert_eq!(
            bins_found(&c, &flat(0.0, &[(40, exact), (300, exact)])),
            [40, 300]
        );
    }

    #[test]
    fn a_peak_that_is_not_loudest_over_time_is_dropped() {
        let c = config(470);
        let mut lean = LeanExtractor::new(&c);
        for frame in 0..FRAMES {
            let louder_later = frame == FRAMES - 1;
            let spectrum = if louder_later {
                flat(0.0, &[(300, 1.0), (301, 5.0)])
            } else {
                flat(0.0, &[(300, 1.0)])
            };
            *lean.spectrum_mut() = spectrum;
            lean.extract(frame);
        }
        assert!(lean.event_points.is_empty());
    }
}
