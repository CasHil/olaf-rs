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
// Derived from PFFFT, Copyright (c) 2013 Julien Pommier, and FFTPACK; their license is in ../lane_fft.rs.

use super::{Complex, Lane, PassTable, Quarters, BINS, LANE, WINDOW};

core::arch::global_asm!(include_str!("../../asm/lane_fft_esp32.S"));

extern "C" {
    fn olaf_first_two_passes(
        a: *const f32,
        b: *const f32,
        c: *const f32,
        d: *const f32,
        window: *const f32,
        out: *mut f32,
        table: *const PassTable<1>,
    );
    fn olaf_pass_16(input: *const f32, out: *mut f32, table: *const PassTable<7>);
    fn olaf_pass_64(input: *const f32, out: *mut f32, table: *const PassTable<31>);
    fn olaf_combine_lanes(lanes: *const f32, twiddles: *const [Complex; 3], power: *mut f32);
}

pub fn first_two_passes(samples: Quarters, lane: usize, table: &PassTable<1>, out: &mut Lane) {
    let [a, b, c, d] = samples.map(|quarter| quarter[lane..].as_ptr());
    let window = WINDOW[lane].as_flattened().as_flattened().as_ptr();
    // SAFETY: the routine reads up to 252 floats after each start; `lane` is
    // below 4 (it indexes WINDOW) and a quarter has 256. It writes one Lane.
    unsafe { olaf_first_two_passes(a, b, c, d, window, out.as_mut_ptr(), table) }
}

pub fn pass_16(input: &Lane, k: usize, table: &PassTable<7>, out: &mut Lane) {
    let (input, out) = (&input[k * 16..k * 16 + 208], &mut out[k * 64..k * 64 + 64]);
    // SAFETY: the routine reads the 208 floats and writes the 64 of these slices.
    unsafe { olaf_pass_16(input.as_ptr(), out.as_mut_ptr(), table) }
}

pub fn pass_64(input: &Lane, table: &PassTable<31>, out: &mut Lane) {
    // SAFETY: the routine reads one Lane and writes one Lane.
    unsafe { olaf_pass_64(input.as_ptr(), out.as_mut_ptr(), table) }
}

pub fn combine(lanes: &[Lane; 4], twiddles: &[[Complex; 3]], power: &mut [f32; BINS]) {
    assert!(twiddles.len() == LANE / 2);
    // SAFETY: the routine reads four Lanes and the 127 twiddles after the
    // first, and writes bins inside `power`.
    unsafe {
        olaf_combine_lanes(
            lanes.as_flattened().as_ptr(),
            twiddles[1..].as_ptr(),
            power.as_mut_ptr(),
        );
    }
}
