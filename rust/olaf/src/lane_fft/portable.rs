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

use super::{real, square, Complex, Lane, PassTable, Quarters, Real, BINS, HALF_SQRT_2, WINDOW};

pub fn first_two_passes(samples: Quarters, lane: usize, table: &PassTable<1>, out: &mut Lane) {
    let w = table.twiddles[0];
    for ((k, out), window) in out.chunks_exact_mut(16).enumerate().zip(&WINDOW[lane]) {
        let input = |t: usize| {
            real_butterfly(core::array::from_fn(|m| {
                real(samples[m][lane + 4 * k + 64 * t]) * real(window[t][m])
            }))
        };
        let quarters = [input(0), input(1), input(2), input(3)];
        let z = |t: usize| Complex {
            re: quarters[t][1],
            im: quarters[t][2],
        };
        let mid = complex_butterfly([
            z(0),
            times_conjugate(z(1), w[0]),
            times_conjugate(z(2), w[1]),
            times_conjugate(z(3), w[2]),
        ]);
        let head = real_butterfly(quarters.map(|q| q[0]));
        let tail = last_butterfly(quarters.map(|q| q[3]));
        store_edges::<4>(out, head, tail);
        store_mid::<4>(out, 1, mid);
    }
}

pub fn pass_16(input: &Lane, k: usize, table: &PassTable<7>, out: &mut Lane) {
    pass::<16, 7>(
        &input[k * 16..k * 16 + 208],
        table,
        &mut out[k * 64..k * 64 + 64],
    );
}

pub fn pass_64(input: &Lane, table: &PassTable<31>, out: &mut Lane) {
    pass::<64, 31>(input, table, out);
}

fn pass<const IDO: usize, const N: usize>(input: &[Real], table: &PassTable<N>, out: &mut [Real]) {
    let read = |i: usize| core::array::from_fn(|m| input[m * 64 + i]);
    store_edges::<IDO>(out, real_butterfly(read(0)), last_butterfly(read(IDO - 1)));
    for (j, w) in table.twiddles.iter().enumerate() {
        let z = |m: usize| Complex {
            re: input[m * 64 + 2 * j + 1],
            im: input[m * 64 + 2 * j + 2],
        };
        let mid = complex_butterfly([
            z(0),
            times_conjugate(z(1), w[0]),
            times_conjugate(z(2), w[1]),
            times_conjugate(z(3), w[2]),
        ]);
        store_mid::<IDO>(out, j + 1, mid);
    }
}

pub fn combine(lanes: &[Lane; 4], twiddles: &[[Complex; 3]], power: &mut [f32; BINS]) {
    for (c, w) in twiddles.iter().enumerate().skip(1) {
        let z = |l: usize| Complex {
            re: lanes[l][2 * c - 1],
            im: lanes[l][2 * c],
        };
        let even = [z(0), times(z(2), w[1])];
        let odd = [times(z(1), w[0]), times(z(3), w[2])];
        let (sr0, dr0) = (even[0].re + even[1].re, even[0].re - even[1].re);
        let (si0, di0) = (even[0].im + even[1].im, even[0].im - even[1].im);
        let (sr1, dr1) = (odd[0].re + odd[1].re, odd[1].re - odd[0].re);
        let (si1, di1) = (odd[0].im + odd[1].im, odd[1].im - odd[0].im);
        power[c] = square(sr0 + sr1, si0 + si1);
        power[512 - c] = square(sr0 - sr1, si1 - si0);
        power[256 - c] = square(dr0 + di1, dr1 - di0);
        power[256 + c] = square(dr0 - di1, dr1 + di0);
    }
}

#[inline]
fn times_conjugate(a: Complex, w: Complex) -> Complex {
    Complex {
        re: a.re * w.re + a.im * w.im,
        im: a.im * w.re - a.re * w.im,
    }
}

#[inline]
fn times(a: Complex, w: Complex) -> Complex {
    Complex {
        re: a.re * w.re - a.im * w.im,
        im: a.im * w.re + a.re * w.im,
    }
}

#[inline]
fn real_butterfly(a: [Real; 4]) -> [Real; 4] {
    let odd = a[1] + a[3];
    let even = a[0] + a[2];
    [odd + even, a[0] - a[2], a[3] - a[1], even - odd]
}

#[inline]
fn last_butterfly(a: [Real; 4]) -> [Real; 4] {
    let ti = real(-HALF_SQRT_2) * (a[1] + a[3]);
    let tr = real(-HALF_SQRT_2) * (a[3] - a[1]);
    [tr + a[0], ti - a[2], a[0] - tr, ti + a[2]]
}

#[inline]
fn complex_butterfly([a, b, c, d]: [Complex; 4]) -> [Complex; 4] {
    let tr1 = b.re + d.re;
    let tr4 = d.re - b.re;
    let tr2 = a.re + c.re;
    let tr3 = a.re - c.re;
    let ti1 = b.im + d.im;
    let ti4 = b.im - d.im;
    let ti2 = a.im + c.im;
    let ti3 = a.im - c.im;
    [
        Complex {
            re: tr1 + tr2,
            im: ti1 + ti2,
        },
        Complex {
            re: tr3 - ti4,
            im: tr4 - ti3,
        },
        Complex {
            re: ti4 + tr3,
            im: tr4 + ti3,
        },
        Complex {
            re: tr2 - tr1,
            im: ti1 - ti2,
        },
    ]
}

#[inline]
fn store_edges<const IDO: usize>(out: &mut [Real], head: [Real; 4], tail: [Real; 4]) {
    assert_eq!(out.len(), 4 * IDO);
    out[0] = head[0];
    out[2 * IDO - 1] = head[1];
    out[2 * IDO] = head[2];
    out[4 * IDO - 1] = head[3];
    out[IDO - 1] = tail[0];
    out[IDO] = tail[1];
    out[3 * IDO - 1] = tail[2];
    out[3 * IDO] = tail[3];
}

#[inline]
fn store_mid<const IDO: usize>(out: &mut [Real], j: usize, v: [Complex; 4]) {
    let (up, down) = (2 * j - 1, IDO - 2 * j - 1);
    assert!(out.len() == 4 * IDO && j >= 1 && 2 * j < IDO);
    out[up] = v[0].re;
    out[up + 1] = v[0].im;
    out[down + IDO] = v[1].re;
    out[down + IDO + 1] = v[1].im;
    out[up + 2 * IDO] = v[2].re;
    out[up + 2 * IDO + 1] = v[2].im;
    out[down + 3 * IDO] = v[3].re;
    out[down + 3 * IDO + 1] = v[3].im;
}
