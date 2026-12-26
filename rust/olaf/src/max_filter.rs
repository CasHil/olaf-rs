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

//! Perceptual frequency max filter (`olaf_max_filter_perceptual_van_herk.c`).
//!
//! Below bin 82 the window follows a perceptual table. From bin 82 up it is a
//! fixed 103-bin window computed with the van Herk/Gil-Werman algorithm.

use alloc::{vec, vec::Vec};

const MIN_IDX: [u8; 82] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 9, 9, 9, 9, 9, 9, 9, 9, 10, 10, 11, 12, 12, 12, 13, 14, 14, 14, 15,
    15, 16, 16, 17, 17, 18, 19, 19, 19, 21, 21, 22, 22, 23, 23, 25, 25, 25, 26, 26, 26, 27, 27, 27,
    29, 29, 29, 31, 31, 31, 33, 33, 33, 35, 35, 35, 35, 37, 37, 37, 37, 39, 39, 39, 39, 41, 41, 41,
    41, 43, 43, 43, 43, 43,
];
const MAX_IDX: [u8; 82] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 16, 18, 19, 22, 23, 26, 27, 29, 31, 33, 35, 37, 37, 39, 41, 43, 43,
    47, 51, 51, 53, 53, 55, 55, 59, 63, 63, 63, 67, 67, 71, 71, 75, 75, 79, 79, 79, 83, 83, 83, 87,
    87, 87, 95, 95, 95, 99, 99, 99, 103, 103, 103, 111, 111, 111, 111, 119, 119, 119, 119, 127,
    127, 127, 127, 135, 135, 135, 135, 143, 143, 143, 143, 143,
];

const WIDTH: usize = 103;
pub(crate) const TRANSITION: usize = 82;
const RADIUS: usize = WIDTH / 2;
/// Highest input index the perceptual table reads, plus one.
const TABLE_END: usize = 144;
/// Sparse-table levels for windows up to 100 bins (2^6 = 64).
const LEVELS: usize = 7;

#[cfg(any(lean_engine, test))]
#[inline]
pub(crate) fn window_of(bin: usize, count: usize) -> (usize, usize) {
    if bin < TRANSITION {
        (MIN_IDX[bin].into(), count.min(MAX_IDX[bin].into()))
    } else {
        (bin - RADIUS, count.min(bin + RADIUS + 1))
    }
}

#[inline]
fn fmax(a: f32, b: f32) -> f32 {
    if a > b {
        a
    } else {
        b
    }
}

fn van_herk_gil_werman(array: &[f32], maxvalues: &mut [f32]) {
    let size = array.len();
    let mut r = [0f32; WIDTH];
    let mut s = [0f32; WIDTH];
    let mut j = 0;
    while j < size - WIDTH + 1 {
        // j <= size - WIDTH, so the window j..=rpos is always complete.
        let rpos = j + WIDTH - 1;
        let window = &array[j..=rpos];

        // r[k] = max(array[rpos - k ..= rpos])
        let mut acc = window[WIDTH - 1];
        r[0] = acc;
        for (dst, &a) in r[1..].iter_mut().zip(window[..WIDTH - 1].iter().rev()) {
            acc = fmax(acc, a);
            *dst = acc;
        }

        // s[k] = max(array[rpos ..= rpos + k])
        let m1 = (j + 2 * WIDTH - 1).min(size);
        let n = m1 - rpos;
        let mut acc = window[WIDTH - 1];
        s[0] = acc;
        for (dst, &a) in s[1..n].iter_mut().zip(&array[rpos + 1..m1]) {
            acc = fmax(acc, a);
            *dst = acc;
        }

        for ((dst, &sv), &rv) in maxvalues[j..j + n]
            .iter_mut()
            .zip(&s[..n])
            .zip(r.iter().rev())
        {
            *dst = fmax(sv, rv);
        }
        j += WIDTH;
    }
}

/// Neighbourhood maxima for bins `9..count` of `array` (10 <= count <= 512).
/// Bins below 9 of `maxvalues` are left untouched. Ordered reference version:
/// it decides ties and NaNs exactly like the C code.
///
/// # Panics
///
/// When `count` is outside 10..=512.
pub fn max_filter_ordered(array: &[f32], count: usize, maxvalues: &mut [f32]) {
    assert!((10..=512).contains(&count));
    let stop = count.min(TRANSITION);

    // Both table bounds are nondecreasing. Keep the earliest winner until it
    // leaves the window, then rescan the remaining candidates.
    let (mut best, mut end) = (0usize, 0usize);
    for f in 9..stop {
        let lo = MIN_IDX[f] as usize;
        let hi = count.min(MAX_IDX[f] as usize);
        if best < lo {
            best = lo;
            end = lo + 1;
        }
        while end < hi {
            if array[end] > array[best] {
                best = end;
            }
            end += 1;
        }
        maxvalues[f] = array[best];
    }
    if count <= TRANSITION {
        return;
    }

    // Output 82 is centred on inputs 31..133. Only pass complete windows.
    let start = TRANSITION - RADIUS;
    if count - start >= WIDTH {
        van_herk_gil_werman(&array[start..count], &mut maxvalues[TRANSITION..]);
    }

    // Every remaining centre shares the same right edge. Grow one suffix
    // maximum backwards, even when there was no complete window.
    let mut peak = array[count - 1];
    let mut left = count - 1;
    let mut f = count;
    while f > TRANSITION && f > count - RADIUS {
        f -= 1;
        while left > f - RADIUS {
            left -= 1;
            if array[left] > peak {
                peak = array[left];
            }
        }
        maxvalues[f] = peak;
    }
}

/// Max filter with reusable scratch space. Gives the same result as
/// [`max_filter_ordered`]: for spectra without NaN or negative zero (the only
/// values where the order of comparisons matters) it uses order-free
/// doubling tables that the compiler vectorizes; otherwise it falls back to
/// the ordered version.
pub struct MaxFilter {
    /// Sparse table for the perceptual band: `levels[k][i]` is the maximum of
    /// `array[i..i + 2^k]`.
    levels: [[f32; TABLE_END]; LEVELS],
    /// For `lookup_count`: output bin `f` (9..82) is the maximum of the
    /// flattened `levels` at `lookups[f - 9].0` and `.1`.
    lookups: [(u16, u16); TRANSITION - 9],
    lookup_count: usize,
    /// Running maxima over 64 bins for the fixed-width band, padded with -inf.
    run: Vec<f32>,
    tmp: Vec<f32>,
}

impl Default for MaxFilter {
    fn default() -> Self {
        Self::new()
    }
}

/// NaN and -0.0 make the result depend on comparison order.
#[cfg(test)]
fn order_dependent(v: f32) -> bool {
    v.is_nan() || v.to_bits() == 0x8000_0000
}

/// Whether any value is [`order_dependent`]. Integer tests without an early
/// exit, so the compiler vectorizes the scan.
fn any_order_dependent(values: &[f32]) -> bool {
    let found = values.iter().fold(0u32, |found, &v| {
        let bits = v.to_bits();
        let special = (bits & 0x7fff_ffff) > 0x7f80_0000 || bits == 0x8000_0000;
        found | u32::from(special)
    });
    found != 0
}

impl MaxFilter {
    #[must_use]
    pub fn new() -> MaxFilter {
        MaxFilter {
            levels: [[0.0; TABLE_END]; LEVELS],
            lookups: [(0, 0); TRANSITION - 9],
            lookup_count: 0,
            run: vec![0.0; 512 + 64],
            tmp: vec![0.0; 512 + 64],
        }
    }

    /// Same contract as [`max_filter_ordered`].
    ///
    /// # Panics
    ///
    /// When `count` is outside 10..=512.
    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    pub fn apply(&mut self, array: &[f32], count: usize, maxvalues: &mut [f32]) {
        assert!((10..=512).contains(&count));
        let input = &array[..count];
        // Without SIMD (wasm32 has none unless built with simd128) the
        // doubling tables cost more than the ordered single pass.
        let scalar = cfg!(all(target_arch = "wasm32", not(target_feature = "simd128")));
        if scalar || any_order_dependent(input) {
            max_filter_ordered(array, count, maxvalues);
            return;
        }
        self.perceptual(input, maxvalues);
        if count > TRANSITION {
            self.fixed(input, maxvalues);
        }
    }

    /// Bins 9..min(count, 82): windows `MIN_IDX[f]..min(count, MAX_IDX[f])`.
    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    fn perceptual(&mut self, input: &[f32], maxvalues: &mut [f32]) {
        let count = input.len();
        let n = count.min(TABLE_END);
        self.levels[0][..n].copy_from_slice(&input[..n]);
        let mut width = 1;
        for k in 1..LEVELS {
            if 2 * width > n {
                break;
            }
            let (done, rest) = self.levels.split_at_mut(k);
            let (prev, next) = (&done[k - 1], &mut rest[0]);
            let m = n + 1 - 2 * width;
            next[..m]
                .iter_mut()
                .zip(prev[..m].iter().zip(&prev[width..width + m]))
                .for_each(|(t, (&a, &b))| *t = fmax(a, b));
            width *= 2;
        }
        let stop = count.min(TRANSITION);
        if self.lookup_count != count {
            // Two overlapping power-of-two windows cover lo..hi.
            for f in 9..stop {
                let lo = MIN_IDX[f] as usize;
                let hi = count.min(MAX_IDX[f] as usize);
                let len = hi - lo;
                let k = (usize::BITS - 1 - len.leading_zeros()) as usize;
                let at = k * TABLE_END;
                // INFALLIBLE: indexes into LEVELS * TABLE_END = 1008 floats.
                let index = |i: usize| u16::try_from(at + i).expect("index fits u16");
                self.lookups[f - 9] = (index(lo), index(hi - (1 << k)));
            }
            self.lookup_count = count;
        }
        let flat = self.levels.as_flattened();
        for (out, &(a, b)) in maxvalues[9..stop].iter_mut().zip(&self.lookups) {
            *out = fmax(flat[a as usize], flat[b as usize]);
        }
    }

    /// Bins 82..count: the window `f - 51 ..= f + 51`, cut off at `count`.
    #[allow(
        clippy::inline_always,
        reason = "inlines into the AVX2 copy, which needs the body compiled there"
    )]
    #[inline(always)]
    fn fixed(&mut self, input: &[f32], maxvalues: &mut [f32]) {
        let count = input.len();
        let start = TRANSITION - RADIUS;
        let len = count - start + 64;
        let (mut run, mut tmp) = (&mut self.run[..len], &mut self.tmp[..len]);
        // After the pass with step s, run[i] is the maximum of 2s inputs,
        // with -inf past the end. Each pass only needs the entries the next
        // one reads. The first pass reads the input directly.
        let band = &input[start..];
        let n = band.len();
        tmp.iter_mut()
            .zip(band.windows(2))
            .for_each(|(t, w)| *t = fmax(w[0], w[1]));
        tmp[n - 1] = band[n - 1];
        tmp[n..].fill(f32::NEG_INFINITY);
        core::mem::swap(&mut run, &mut tmp);
        let mut step = 2;
        while step < 64 {
            let m = len - 2 * step + 1;
            tmp[..m]
                .iter_mut()
                .zip(run[..m].iter().zip(&run[step..step + m]))
                .for_each(|(t, (&a, &b))| *t = fmax(a, b));
            core::mem::swap(&mut run, &mut tmp);
            step *= 2;
        }
        // Window [f - 51, f + 51] = [f - 51, f + 12] + [f - 12, f + 51].
        for (f, out) in maxvalues[TRANSITION..count].iter_mut().enumerate() {
            *out = fmax(run[f], run[f + RADIUS - 12]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cast::ToF32;

    fn lcg(seed: &mut u64) -> f32 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 40).to_f32() / (1u64 << 24).to_f32()
    }

    fn disturb(array: &mut [f32], round: usize, count: usize) {
        if round.is_multiple_of(5) {
            for v in array.iter_mut() {
                *v = (*v / 200.0).floor();
            }
        }
        if round.is_multiple_of(7) {
            array[(round * 13) % count] = f32::INFINITY;
        }
        if round.is_multiple_of(11) {
            array[(round * 17) % count] = f32::NAN;
        }
        if round.is_multiple_of(13) {
            array[(round * 19) % count] = -0.0;
        }
    }

    #[test]
    fn matches_ordered_filter() {
        let mut seed = 7;
        let mut filter = MaxFilter::new();
        for count in [
            10, 11, 50, 81, 82, 83, 100, 133, 134, 135, 200, 300, 511, 512,
        ] {
            for round in 0..50 {
                let mut array: Vec<f32> = (0..512).map(|_| lcg(&mut seed) * 1000.0).collect();
                disturb(&mut array, round, count);
                let mut want = vec![-1.0f32; 512];
                let mut got = vec![-1.0f32; 512];
                max_filter_ordered(&array, count, &mut want);
                filter.apply(&array, count, &mut got);
                let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&want), bits(&got), "count {count} round {round}");
            }
        }
    }

    /// Two NaNs or two negative zeros must still take the ordered path.
    #[test]
    fn pairs_of_unordered_values() {
        let mut seed = 11;
        let mut filter = MaxFilter::new();
        for round in 0..200 {
            let count = 10 + round % 100;
            let mut array: Vec<f32> = (0..512).map(|_| (lcg(&mut seed) * 4.0).floor()).collect();
            let special = if round % 2 == 0 { f32::NAN } else { -0.0 };
            if round % 2 == 1 {
                array.fill(0.0);
            }
            array[round % count] = special;
            array[(round * 7 + 3) % count] = special;
            let mut want = vec![-1.0f32; 512];
            let mut got = vec![-1.0f32; 512];
            max_filter_ordered(&array, count, &mut want);
            filter.apply(&array, count, &mut got);
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&want), bits(&got), "round {round}");
        }
    }

    #[test]
    fn order_dependent_scan() {
        let mut values = [1.0f32, f32::INFINITY, f32::NEG_INFINITY, 0.0, -2.0];
        assert!(!any_order_dependent(&values));
        for special in [f32::NAN, -f32::NAN, -0.0] {
            for i in 0..values.len() {
                let kept = values[i];
                values[i] = special;
                assert!(any_order_dependent(&values));
                let other = values[(i + 2) % 5];
                values[(i + 2) % 5] = -0.0;
                assert!(any_order_dependent(&values), "two special values");
                values[(i + 2) % 5] = other;
                values[i] = kept;
            }
        }
    }

    #[test]
    fn order_dependent_values() {
        assert!(order_dependent(f32::NAN));
        assert!(order_dependent(-0.0));
        assert!(!order_dependent(0.0));
        assert!(!order_dependent(-1.0));
        assert!(!order_dependent(f32::NEG_INFINITY));
    }
}
