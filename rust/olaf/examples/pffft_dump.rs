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

//! The Rust side of `rust/bench/gabor/pffft_check.sh`: hashes of PFFFT
//! outputs, in the format of `rust/bench/gabor/pffft_dump.c`. Pass
//! `scalar` for the `PFFFT_SIMD_DISABLE` path.

use olaf::pffft::{Direction, Setup, Transform};

fn next(s: &mut u32) -> f32 {
    *s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    f32::from_bits(0x3f00_0000 | (*s >> 9)) - 0.75
}

fn hash(v: &[f32]) -> u64 {
    v.iter().fold(1_469_598_103_934_665_603, |h, x| {
        (h ^ u64::from(x.to_bits())).wrapping_mul(1_099_511_628_211)
    })
}

fn main() {
    let scalar = std::env::args().nth(1).as_deref() == Some("scalar");
    for complex in [false, true] {
        let mut n = if complex { 16 } else { 32 };
        while n <= 65536 {
            let floats = if complex { 2 * n } else { n };
            let mut s = u32::try_from(n).expect("small size") * 3 + u32::from(complex);
            let input: Vec<f32> = (0..floats).map(|_| next(&mut s)).collect();
            let kind = if complex {
                Transform::Complex
            } else {
                Transform::Real
            };
            let mut p = if scalar {
                Setup::new_scalar(n, kind)
            } else {
                Setup::new_simd(n, kind)
            }
            .expect("supported size");
            let mut out = vec![0.0; floats];
            let mut back = vec![0.0; floats];
            p.transform_ordered(&input, &mut out, Direction::Forward);
            p.transform_ordered(&out, &mut back, Direction::Backward);
            println!(
                "{} {n} {:016x} {:016x}",
                if complex { "complex" } else { "real" },
                hash(&out),
                hash(&back)
            );
            n *= 2;
        }
    }
}
