// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
//
// This file is a translation of cgaborator (gbr) v0.1.1 (`gbr_analyze.c`,
// `gbr_vector.c`, `gbr_fft.c`). Gaborator: Copyright (C) 1992-2023 Andreas
// Gustafsson. C port portions Copyright (C) 2026 Joren Six. Rust port:
// Copyright (C) 2026 the olaf-rs contributors. Licensed under the GNU Affero
// General Public License, version 3 only. See `src/vendored/gbr/LICENSE`.

//! `gbr_analyzer_analyze`: sliced, multirate analysis into dense
//! coefficient rows.

use alloc::{vec, vec::Vec};
use core::ops::Range;

use super::{m, Analyzer};
use crate::pffft::{Direction, Setup};

#[cfg(test)]
mod cases;

/// `Gbr_Band_Coefs`: interleaved complex coefficients for indices
/// `lo..hi`.
#[derive(Default)]
struct BandCoefs {
    lo: i64,
    hi: i64,
    data: Vec<f32>,
}

/// `Gbr_Coefs`: every band's coefficients.
///
/// C also keeps, per group of bands with the same step, the union of the
/// 256-coefficient slices its bands touched, and reads zero outside it.
/// Storage outside the ranges that `add` wrote is zero here too, so reads
/// give the same magnitudes without that bookkeeping.
pub(crate) struct Coefs {
    bands: Vec<BandCoefs>,
    wanted: Vec<Range<i64>>,
}

impl BandCoefs {
    /// `reserve_band`: grow to cover `i0..i1`, leaving zeroed room in the
    /// direction of growth.
    fn reserve(&mut self, i0: i64, i1: i64) {
        let has = !self.data.is_empty();
        if has && i0 >= self.lo && i1 <= self.hi {
            return;
        }
        let (mut lo, mut hi) = if has {
            (self.lo.min(i0), self.hi.max(i1))
        } else {
            (i0, i1)
        };
        // At least double the capacity (C adds the spare only when it is
        // positive; a zero spare changes nothing).
        let spare = (2 * (self.hi - self.lo) - (hi - lo)).max(0);
        if lo < self.lo {
            lo -= spare;
        } else {
            hi += spare;
        }
        // Reuse the storage: growth upwards extends it in place, growth
        // downwards moves the old coefficients up.
        let len = 2 * (hi - lo) as usize;
        if has {
            let (at, old) = (2 * (self.lo - lo) as usize, self.data.len());
            self.data.resize(len, 0.0);
            self.data.copy_within(..old, at);
            self.data[..at].fill(0.0);
        } else {
            self.data.clear();
            self.data.resize(len, 0.0);
        }
        self.lo = lo;
        self.hi = hi;
    }
}

impl Coefs {
    /// `gbr_coefs_new`.
    pub(crate) fn new(a: &Analyzer) -> Coefs {
        Coefs {
            bands: (0..a.n_bands_total).map(|_| BandCoefs::default()).collect(),
            wanted: vec![i64::MIN..i64::MAX; a.n_bands_total as usize],
        }
    }

    pub(crate) fn compute_only(&mut self, gbno: i32, range: Range<i64>) {
        self.wanted[gbno as usize] = range;
    }

    /// Empties every band, as [`Coefs::new`] would, but keeps the storage
    /// for the next block.
    pub(crate) fn clear(&mut self) {
        for b in &mut self.bands {
            b.data.clear();
            (b.lo, b.hi) = (0, 0);
        }
    }

    /// `coefs_add`: accumulate `buf[at..]` (interleaved complex) at
    /// `i0..i1`.
    fn add(&mut self, gbno: i32, i0: i64, i1: i64, buf: &[f32], at: usize) {
        let b = &mut self.bands[gbno as usize];
        b.reserve(i0, i1);
        let to = 2 * (i0 - b.lo) as usize;
        let n = 2 * (i1 - i0) as usize;
        for (d, &s) in b.data[to..to + n].iter_mut().zip(&buf[at..at + n]) {
            accumulate(d, s);
        }
    }

    /// `gbr_coefs_band_magnitudes` for one index: zero outside the stored
    /// coefficients.
    pub(crate) fn magnitude(&self, gbno: i32, ci: i64) -> f32 {
        let b = &self.bands[gbno as usize];
        let at = ci
            .checked_sub(b.lo)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| b.data.get(2 * i..2 * i + 2));
        match at {
            Some(&[re, im]) => m::sqrtf(re * re + im * im),
            _ => 0.0,
        }
    }
}

/// Scratch buffers (`Gbr_Buffers`).
struct Buffers {
    slice: Vec<f32>,
    spectrum: Vec<f32>,
    tmp: Vec<f32>,
    band: Vec<f32>,
    coefbuf: Vec<f32>,
    ddata: Vec<f32>,
    packed: Vec<f32>,
}

/// `gbr_rfft_forward`: PFFFT packs the Nyquist bin into `out[1]`; gbr moves
/// it to `out[n]` and zeroes both imaginary parts.
fn rfft_forward(f: &mut Setup, input: &[f32], out: &mut [f32]) {
    let n = f.size();
    f.transform_ordered(input, out, Direction::Forward);
    let nyquist = out[1];
    out[1] = 0.0;
    out[n] = nyquist;
    out[n + 1] = 0.0;
}

/// `gbr_rfft_inverse`: the reverse repacking, then an unnormalised inverse.
fn rfft_inverse(f: &mut Setup, input: &[f32], packed: &mut [f32], out: &mut [f32]) {
    let n = f.size();
    packed[..n].copy_from_slice(&input[..n]);
    packed[1] = input[n];
    f.transform_ordered(&packed[..n], out, Direction::Backward);
}

/// `get_real_spectrum_coef`: bin `i` of a real spectrum, conjugated above
/// Nyquist.
fn real_spectrum_coef(coefs: &[f32], i: i32, fftsize: u32) -> (f32, f32) {
    let mut i = i & (fftsize as i32 - 1);
    let neg = i > (fftsize >> 1) as i32;
    if neg {
        i = fftsize as i32 - i;
    }
    let i = i as usize;
    (
        coefs[2 * i],
        if neg {
            -coefs[2 * i + 1]
        } else {
            coefs[2 * i + 1]
        },
    )
}

/// Whether the bins up to `end` (exclusive) need no mirroring, so a band
/// can read them straight from the spectrum. `real_spectrum_coef` returns
/// the same values for them, so this only picks the faster read.
fn up_to_nyquist(end: i32, fftsize: u32) -> bool {
    end < (fftsize >> 1) as i32 + 1
}

/// Adds a coefficient (or decimated sample). Only magnitudes leave the
/// analyzer, so subtracting everywhere instead would give the same output.
fn accumulate(d: &mut f32, s: f32) {
    *d += s;
}

/// `choose_plan`: the smallest plan whose FFT holds the padding on both
/// sides, then up to two larger ones while the FFT is shorter than the
/// slice plus its padding.
///
/// C also stops both searches at the last plan. Plans run from the size
/// that fits the smallest padding to four times the size that fits the
/// largest, so the first fitting plan always has two larger ones after it
/// and those checks never stop the search; they are left out here.
fn choose_plan(a: &Analyzer, size: i64, fat_size: u32) -> usize {
    let fat = 2 * i64::from(fat_size);
    let mut i = a
        .plans
        .iter()
        .position(|p| i64::from(p.fftsize) > fat)
        .expect("the largest plan fits every octave's padding");
    for _ in 0..2 {
        if i64::from(a.plans[i].fftsize) < size + fat {
            i += 1;
        }
    }
    i
}

struct Span {
    from: i64,
    to: i64,
    slice: i64,
    signal: i64,
}

fn weigh(tmp: &mut [f32], spectrum: &[f32], kernel: &[f32], start: i32, fftsize: u32) {
    if start >= 0 && up_to_nyquist(start + kernel.len() as i32, fftsize) {
        let s = &spectrum[2 * start as usize..];
        for ((t, c), &k) in tmp.chunks_exact_mut(2).zip(s.chunks_exact(2)).zip(kernel) {
            t[0] = c[0] * k;
            t[1] = c[1] * k;
        }
    } else {
        for (i, &k) in kernel.iter().enumerate() {
            let (re, im) = real_spectrum_coef(spectrum, start + i as i32, fftsize);
            tmp[2 * i] = re * k;
            tmp[2 * i + 1] = im * k;
        }
    }
}

impl Analyzer {
    /// `process_spectrum`: every band of octave `oct` from one slice
    /// spectrum.
    #[allow(clippy::too_many_arguments, reason = "the C function's state")]
    fn process_spectrum(
        &mut self,
        bufs: &mut Buffers,
        oct: i32,
        pno: usize,
        buf_t0: i64,
        t0: i64,
        t1: i64,
        out: &mut Coefs,
    ) {
        let zone = self.octaves[oct as usize].zone;
        let n_bands_above = self.octaves[oct as usize].n_bands_above;
        let fftsize = self.plans[pno].fftsize;
        for obno in 0..self.zones[zone].bandparams.len() {
            let bp = &self.zones[zone].bandparams[obno];
            let bpl = &bp.plans[pno];
            let sftsize = bpl.sftsize as usize;
            let (step, time_support) = (bp.step_log2, bp.time_support);
            let gbno = obno as i32 + n_bands_above;
            let wanted = &out.wanted[gbno as usize];
            let ii = buf_t0 >> step;
            let support = m::ceil(time_support) as i64;
            let ii0 = ((t0 - support) >> step).max(ii).max(wanted.start);
            let ii1 = (((t1 + support) >> step) + 1)
                .min(ii + sftsize as i64)
                .min(wanted.end);
            if ii1 <= ii0 {
                continue;
            }
            let start = bpl.fq_offset_int;
            let tmp = &mut bufs.tmp[..2 * sftsize];
            weigh(tmp, &bufs.spectrum, &bpl.kernel, start, fftsize);
            let fft = &mut self.ffts[bpl.sft].1;
            fft.transform_ordered(tmp, &mut bufs.band[..2 * sftsize], Direction::Backward);
            let bp = &self.zones[zone].bandparams[obno];
            let bpl = &bp.plans[pno];
            for ((o, a), b) in bufs.coefbuf[..2 * sftsize]
                .chunks_exact_mut(2)
                .zip(bufs.band[..2 * sftsize].chunks_exact(2))
                .zip(bpl.shift_kernel[..2 * sftsize].chunks_exact(2))
            {
                let (ar, ai, br, bi) = (a[0], a[1], b[0], b[1]);
                o[0] = ar * br - ai * bi;
                o[1] = ar * bi + ai * br;
            }
            let at = 2 * (ii0 - ii) as usize;
            out.add(gbno, ii0, ii1, &bufs.coefbuf, at);
        }
    }

    fn decimate(&mut self, bufs: &mut Buffers, pno: usize, span: &Span, dsbuf: &mut [f32]) {
        let plan = &self.plans[pno];
        let ds_sftsize = plan.ds_sftsize as usize;
        let half = ds_sftsize >> 1;
        for (i, &k) in plan.ds_kernel[half..].iter().enumerate() {
            bufs.tmp[2 * i] = bufs.spectrum[2 * i] * k;
            bufs.tmp[2 * i + 1] = bufs.spectrum[2 * i + 1] * k;
        }
        // The Nyquist bin; C also zeroes its imaginary part, which
        // rfft_inverse never reads.
        bufs.tmp[2 * half] = 0.0;
        let rsft = plan.ds_rsft;
        rfft_inverse(
            &mut self.rffts[rsft].1,
            &bufs.tmp,
            &mut bufs.packed,
            &mut bufs.ddata[..ds_sftsize],
        );
        let from = span.from.max(span.slice).max(span.signal);
        let to = span
            .to
            .min(span.slice + ds_sftsize as i64)
            .min(span.signal + dsbuf.len() as i64);
        for i in from..to {
            accumulate(
                &mut dsbuf[(i - span.signal) as usize],
                bufs.ddata[(i - span.slice) as usize],
            );
        }
    }

    /// `analyze_sliced`: octave `oct` of `signal`, which holds the samples
    /// `t0..t1`, then the decimated signal one octave down.
    #[allow(clippy::too_many_arguments, reason = "the C function's state")]
    fn analyze_sliced(
        &mut self,
        bufs: &mut Buffers,
        oct: i32,
        signal: &[f32],
        t0: i64,
        t1: i64,
        included_ds_support: f64,
        out: &mut Coefs,
    ) {
        let fat_size = self.fat_size(oct);
        let pno = choose_plan(self, t1 - t0, fat_size as u32);
        let fftsize = self.plans[pno].fftsize as usize;
        let fat = fat_size as usize;
        let filet_size = fftsize - 2 * fat;
        let mut slice_t0_noalign = t0;
        let mut slice_t0 = t0 & !(self.align(oct) - 1);
        let ds_full_support = m::ceil(self.ds.time_support) as i64;
        let ds_trimmed_support = m::ceil(self.ds.time_support - included_ds_support) as i64;
        let dst0a = (t0 >> 1) - ds_trimmed_support;
        let dst1a = (t1 >> 1) + 1 + ds_trimmed_support;
        let dsbuf_len = dst1a - dst0a;
        let recurse = oct + 1 < self.n_octaves;
        let mut dsbuf = if recurse {
            vec![0f32; dsbuf_len as usize]
        } else {
            Vec::new()
        };
        bufs.slice[..fat].fill(0.0);
        bufs.slice[fat + filet_size..fftsize].fill(0.0);
        // C counts the slices first, as many as it takes to reach `t1`.
        while slice_t0 < t1 {
            let slice_t1 = (slice_t0 + filet_size as i64).min(t1);
            // copy_overlapping_zerofill: signal index k - (t0 - slice_t0).
            let (i0, i1) = (t0 - slice_t0, t1 - slice_t0);
            let dst = &mut bufs.slice[fat..fat + filet_size];
            let begin = i0.max(0);
            let end = (filet_size as i64).min(i1);
            if end <= begin {
                dst.fill(0.0);
            } else {
                dst[..begin as usize].fill(0.0);
                dst[begin as usize..end as usize]
                    .copy_from_slice(&signal[(begin - i0) as usize..(end - i0) as usize]);
                dst[end as usize..].fill(0.0);
            }
            let rft = self.plans[pno].rft;
            rfft_forward(
                &mut self.rffts[rft].1,
                &bufs.slice[..fftsize],
                &mut bufs.spectrum,
            );
            self.process_spectrum(bufs, oct, pno, slice_t0 - fat as i64, t0, t1, out);
            if recurse {
                let span = Span {
                    from: (slice_t0_noalign >> 1) - ds_full_support,
                    to: (slice_t1 >> 1) + 1 + ds_full_support,
                    slice: (slice_t0 - fat as i64) >> 1,
                    signal: dst0a,
                };
                self.decimate(bufs, pno, &span, &mut dsbuf);
            }
            slice_t0 = slice_t1;
            slice_t0_noalign = slice_t0;
        }
        if recurse {
            let support = self.ds.time_support / 2.0;
            self.analyze_sliced(bufs, oct + 1, &dsbuf, dst0a, dst1a, support, out);
        }
    }

    /// `gbr_analyzer_analyze`: analyze `signal`, the samples `t0..t1`,
    /// accumulating into `out`. `false` for an invalid range.
    pub(crate) fn analyze(&mut self, signal: &[f32], t0: i64, t1: i64, out: &mut Coefs) -> bool {
        if t1 < t0 || signal.len() < (t1 - t0) as usize {
            return false;
        }
        if t0 == t1 {
            return true;
        }
        let fmax = i64::from(self.fftsize_max);
        if t0 < i64::MIN + fmax || t1 > i64::MAX - fmax {
            return false;
        }
        let (f, s) = (self.fftsize_max as usize, self.sftsize_max as usize);
        let mut bufs = Buffers {
            slice: vec![0.0; f],
            spectrum: vec![0.0; 2 * f],
            tmp: vec![0.0; 2 * s],
            band: vec![0.0; 2 * s],
            coefbuf: vec![0.0; 2 * s],
            ddata: vec![0.0; 2 * f],
            packed: vec![0.0; f],
        };
        self.analyze_sliced(&mut bufs, 0, signal, t0, t1, 0.0, out);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyze_checks_its_range() {
        crate::test_util::time_limited(|| {
            let scale = crate::gbr::Scale::new(12.0, 0.05, 0.25).unwrap();
            let mut a = Analyzer::new(&scale).unwrap();
            let fmax = i64::from(a.fftsize_max);
            let s = [0.5f32; 64];
            let mut c = Coefs::new(&a);
            // The signal must hold the range; a longer one is fine.
            assert!(!a.analyze(&s[..9], 0, 10, &mut c));
            assert!(a.analyze(&s, 0, 10, &mut c));
            assert!(!a.analyze(&s, 10, 9, &mut c));
            assert!(a.analyze(&s, 10, 10, &mut c));
            assert!(c.magnitude(0, 5 >> a.band_step_log2(0)) > 0.0);
            // Times up to an FFT size from either end of i64.
            let step = a.band_step_log2(0);
            let mut far = |t0: i64, t1: i64| {
                let mut c = Coefs::new(&a);
                let ok = a.analyze(&s, t0, t1, &mut c);
                (ok, c.magnitude(0, (t0 + 5) >> step) > 0.0)
            };
            assert_eq!(
                far(i64::MIN + fmax - 1, i64::MIN + fmax + 9),
                (false, false)
            );
            assert_eq!(far(i64::MIN + fmax, i64::MIN + fmax + 10), (true, true));
            assert_eq!(far(1 << 50, (1 << 50) + 10), (true, true));
            assert_eq!(far(i64::MAX - fmax - 10, i64::MAX - fmax), (true, true));
            assert_eq!(
                far(i64::MAX - fmax - 9, i64::MAX - fmax + 1),
                (false, false)
            );
        });
    }

    #[test]
    fn real_spectrum_mirrors_above_nyquist() {
        crate::test_util::time_limited(|| {
            let c = [1.0, 0.0, 2.0, 3.0, 4.0, 5.0, 6.0, 0.0];
            assert_eq!(real_spectrum_coef(&c, 1, 6), (2.0, 3.0));
            assert_eq!(real_spectrum_coef(&c, 3, 8), (6.0, 0.0));
            // The Nyquist bin itself is not mirrored.
            let n = [1.0, 0.0, 2.0, 3.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0];
            assert_eq!(real_spectrum_coef(&n, 4, 8), (7.0, 8.0));
            assert_eq!(real_spectrum_coef(&c, 5, 8), (6.0, -0.0));
            assert_eq!(real_spectrum_coef(&c, 7, 8), (2.0, -3.0));
            assert_eq!(real_spectrum_coef(&c, -1, 8), (2.0, -3.0));
        });
    }

    #[test]
    fn bands_grow_and_keep_their_values() {
        crate::test_util::time_limited(|| {
            let mut b = BandCoefs::default();
            b.reserve(10, 12);
            assert_eq!((b.lo, b.hi), (10, 12));
            b.data[0] = 1.0;
            b.reserve(12, 13);
            assert_eq!((b.lo, b.hi), (10, 14));
            b.reserve(8, 9);
            assert_eq!((b.lo, b.hi), (6, 14));
            assert_eq!(b.data[2 * 4], 1.0);
            b.reserve(7, 13);
            assert_eq!((b.lo, b.hi), (6, 14));
            b.reserve(5, 13);
            assert_eq!((b.lo, b.hi), (-2, 14));
            assert_eq!(b.data[2 * 12], 1.0);
        });
    }
}
