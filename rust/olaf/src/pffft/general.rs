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
// This file is a translation of PFFFT. Copyright (c) 2013  Julien Pommier,
// based on FFTPACKv4 by Paul N. Swarztrauber. FFTPACK license: see the top
// of `pffft.rs` and `src/vendored/pffft/pffft.h`.

//! General PFFFT setups (`pffft_new_setup` / `pffft_transform_ordered`):
//! real and complex transforms, forward and backward, for sizes made of
//! twos and fours.
//!
//! Two paths, as in C. The SIMD path treats the signal as four interleaved
//! lanes and finishes with PFFFT's 4×4 butterflies; C takes it on x86-64
//! (SSE) and ARM (NEON). The scalar path (`PFFFT_SIMD_DISABLE`) runs FFTPACK
//! on the whole signal; C takes it where it has no SIMD, notably
//! WebAssembly without `simd128`. The two round differently, so a build must
//! pick the path its C counterpart uses: [`Setup::new`] takes the scalar path
//! on `wasm32` and the SIMD path elsewhere.

#![allow(
    clippy::cast_precision_loss,
    reason = "sizes and indices convert to float exactly as in C"
)]
#![allow(clippy::many_single_char_names, reason = "PFFFT's and FFTPACK's names")]

use alloc::{vec, vec::Vec};
use core::hint::black_box;

use super::{
    cplx_mul, cplx_mul_conj, decompose, radf2, radf4, real_finalize, reversed_copy, rffti1, Lane,
    Trig, V4,
};
use crate::math::{cosf, sinf};

/// `pffft_transform_t`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    /// `PFFFT_REAL`: n real samples, spectrum packed as
    /// `[DC, Nyquist, re1, im1, ...]`.
    Real,
    /// `PFFFT_COMPLEX`: n interleaved complex values.
    Complex,
}

/// `pffft_direction_t`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// `PFFFT_FORWARD`.
    Forward,
    /// `PFFFT_BACKWARD`, unnormalised.
    Backward,
}

/// A PFFFT plan for one size and kind (`PFFFT_Setup`), with its own work
/// buffers.
pub struct Setup {
    n: usize,
    transform: Transform,
    simd: bool,
    factors: Vec<usize>,
    e: Vec<V4>,
    twiddle: Vec<f32>,
    v1: Vec<V4>,
    v2: Vec<V4>,
    /// The input of a backward transform as vectors.
    v3: Vec<V4>,
    s1: Vec<f32>,
    s2: Vec<f32>,
}

/// `pffft_new_setup`'s size checks: positive, at most 2^26 (C asserts
/// beyond that), and a multiple of the transform's block.
fn valid_size(n: usize, multiple: usize) -> bool {
    n > 0 && n <= 1 << 26 && n.is_multiple_of(multiple)
}

impl Setup {
    /// A plan on the path C uses on this target: scalar on `wasm32`, SIMD
    /// elsewhere. `None` for sizes PFFFT rejects or that have factors other
    /// than two and four.
    #[must_use]
    pub fn new(n: usize, transform: Transform) -> Option<Setup> {
        if cfg!(target_arch = "wasm32") {
            Setup::new_scalar(n, transform)
        } else {
            Setup::new_simd(n, transform)
        }
    }

    /// A plan on the SIMD path (C on x86-64 and ARM).
    #[must_use]
    pub fn new_simd(n: usize, transform: Transform) -> Option<Setup> {
        Setup::build(n, transform, true, cosf, sinf)
    }

    /// A plan on the scalar path (C built with `PFFFT_SIMD_DISABLE`).
    #[must_use]
    pub fn new_scalar(n: usize, transform: Transform) -> Option<Setup> {
        Setup::build(n, transform, false, cosf, sinf)
    }

    fn build(n: usize, transform: Transform, simd: bool, cosf: Trig, sinf: Trig) -> Option<Setup> {
        let lanes = if simd { 4 } else { 1 };
        let multiple = match transform {
            Transform::Real => 2 * lanes * lanes,
            Transform::Complex => lanes * lanes,
        };
        if !valid_size(n, multiple) {
            return None;
        }
        let ncvec = match transform {
            Transform::Real => n / 2,
            Transform::Complex => n,
        } / lanes;
        // e: (SIMD_SZ - 1) twiddles per complex vector for the 4x4 passes.
        let mut ef = vec![0f32; 2 * ncvec * (lanes - 1)];
        let pi = black_box(core::f32::consts::PI);
        for k in 0..ncvec {
            let (i, j) = (k / lanes, k % lanes);
            for m in 0..lanes - 1 {
                let a = (((-2.0 * pi) * (m + 1) as f32) * k as f32) / n as f32;
                ef[(2 * (i * 3 + m)) * lanes + j] = cosf(black_box(a));
                ef[(2 * (i * 3 + m) + 1) * lanes + j] = sinf(black_box(a));
            }
        }
        let m = n / lanes;
        let (factors, twiddle) = match transform {
            Transform::Real => {
                let f = decompose(m);
                let w = rffti1(m, &f, cosf, sinf);
                (f, w)
            }
            Transform::Complex => {
                let f = decompose_complex(m);
                let w = cffti1(m, &f, cosf, sinf);
                (f, w)
            }
        };
        if factors.iter().product::<usize>() != m || factors.iter().any(|&f| f != 2 && f != 4) {
            return None;
        }
        let (vlen, slen) = if simd { (2 * ncvec, 0) } else { (0, 2 * ncvec) };
        Some(Setup {
            n,
            transform,
            simd,
            factors,
            e: ef.chunks_exact(4).map(V4::load).collect(),
            twiddle,
            v1: vec![V4::default(); vlen],
            v2: vec![V4::default(); vlen],
            v3: vec![V4::default(); vlen],
            s1: vec![0.0; slen],
            s2: vec![0.0; slen],
        })
    }

    /// The transform size.
    #[must_use]
    pub fn size(&self) -> usize {
        self.n
    }

    /// Floats in the input and the output: n for real, 2n for complex.
    #[must_use]
    pub fn floats(&self) -> usize {
        match self.transform {
            Transform::Real => self.n,
            Transform::Complex => 2 * self.n,
        }
    }

    /// `pffft_transform_ordered`: `input` and `output` hold [`Setup::floats`]
    /// values each.
    ///
    /// # Panics
    ///
    /// If either buffer is shorter than that.
    pub fn transform_ordered(&mut self, input: &[f32], output: &mut [f32], direction: Direction) {
        let floats = self.floats();
        assert!(input.len() >= floats && output.len() >= floats);
        if self.simd {
            self.simd_transform(&input[..floats], &mut output[..floats], direction);
        } else {
            self.scalar_transform(&input[..floats], &mut output[..floats], direction);
        }
    }

    fn scalar_transform(&mut self, input: &[f32], output: &mut [f32], direction: Direction) {
        let n = self.n;
        let (a, b) = (&mut self.s1, &mut self.s2);
        match (self.transform, direction) {
            (Transform::Real, Direction::Forward) => {
                a.copy_from_slice(input);
                let in_a = rfftf1(n, &self.factors, &self.twiddle, a, b);
                let fft: &[f32] = if in_a { a } else { b };
                // zreorder_nosimd, forward: [r0 r1 i1 ... rN/2] -> [r0 rN/2 r1 i1 ...].
                output[0] = fft[0];
                output[1] = fft[n - 1];
                output[2..n].copy_from_slice(&fft[1..n - 1]);
            }
            (Transform::Real, Direction::Backward) => {
                a[0] = input[0];
                a[1..n - 1].copy_from_slice(&input[2..n]);
                a[n - 1] = input[1];
                let in_a = rfftb1(n, &self.factors, &self.twiddle, a, b);
                output.copy_from_slice(if in_a { a } else { b });
            }
            (Transform::Complex, _) => {
                a.copy_from_slice(input);
                let sign = if direction == Direction::Forward {
                    -1.0
                } else {
                    1.0
                };
                let in_a = cfftf1(n, &self.factors, &self.twiddle, a, b, sign);
                output.copy_from_slice(if in_a { a } else { b });
            }
        }
    }

    fn simd_transform(&mut self, input: &[f32], output: &mut [f32], direction: Direction) {
        let n = self.n;
        let ncvec = self.v1.len() / 2;
        let (a, b, vin) = (&mut self.v1, &mut self.v2, &mut self.v3);
        match (self.transform, direction) {
            (Transform::Real, Direction::Forward) => {
                for (v, c) in a.iter_mut().zip(input.chunks_exact(4)) {
                    *v = V4::load(c);
                }
                let in_a = rfftf1(2 * ncvec, &self.factors, &self.twiddle, a, b);
                let (fft, fin) = if in_a { (a, b) } else { (b, a) };
                real_finalize(ncvec, fft, fin, &self.e);
                // zreorder, forward.
                let dk = n / 32;
                for k in 0..dk {
                    let (x, y) = V4::interleave2(fin[k * 8], fin[k * 8 + 1]);
                    fft[2 * k] = x;
                    fft[2 * k + 1] = y;
                    let (x, y) = V4::interleave2(fin[k * 8 + 4], fin[k * 8 + 5]);
                    fft[2 * (2 * dk + k)] = x;
                    fft[2 * (2 * dk + k) + 1] = y;
                }
                reversed_copy(dk, &fin[2..], 8, fft, n / 8);
                reversed_copy(dk, &fin[6..], 8, fft, n / 4);
                store(fft, output);
            }
            (Transform::Real, Direction::Backward) => {
                for (v, c) in vin.iter_mut().zip(input.chunks_exact(4)) {
                    *v = V4::load(c);
                }
                // zreorder, backward.
                let dk = n / 32;
                for k in 0..dk {
                    let (x, y) = V4::uninterleave2(vin[2 * k], vin[2 * k + 1]);
                    a[k * 8] = x;
                    a[k * 8 + 1] = y;
                    let (x, y) =
                        V4::uninterleave2(vin[2 * (2 * dk + k)], vin[2 * (2 * dk + k) + 1]);
                    a[k * 8 + 4] = x;
                    a[k * 8 + 5] = y;
                }
                unreversed_copy(dk, &vin[n / 16..], a, n / 4 - 6);
                unreversed_copy(dk, &vin[3 * n / 16..], a, n / 4 - 2);
                real_preprocess(ncvec, a, b, &self.e);
                let in_b = rfftb1(2 * ncvec, &self.factors, &self.twiddle, b, a);
                store(if in_b { b } else { a }, output);
            }
            (Transform::Complex, Direction::Forward) => {
                for k in 0..ncvec {
                    let x = V4::load(&input[8 * k..]);
                    let y = V4::load(&input[8 * k + 4..]);
                    let (r, i) = V4::uninterleave2(x, y);
                    a[2 * k] = r;
                    a[2 * k + 1] = i;
                }
                let in_a = cfftf1(ncvec, &self.factors, &self.twiddle, a, b, -1.0);
                let (fft, fin) = if in_a { (a, b) } else { (b, a) };
                cplx_finalize(ncvec, fft, fin, &self.e);
                // zreorder, forward.
                for k in 0..ncvec {
                    let kk = k / 4 + (k % 4) * (ncvec / 4);
                    let (x, y) = V4::interleave2(fin[2 * k], fin[2 * k + 1]);
                    fft[2 * kk] = x;
                    fft[2 * kk + 1] = y;
                }
                store(fft, output);
            }
            (Transform::Complex, Direction::Backward) => {
                for (v, c) in vin.iter_mut().zip(input.chunks_exact(4)) {
                    *v = V4::load(c);
                }
                // zreorder, backward.
                for k in 0..ncvec {
                    let kk = k / 4 + (k % 4) * (ncvec / 4);
                    let (x, y) = V4::uninterleave2(vin[2 * kk], vin[2 * kk + 1]);
                    a[2 * k] = x;
                    a[2 * k + 1] = y;
                }
                cplx_preprocess(ncvec, a, b, &self.e);
                let in_b = cfftf1(ncvec, &self.factors, &self.twiddle, b, a, 1.0);
                let fft = if in_b { b } else { a };
                for k in 0..ncvec {
                    let (x, y) = V4::interleave2(fft[2 * k], fft[2 * k + 1]);
                    fft[2 * k] = x;
                    fft[2 * k + 1] = y;
                }
                store(fft, output);
            }
        }
    }
}

fn store(v: &[V4], out: &mut [f32]) {
    for (o, x) in out.chunks_exact_mut(4).zip(v) {
        x.store(o);
    }
}

/// `decompose` with the complex order of trial factors (5, 3, 4, 2). For
/// sizes made of twos and fours it gives the same factors as the real one.
fn decompose_complex(n: usize) -> Vec<usize> {
    let mut factors = Vec::new();
    let mut nl = n;
    for ntry in [5, 3, 4, 2] {
        while nl != 1 && nl.is_multiple_of(ntry) {
            factors.push(ntry);
            nl /= ntry;
            if ntry == 2 && factors.len() != 1 {
                factors.pop();
                factors.insert(0, 2);
            }
        }
    }
    factors
}

/// `cffti1_ps`: twiddles of the complex transform, in single precision.
fn cffti1(n: usize, factors: &[usize], cosf: Trig, sinf: Trig) -> Vec<f32> {
    let mut wa = vec![0f32; 2 * n];
    let pi = black_box(core::f32::consts::PI);
    let argh = (2.0 * pi) / n as f32;
    let mut i = 1;
    let mut l1 = 1;
    for &ip in factors {
        let l2 = l1 * ip;
        let ido = n / l2;
        let idot = ido + ido + 2;
        let mut ld = 0;
        for _ in 1..ip {
            let mut fi = 0;
            wa[i - 1] = 1.0;
            wa[i] = 0.0;
            ld += l1;
            let argld = ld as f32 * argh;
            let mut ii = 4;
            while ii <= idot {
                i += 2;
                fi += 1;
                wa[i - 1] = cosf(black_box(fi as f32 * argld));
                wa[i] = sinf(black_box(fi as f32 * argld));
                ii += 2;
            }
        }
        l1 = l2;
    }
    wa
}

/// `rfftf1_ps` on `n` lanes held in `a`. Returns whether the result is in `a`.
fn rfftf1<L: Lane>(n: usize, factors: &[usize], wa: &[f32], a: &mut [L], b: &mut [L]) -> bool {
    let mut l2 = n;
    let mut iw = n - 1;
    let mut in_a = true;
    for &ip in factors.iter().rev() {
        let l1 = l2 / ip;
        let ido = n / l2;
        iw -= (ip - 1) * ido;
        let (src, dst) = if in_a { (&*a, &mut *b) } else { (&*b, &mut *a) };
        if ip == 4 {
            radf4(
                ido,
                l1,
                src,
                dst,
                &wa[iw..],
                &wa[iw + ido..],
                &wa[iw + 2 * ido..],
            );
        } else {
            radf2(ido, l1, src, dst, &wa[iw..]);
        }
        l2 = l1;
        in_a = !in_a;
    }
    in_a
}

/// `rfftb1_ps` on `n` lanes held in `a`. Returns whether the result is in `a`.
fn rfftb1<L: Lane>(n: usize, factors: &[usize], wa: &[f32], a: &mut [L], b: &mut [L]) -> bool {
    let mut l1 = 1;
    let mut iw = 0;
    let mut in_a = true;
    for &ip in factors {
        let l2 = ip * l1;
        let ido = n / l2;
        let (src, dst) = if in_a { (&*a, &mut *b) } else { (&*b, &mut *a) };
        if ip == 4 {
            radb4(
                ido,
                l1,
                src,
                dst,
                &wa[iw..],
                &wa[iw + ido..],
                &wa[iw + 2 * ido..],
            );
        } else {
            radb2(ido, l1, src, dst, &wa[iw..]);
        }
        l1 = l2;
        iw += (ip - 1) * ido;
        in_a = !in_a;
    }
    in_a
}

/// `cfftf1_ps` on `n` complex lanes (2n lanes) held in `a`, with
/// `sign` -1 forward and +1 backward. Returns whether the result is in `a`.
fn cfftf1<L: Lane>(
    n: usize,
    factors: &[usize],
    wa: &[f32],
    a: &mut [L],
    b: &mut [L],
    sign: f32,
) -> bool {
    let mut l1 = 1;
    let mut iw = 0;
    let mut in_a = true;
    for &ip in factors {
        let l2 = ip * l1;
        let ido = n / l2;
        let idot = ido + ido;
        let (src, dst) = if in_a { (&*a, &mut *b) } else { (&*b, &mut *a) };
        if ip == 4 {
            passf4(
                idot,
                l1,
                src,
                dst,
                &wa[iw..],
                &wa[iw + idot..],
                &wa[iw + 2 * idot..],
                sign,
            );
        } else {
            passf2(idot, l1, src, dst, &wa[iw..], sign);
        }
        l1 = l2;
        iw += (ip - 1) * idot;
        in_a = !in_a;
    }
    in_a
}

fn radb2<L: Lane>(ido: usize, l1: usize, cc: &[L], ch: &mut [L], wa1: &[f32]) {
    let l1ido = l1 * ido;
    assert!(cc.len() >= 2 * l1ido && ch.len() >= 2 * l1ido);
    assert!(ido < 2 || wa1.len() >= ido - 1);
    let mut k = 0;
    while k < l1ido {
        let (a, b) = (rd!(cc, 2 * k), rd!(cc, 2 * (k + ido) - 1));
        wr!(ch, k, a + b);
        wr!(ch, k + l1ido, a - b);
        k += ido;
    }
    // Plans only use factors 2 and 4, with the 2 first, so ido is 1 or an
    // even number of at least 4 here: C's ido == 2 and odd-ido paths are
    // unreachable.
    if ido % 2 == 1 {
        return;
    }
    {
        let mut k = 0;
        while k < l1ido {
            let mut i = 2;
            while i < ido {
                let (a, b) = (rd!(cc, i - 1 + 2 * k), rd!(cc, 2 * (k + ido) - i - 1));
                let (c, d) = (rd!(cc, i + 2 * k), rd!(cc, 2 * (k + ido) - i));
                wr!(ch, i - 1 + k, a + b);
                let mut tr2 = a - b;
                wr!(ch, i + k, c - d);
                let mut ti2 = c + d;
                cplx_mul(
                    &mut tr2,
                    &mut ti2,
                    L::splat(rd!(wa1, i - 2)),
                    L::splat(rd!(wa1, i - 1)),
                );
                wr!(ch, i - 1 + k + l1ido, tr2);
                wr!(ch, i + k + l1ido, ti2);
                i += 2;
            }
            k += ido;
        }
    }
    let mut k = 0;
    while k < l1ido {
        let (a, b) = (rd!(cc, 2 * k + ido - 1), rd!(cc, 2 * k + ido));
        wr!(ch, k + ido - 1, a + a);
        wr!(ch, k + ido - 1 + l1ido, L::splat(-2.0) * b);
        k += ido;
    }
}

#[allow(clippy::too_many_arguments, reason = "the FFTPACK kernel signature")]
fn radb4<L: Lane>(
    ido: usize,
    l1: usize,
    cc: &[L],
    ch: &mut [L],
    wa1: &[f32],
    wa2: &[f32],
    wa3: &[f32],
) {
    const MINUS_SQRT2: f32 = -core::f32::consts::SQRT_2;
    let l1ido = l1 * ido;
    assert!(cc.len() >= 4 * l1ido && ch.len() >= 4 * l1ido);
    assert!(ido < 2 || (wa1.len() >= ido - 1 && wa2.len() >= ido - 1 && wa3.len() >= ido - 1));
    let two = L::splat(2.0);
    let (mut c0, mut h0) = (0, 0);
    while h0 < l1ido {
        let (a, b) = (rd!(cc, c0), rd!(cc, c0 + 4 * ido - 1));
        let (c, d) = (rd!(cc, c0 + 2 * ido), rd!(cc, c0 + 2 * ido - 1));
        let tr3 = two * d;
        let tr2 = a + b;
        let tr1 = a - b;
        let tr4 = two * c;
        wr!(ch, h0, tr2 + tr3);
        wr!(ch, h0 + 2 * l1ido, tr2 - tr3);
        wr!(ch, h0 + l1ido, tr1 - tr4);
        wr!(ch, h0 + 3 * l1ido, tr1 + tr4);
        c0 += 4 * ido;
        h0 += ido;
    }
    // As in radb2, ido is 1 or an even number of at least 4.
    if ido % 2 == 1 {
        return;
    }
    {
        let mut k = 0;
        while k < l1ido {
            // pc = cc - 1 + 4k, ph = ch + k + 1.
            let pc = 4 * k;
            for i in (2..ido).step_by(2) {
                let p = |j: usize| pc + j - 1;
                let tr1 = rd!(cc, p(i)) - rd!(cc, p(4 * ido - i));
                let tr2 = rd!(cc, p(i)) + rd!(cc, p(4 * ido - i));
                let ti4 = rd!(cc, p(2 * ido + i)) - rd!(cc, p(2 * ido - i));
                let tr3 = rd!(cc, p(2 * ido + i)) + rd!(cc, p(2 * ido - i));
                let ph = k + 1 + (i - 2);
                wr!(ch, ph, tr2 + tr3);
                let mut cr3 = tr2 - tr3;
                let ti3 = rd!(cc, p(2 * ido + i + 1)) - rd!(cc, p(2 * ido - i + 1));
                let tr4 = rd!(cc, p(2 * ido + i + 1)) + rd!(cc, p(2 * ido - i + 1));
                let mut cr2 = tr1 - tr4;
                let mut cr4 = tr1 + tr4;
                let ti1 = rd!(cc, p(i + 1)) + rd!(cc, p(4 * ido - i + 1));
                let ti2 = rd!(cc, p(i + 1)) - rd!(cc, p(4 * ido - i + 1));
                wr!(ch, ph + 1, ti2 + ti3);
                let mut ci3 = ti2 - ti3;
                let mut ci2 = ti1 + ti4;
                let mut ci4 = ti1 - ti4;
                cplx_mul(
                    &mut cr2,
                    &mut ci2,
                    L::splat(rd!(wa1, i - 2)),
                    L::splat(rd!(wa1, i - 1)),
                );
                wr!(ch, ph + l1ido, cr2);
                wr!(ch, ph + l1ido + 1, ci2);
                cplx_mul(
                    &mut cr3,
                    &mut ci3,
                    L::splat(rd!(wa2, i - 2)),
                    L::splat(rd!(wa2, i - 1)),
                );
                wr!(ch, ph + 2 * l1ido, cr3);
                wr!(ch, ph + 2 * l1ido + 1, ci3);
                cplx_mul(
                    &mut cr4,
                    &mut ci4,
                    L::splat(rd!(wa3, i - 2)),
                    L::splat(rd!(wa3, i - 1)),
                );
                wr!(ch, ph + 3 * l1ido, cr4);
                wr!(ch, ph + 3 * l1ido + 1, ci4);
            }
            k += ido;
        }
    }
    let minus_sqrt2 = L::splat(MINUS_SQRT2);
    let mut k = 0;
    while k < l1ido {
        let i0 = 4 * k + ido;
        let (c, d) = (rd!(cc, i0 - 1), rd!(cc, i0 + 2 * ido - 1));
        let (a, b) = (rd!(cc, i0), rd!(cc, i0 + 2 * ido));
        let tr1 = c - d;
        let tr2 = c + d;
        let ti1 = b + a;
        let ti2 = b - a;
        wr!(ch, ido - 1 + k, tr2 + tr2);
        wr!(ch, ido - 1 + k + l1ido, minus_sqrt2 * (ti1 - tr1));
        wr!(ch, ido - 1 + k + 2 * l1ido, ti2 + ti2);
        wr!(ch, ido - 1 + k + 3 * l1ido, minus_sqrt2 * (ti1 + tr1));
        k += ido;
    }
}

fn passf2<L: Lane>(ido: usize, l1: usize, cc: &[L], ch: &mut [L], wa1: &[f32], fsign: f32) {
    // Plans put their only factor 2 first, so this pass sees l1 = 1 and
    // C's loop over l1 runs once.
    debug_assert_eq!(l1, 1);
    let l1ido = l1 * ido;
    assert!(cc.len() >= 2 * l1ido && ch.len() >= 2 * l1ido);
    assert!(ido <= 2 || wa1.len() >= ido);
    if ido <= 2 {
        wr!(ch, 0, rd!(cc, 0) + rd!(cc, ido));
        wr!(ch, l1ido, rd!(cc, 0) - rd!(cc, ido));
        wr!(ch, 1, rd!(cc, 1) + rd!(cc, ido + 1));
        wr!(ch, l1ido + 1, rd!(cc, 1) - rd!(cc, ido + 1));
        return;
    }
    let mut i = 0;
    while i < ido {
        let mut tr2 = rd!(cc, i) - rd!(cc, i + ido);
        let mut ti2 = rd!(cc, i + 1) - rd!(cc, i + ido + 1);
        let wr = L::splat(rd!(wa1, i));
        let wi = L::splat(fsign) * L::splat(rd!(wa1, i + 1));
        wr!(ch, i, rd!(cc, i) + rd!(cc, i + ido));
        wr!(ch, i + 1, rd!(cc, i + 1) + rd!(cc, i + ido + 1));
        cplx_mul(&mut tr2, &mut ti2, wr, wi);
        wr!(ch, i + l1ido, tr2);
        wr!(ch, i + l1ido + 1, ti2);
        i += 2;
    }
}

#[allow(clippy::too_many_arguments, reason = "the FFTPACK kernel signature")]
#[allow(clippy::similar_names, reason = "FFTPACK's names")]
fn passf4<L: Lane>(
    ido: usize,
    l1: usize,
    cc: &[L],
    ch: &mut [L],
    wa1: &[f32],
    wa2: &[f32],
    wa3: &[f32],
    fsign: f32,
) {
    let l1ido = l1 * ido;
    assert!(cc.len() >= 4 * l1ido && ch.len() >= 4 * l1ido);
    assert!(ido == 2 || (wa1.len() >= ido && wa2.len() >= ido && wa3.len() >= ido));
    let sign = L::splat(fsign);
    let (mut c, mut h) = (0, 0);
    while h < l1ido {
        if ido == 2 {
            let tr1 = rd!(cc, c) - rd!(cc, c + 2 * ido);
            let tr2 = rd!(cc, c) + rd!(cc, c + 2 * ido);
            let ti1 = rd!(cc, c + 1) - rd!(cc, c + 2 * ido + 1);
            let ti2 = rd!(cc, c + 1) + rd!(cc, c + 2 * ido + 1);
            let ti4 = (rd!(cc, c + ido) - rd!(cc, c + 3 * ido)) * sign;
            let tr4 = (rd!(cc, c + 3 * ido + 1) - rd!(cc, c + ido + 1)) * sign;
            let tr3 = rd!(cc, c + ido) + rd!(cc, c + 3 * ido);
            let ti3 = rd!(cc, c + ido + 1) + rd!(cc, c + 3 * ido + 1);
            wr!(ch, h, tr2 + tr3);
            wr!(ch, h + 1, ti2 + ti3);
            wr!(ch, h + l1ido, tr1 + tr4);
            wr!(ch, h + l1ido + 1, ti1 + ti4);
            wr!(ch, h + 2 * l1ido, tr2 - tr3);
            wr!(ch, h + 2 * l1ido + 1, ti2 - ti3);
            wr!(ch, h + 3 * l1ido, tr1 - tr4);
            wr!(ch, h + 3 * l1ido + 1, ti1 - ti4);
        } else {
            let mut i = 0;
            while i < ido {
                let x = |j: usize| rd!(cc, c + i + j);
                let tr1 = x(0) - x(2 * ido);
                let tr2 = x(0) + x(2 * ido);
                let ti1 = x(1) - x(2 * ido + 1);
                let ti2 = x(1) + x(2 * ido + 1);
                let tr4 = (x(3 * ido + 1) - x(ido + 1)) * sign;
                let ti4 = (x(ido) - x(3 * ido)) * sign;
                let tr3 = x(ido) + x(3 * ido);
                let ti3 = x(ido + 1) + x(3 * ido + 1);

                wr!(ch, h + i, tr2 + tr3);
                let mut cr3 = tr2 - tr3;
                wr!(ch, h + i + 1, ti2 + ti3);
                let mut ci3 = ti2 - ti3;

                let mut cr2 = tr1 + tr4;
                let mut cr4 = tr1 - tr4;
                let mut ci2 = ti1 + ti4;
                let mut ci4 = ti1 - ti4;
                let (wr1, wi1) = (rd!(wa1, i), fsign * rd!(wa1, i + 1));
                cplx_mul(&mut cr2, &mut ci2, L::splat(wr1), L::splat(wi1));
                let (wr2, wi2) = (rd!(wa2, i), fsign * rd!(wa2, i + 1));
                wr!(ch, h + i + l1ido, cr2);
                wr!(ch, h + i + l1ido + 1, ci2);
                cplx_mul(&mut cr3, &mut ci3, L::splat(wr2), L::splat(wi2));
                let (wr3, wi3) = (rd!(wa3, i), fsign * rd!(wa3, i + 1));
                wr!(ch, h + i + 2 * l1ido, cr3);
                wr!(ch, h + i + 2 * l1ido + 1, ci3);
                cplx_mul(&mut cr4, &mut ci4, L::splat(wr3), L::splat(wi3));
                wr!(ch, h + i + 3 * l1ido, cr4);
                wr!(ch, h + i + 3 * l1ido + 1, ci4);
                i += 2;
            }
        }
        h += ido;
        c += 4 * ido;
    }
}

/// `unreversed_copy` with an output stride of -8 vectors, writing its first
/// pair at `out[first..first + 2]`.
fn unreversed_copy(count: usize, input: &[V4], out: &mut [V4], first: usize) {
    let g0 = input[0];
    let mut g1 = g0;
    let mut p = 1;
    let mut o = first;
    for _ in 1..count {
        let (mut h0, h1) = (input[p], input[p + 1]);
        p += 2;
        g1 = V4::swap_hl(g1, h0);
        h0 = V4::swap_hl(h0, h1);
        let (x, y) = V4::uninterleave2(h0, g1);
        out[o] = x;
        out[o + 1] = y;
        o -= 8;
        g1 = h1;
    }
    let mut h0 = input[p];
    let h1 = g0;
    g1 = V4::swap_hl(g1, h0);
    h0 = V4::swap_hl(h0, h1);
    let (x, y) = V4::uninterleave2(h0, g1);
    out[o] = x;
    out[o + 1] = y;
}

fn cplx_finalize(ncvec: usize, input: &[V4], out: &mut [V4], e: &[V4]) {
    for k in 0..ncvec / 4 {
        let v = &input[8 * k..8 * k + 8];
        let (mut r0, mut i0, mut r1, mut i1) = (v[0], v[1], v[2], v[3]);
        let (mut r2, mut i2, mut r3, mut i3) = (v[4], v[5], v[6], v[7]);
        V4::transpose4(&mut r0, &mut r1, &mut r2, &mut r3);
        V4::transpose4(&mut i0, &mut i1, &mut i2, &mut i3);
        cplx_mul(&mut r1, &mut i1, e[k * 6], e[k * 6 + 1]);
        cplx_mul(&mut r2, &mut i2, e[k * 6 + 2], e[k * 6 + 3]);
        cplx_mul(&mut r3, &mut i3, e[k * 6 + 4], e[k * 6 + 5]);
        let (sr0, dr0) = (r0 + r2, r0 - r2);
        let (sr1, dr1) = (r1 + r3, r1 - r3);
        let (si0, di0) = (i0 + i2, i0 - i2);
        let (si1, di1) = (i1 + i3, i1 - i3);
        let o = &mut out[8 * k..8 * k + 8];
        o[0] = sr0 + sr1;
        o[1] = si0 + si1;
        o[2] = dr0 + di1;
        o[3] = di0 - dr1;
        o[4] = sr0 - sr1;
        o[5] = si0 - si1;
        o[6] = dr0 - di1;
        o[7] = di0 + dr1;
    }
}

fn cplx_preprocess(ncvec: usize, input: &[V4], out: &mut [V4], e: &[V4]) {
    for k in 0..ncvec / 4 {
        let v = &input[8 * k..8 * k + 8];
        let (r0, i0, r1, i1) = (v[0], v[1], v[2], v[3]);
        let (r2, i2, r3, i3) = (v[4], v[5], v[6], v[7]);
        let (sr0, dr0) = (r0 + r2, r0 - r2);
        let (sr1, dr1) = (r1 + r3, r1 - r3);
        let (si0, di0) = (i0 + i2, i0 - i2);
        let (si1, di1) = (i1 + i3, i1 - i3);
        let (mut r0, mut i0) = (sr0 + sr1, si0 + si1);
        let (mut r1, mut i1) = (dr0 - di1, di0 + dr1);
        let (mut r2, mut i2) = (sr0 - sr1, si0 - si1);
        let (mut r3, mut i3) = (dr0 + di1, di0 - dr1);
        cplx_mul_conj(&mut r1, &mut i1, e[k * 6], e[k * 6 + 1]);
        cplx_mul_conj(&mut r2, &mut i2, e[k * 6 + 2], e[k * 6 + 3]);
        cplx_mul_conj(&mut r3, &mut i3, e[k * 6 + 4], e[k * 6 + 5]);
        V4::transpose4(&mut r0, &mut r1, &mut r2, &mut r3);
        V4::transpose4(&mut i0, &mut i1, &mut i2, &mut i3);
        out[8 * k..8 * k + 8].copy_from_slice(&[r0, i0, r1, i1, r2, i2, r3, i3]);
    }
}

/// `pffft_real_preprocess_4x4`: the eight output vectors of one block (the
/// first block drops the first two).
#[allow(clippy::similar_names, reason = "PFFFT's names")]
fn real_preprocess_4x4(v: &[V4], e: &[V4]) -> [V4; 8] {
    let (r0, i0, r1, i1) = (v[0], v[1], v[2], v[3]);
    let (r2, i2, r3, i3) = (v[4], v[5], v[6], v[7]);
    let (sr0, dr0) = (r0 + r3, r0 - r3);
    let (sr1, dr1) = (r1 + r2, r1 - r2);
    let (si0, di0) = (i0 + i3, i0 - i3);
    let (si1, di1) = (i1 + i2, i1 - i2);
    let mut r0 = sr0 + sr1;
    let mut r2 = sr0 - sr1;
    let mut r1 = dr0 - si1;
    let mut r3 = dr0 + si1;
    let mut i0 = di0 - di1;
    let mut i2 = di0 + di1;
    let mut i1 = si0 - dr1;
    let mut i3 = si0 + dr1;
    cplx_mul_conj(&mut r1, &mut i1, e[0], e[1]);
    cplx_mul_conj(&mut r2, &mut i2, e[2], e[3]);
    cplx_mul_conj(&mut r3, &mut i3, e[4], e[5]);
    V4::transpose4(&mut r0, &mut r1, &mut r2, &mut r3);
    V4::transpose4(&mut i0, &mut i1, &mut i2, &mut i3);
    [r0, i0, r1, i1, r2, i2, r3, i3]
}

#[allow(clippy::similar_names, reason = "PFFFT's names")]
fn real_preprocess(ncvec: usize, input: &[V4], out: &mut [V4], e: &[V4]) {
    let dk = ncvec / 4;
    let mut xr = [0f32; 4];
    let mut xi = [0f32; 4];
    for k in 0..4 {
        xr[k] = input[2 * k].to_array()[0];
        xi[k] = input[2 * k + 1].to_array()[0];
    }
    let first = real_preprocess_4x4(&input[0..8], &e[0..6]);
    out[1..7].copy_from_slice(&first[2..]);
    for k in 1..dk {
        let block = real_preprocess_4x4(&input[8 * k..8 * k + 8], &e[k * 6..k * 6 + 6]);
        out[8 * k - 1..8 * k + 7].copy_from_slice(&block);
    }
    let s = core::f32::consts::SQRT_2;
    let cr0 = (xr[0] + xi[0]) + 2.0 * xr[2];
    let cr1 = (xr[0] - xi[0]) - 2.0 * xi[2];
    let cr2 = (xr[0] + xi[0]) - 2.0 * xr[2];
    let cr3 = (xr[0] - xi[0]) + 2.0 * xi[2];
    out[0] = V4::load(&[cr0, cr1, cr2, cr3]);
    let ci0 = 2.0 * (xr[1] + xr[3]);
    let ci1 = s * (xr[1] - xr[3]) - s * (xi[1] + xi[3]);
    let ci2 = 2.0 * (xi[3] - xi[1]);
    let ci3 = -s * (xr[1] - xr[3]) - s * (xi[1] + xi[3]);
    out[2 * ncvec - 1] = V4::load(&[ci0, ci1, ci2, ci3]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complex_factors_put_the_two_first() {
        assert_eq!(decompose_complex(2), [2]);
        assert_eq!(decompose_complex(8), [2, 4]);
        assert_eq!(decompose_complex(16), [4, 4]);
        assert_eq!(decompose_complex(32), [2, 4, 4]);
        assert_eq!(decompose_complex(120), [2, 5, 3, 4]);
    }

    #[test]
    fn sizes_follow_c() {
        crate::test_util::time_limited(|| {
            assert!(valid_size(1 << 26, 32));
            assert!(!valid_size((1 << 26) + 32, 32));
            assert!(!valid_size(0, 32));
            assert!(!valid_size(48, 32));
            assert!(valid_size(64, 32));
            assert!(valid_size(16, 16));
        });
    }

    fn signal(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                f32::from_bits(0x3f00_0000 | (s >> 9)) - 0.75
            })
            .collect()
    }

    /// A slow DFT in double precision. Real input: `x` holds n reals; complex
    /// input: n interleaved pairs. Returns n complex values.
    fn dft(x: &[f32], n: usize, complex: bool, sign: f64) -> Vec<(f64, f64)> {
        let samples: Vec<(f64, f64)> = if complex {
            x.chunks_exact(2)
                .map(|c| (f64::from(c[0]), f64::from(c[1])))
                .collect()
        } else {
            x.iter().map(|&re| (f64::from(re), 0.0)).collect()
        };
        (0..n)
            .map(|k| {
                let (mut re, mut im) = (0.0, 0.0);
                for (t, (xr, xi)) in samples.iter().enumerate() {
                    let a = sign * 2.0 * core::f64::consts::PI * (k * t % n) as f64 / n as f64;
                    re += xr * a.cos() - xi * a.sin();
                    im += xr * a.sin() + xi * a.cos();
                }
                (re, im)
            })
            .collect()
    }

    fn close(a: f64, b: f64, n: usize) -> bool {
        (a - b).abs() < 1e-3 * n as f64
    }

    fn check_real(mut s: Setup) {
        let n = s.size();
        let x = signal(n, u32::try_from(n).unwrap());
        let mut y = vec![0.0; n];
        s.transform_ordered(&x, &mut y, Direction::Forward);
        let want = dft(&x, n, false, -1.0);
        assert!(close(f64::from(y[0]), want[0].0, n), "dc {n}");
        assert!(close(f64::from(y[1]), want[n / 2].0, n), "nyquist {n}");
        for k in 1..n / 2 {
            assert!(close(f64::from(y[2 * k]), want[k].0, n), "re {k} of {n}");
            assert!(
                close(f64::from(y[2 * k + 1]), want[k].1, n),
                "im {k} of {n}"
            );
        }
        let mut back = vec![0.0; n];
        s.transform_ordered(&y, &mut back, Direction::Backward);
        for (b, a) in back.iter().zip(&x) {
            assert!(
                close(f64::from(*b), f64::from(*a) * n as f64, n),
                "inverse of {n}"
            );
        }
    }

    fn check_complex(mut s: Setup) {
        let n = s.size();
        let x = signal(2 * n, 7 + u32::try_from(n).unwrap());
        let mut y = vec![0.0; 2 * n];
        s.transform_ordered(&x, &mut y, Direction::Forward);
        let want = dft(&x, n, true, -1.0);
        for k in 0..n {
            assert!(close(f64::from(y[2 * k]), want[k].0, n), "re {k} of {n}");
            assert!(
                close(f64::from(y[2 * k + 1]), want[k].1, n),
                "im {k} of {n}"
            );
        }
        let mut back = vec![0.0; 2 * n];
        s.transform_ordered(&y, &mut back, Direction::Backward);
        for (b, a) in back.iter().zip(&x) {
            assert!(
                close(f64::from(*b), f64::from(*a) * n as f64, n),
                "inverse of {n}"
            );
        }
    }

    #[test]
    fn real_transforms_match_a_dft() {
        crate::test_util::time_limited(|| {
            for n in [32, 64, 128, 256, 512] {
                check_real(Setup::new_simd(n, Transform::Real).unwrap());
                check_real(Setup::new_scalar(n, Transform::Real).unwrap());
            }
            for n in [2, 4, 8, 16] {
                check_real(Setup::new_scalar(n, Transform::Real).unwrap());
            }
        });
    }

    #[test]
    fn complex_transforms_match_a_dft() {
        crate::test_util::time_limited(|| {
            for n in [16, 32, 64, 128, 256] {
                check_complex(Setup::new_simd(n, Transform::Complex).unwrap());
                check_complex(Setup::new_scalar(n, Transform::Complex).unwrap());
            }
            for n in [1, 2, 4, 8] {
                check_complex(Setup::new_scalar(n, Transform::Complex).unwrap());
            }
        });
    }

    #[test]
    fn simd_real_forward_matches_the_1024_plan() {
        crate::test_util::time_limited(|| {
            let x = signal(1024, 5);
            let mut want = vec![0.0; 1024];
            super::super::Pffft::new(1024)
                .unwrap()
                .forward(&x, &mut want);
            let mut got = vec![0.0; 1024];
            Setup::new_simd(1024, Transform::Real)
                .unwrap()
                .transform_ordered(&x, &mut got, Direction::Forward);
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&want), bits(&got));
        });
    }

    #[test]
    fn rejects_unsupported_sizes() {
        crate::test_util::time_limited(|| {
            assert!(Setup::new_simd(0, Transform::Real).is_none());
            assert!(Setup::new_simd(48, Transform::Real).is_none());
            assert!(Setup::new_simd(24, Transform::Complex).is_none());
            assert!(Setup::new_scalar(96, Transform::Real).is_none());
            assert!(Setup::new_scalar(4, Transform::Complex).is_some());
        });
    }
}
