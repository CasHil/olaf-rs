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
//
// This file is a translation of PFFFT, which carries this notice:
//
// Copyright (c) 2013  Julien Pommier ( pommier@modartt.com )
//
// Based on original fortran 77 code from FFTPACKv4 from NETLIB
// (http://www.netlib.org/fftpack), authored by Dr Paul Swarztrauber
// of NCAR, in 1985.
//
// As confirmed by the NCAR fftpack software curators, the following
// FFTPACKv5 license applies to FFTPACKv4 sources. My changes are
// released under the same terms.
//
// FFTPACK license:
//
// http://www.cisl.ucar.edu/css/software/fftpack5/ftpk.html
//
// Copyright (c) 2004 the University Corporation for Atmospheric
// Research ("UCAR"). All rights reserved. Developed by NCAR's
// Computational and Information Systems Laboratory, UCAR,
// www.cisl.ucar.edu.
//
// Redistribution and use of the Software in source and binary forms,
// with or without modification, is permitted provided that the
// following conditions are met:
//
// - Neither the names of NCAR's Computational and Information Systems
// Laboratory, the University Corporation for Atmospheric Research,
// nor the names of its sponsors or contributors may be used to
// endorse or promote products derived from this Software without
// specific prior written permission.
//
// - Redistributions of source code must retain the above copyright
// notices, this list of conditions, and the disclaimer below.
//
// - Redistributions in binary form must reproduce the above copyright
// notice, this list of conditions, and the disclaimer below in the
// documentation and/or other materials provided with the
// distribution.
//
// THIS SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING, BUT NOT LIMITED TO THE WARRANTIES OF
// MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE CONTRIBUTORS OR COPYRIGHT
// HOLDERS BE LIABLE FOR ANY CLAIM, INDIRECT, INCIDENTAL, SPECIAL,
// EXEMPLARY, OR CONSEQUENTIAL DAMAGES OR OTHER LIABILITY, WHETHER IN AN
// ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
// CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS WITH THE
// SOFTWARE.
//
//
// PFFFT : a Pretty Fast FFT.
//
// This file is largerly based on the original FFTPACK implementation, modified in
// order to take advantage of SIMD instructions of modern CPUs.

#[cfg_attr(target_arch = "xtensa", path = "lane_fft/esp32.rs")]
#[cfg_attr(not(target_arch = "xtensa"), path = "lane_fft/portable.rs")]
mod kernels;

use crate::ep_extractor::BINS;
use crate::pffft;
use crate::window::HAMMING_1024;
use alloc::{boxed::Box, vec::Vec};

const LANE: usize = 256;
const QUARTER: usize = 256;
const HALF_SQRT_2: f32 = core::f32::consts::FRAC_1_SQRT_2;

#[cfg(soft_engine)]
type Real = crate::soft_float::SoftF32;
#[cfg(not(soft_engine))]
type Real = f32;

#[allow(
    clippy::useless_conversion,
    reason = "Real is f32 on chips with a float unit"
)]
#[inline]
fn real(value: f32) -> Real {
    Real::from(value)
}

type Lane = [Real; LANE];
pub type Quarters<'a> = [&'a [f32; QUARTER]; 4];

#[derive(Clone, Copy)]
#[repr(C)]
struct Complex {
    re: Real,
    im: Real,
}

#[repr(C)]
struct PassTable<const N: usize> {
    minus_half_root: Real,
    twiddles: [[Complex; 3]; N],
}

static WINDOW: [[[[f32; 4]; 4]; 16]; 4] = window_in_reading_order();

const fn window_in_reading_order() -> [[[[f32; 4]; 4]; 16]; 4] {
    let mut out = [[[[0.0; 4]; 4]; 16]; 4];
    let mut i = 0;
    while i < 1024 {
        out[i % 4][i / 4 % 16][i / 64 % 4][i / 256] = HAMMING_1024[i];
        i += 1;
    }
    out
}

pub struct LaneFft {
    first: PassTable<1>,
    second: PassTable<7>,
    third: PassTable<31>,
    combine: Vec<[Complex; 3]>,
    lanes: Box<[Lane; 4]>,
    scratch: Box<Lane>,
}

fn pass_table<const N: usize>(table: &[f32], ido: usize) -> PassTable<N> {
    PassTable {
        minus_half_root: real(-HALF_SQRT_2),
        twiddles: core::array::from_fn(|i| {
            core::array::from_fn(|m| Complex {
                re: real(table[m * ido + 2 * i]),
                im: real(table[m * ido + 2 * i + 1]),
            })
        }),
    }
}

impl LaneFft {
    pub fn new() -> LaneFft {
        let (twiddle, e) = pffft::tables_1024();
        let combine = (0..LANE / 2)
            .map(|c| {
                core::array::from_fn(|m| Complex {
                    re: real(e[(c / 4 * 6 + 2 * m) * 4 + c % 4]),
                    im: real(e[(c / 4 * 6 + 2 * m + 1) * 4 + c % 4]),
                })
            })
            .collect();
        LaneFft {
            first: pass_table(&twiddle[240..], 4),
            second: pass_table(&twiddle[192..], 16),
            third: pass_table(&twiddle, 64),
            combine,
            lanes: Box::new([[real(0.0); LANE]; 4]),
            scratch: Box::new([real(0.0); LANE]),
        }
    }

    pub fn power(&mut self, samples: Quarters, power: &mut [f32; BINS]) {
        for (lane, out) in self.lanes.iter_mut().enumerate() {
            kernels::first_two_passes(samples, lane, &self.first, out);
            for k in 0..4 {
                kernels::pass_16(out, k, &self.second, &mut self.scratch);
            }
            kernels::pass_64(&self.scratch, &self.third, out);
        }
        combine_edges(&self.lanes, power);
        kernels::combine(&self.lanes, &self.combine, power);
    }
}

#[inline]
#[allow(
    clippy::useless_conversion,
    reason = "Real is f32 on chips with a float unit"
)]
fn square(re: Real, im: Real) -> f32 {
    f32::from(re * re + im * im)
}

fn combine_edges(lanes: &[Lane; 4], power: &mut [f32; BINS]) {
    let first = |l: usize| lanes[l][0];
    let last = |l: usize| lanes[l][LANE - 1];
    let (even, odd) = (first(0) + first(2), first(1) + first(3));
    power[0] = square(even + odd, even - odd);
    power[256] = square(first(0) - first(2), first(3) - first(1));
    let half = real(HALF_SQRT_2);
    let (difference, sum) = (half * (last(1) - last(3)), half * (last(1) + last(3)));
    power[128] = square(last(0) + difference, -last(2) - sum);
    power[384] = square(last(0) - difference, last(2) - sum);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pffft::Pffft;
    use alloc::vec;

    fn next(seed: &mut u64) -> i16 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((*seed >> 48) as u16).cast_signed()
    }

    fn block(round: usize, seed: &mut u64) -> Vec<f32> {
        let one_in_fifty = round % 7 == 3;
        (0..1024)
            .map(|i| {
                let sample = next(seed) >> (round % 15);
                if one_in_fifty && i % 50 != round % 50 {
                    return 0.0;
                }
                f32::from(sample) / 32768.0
            })
            .collect()
    }

    #[test]
    fn same_bits_as_the_four_lane_transform() {
        let mut seed = 1;
        let mut lanes = LaneFft::new();
        let mut pffft = Pffft::new(1024).unwrap();
        for round in 0..200 {
            let samples = block(round, &mut seed);
            let windowed: Vec<f32> = samples
                .iter()
                .zip(&HAMMING_1024)
                .map(|(a, b)| a * b)
                .collect();
            let mut spectrum = vec![0.0; 1024];
            pffft.forward(&windowed, &mut spectrum);
            let expected = spectrum
                .chunks_exact(2)
                .map(|c| (c[0] * c[0] + c[1] * c[1]).to_bits());
            let mut power = [0.0; BINS];
            let quarter = |m: usize| samples[m * QUARTER..][..QUARTER].try_into().unwrap();
            lanes.power(core::array::from_fn(quarter), &mut power);
            assert!(
                expected.eq(power.iter().map(|p| p.to_bits())),
                "round {round}"
            );
        }
    }
}
