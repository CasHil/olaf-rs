// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
//
// This file is a translation of cgaborator (gbr) v0.1.1 (`gbr_analyzer.c`).
// Gaborator: Copyright (C) 1992-2023 Andreas Gustafsson. C port portions
// Copyright (C) 2026 Joren Six. Rust port: Copyright (C) 2026 the olaf-rs
// contributors. Licensed under the GNU Affero General Public License,
// version 3 only. See `src/vendored/gbr/LICENSE` and `NOTICE`.

//! `Gbr_Analyzer`: bands, octaves, zones and FFT plans of the analysis.

use alloc::{vec, vec::Vec};

use super::{
    eval_kernel, gaussian_support, gaussian_support_inv, gaussian_windowed_lowpass_1, m, sd_t2f,
    Scale,
};
use crate::pffft::{Setup, Transform};

const TAU: f64 = 2.0 * core::f64::consts::PI;
/// `GBR_MIN_FFT_SIZE`.
const MIN_FFT_SIZE: u32 = 32;

/// The analysis parameters gbr's defaults give (`gbr_parameters_init`):
/// local phase, lowpass version 2, multirate.
const OVERLAP: f64 = 0.7;
const MAX_ERROR: f64 = 1e-5;
const COEF_SCALE: f64 = 1.0;

/// `Gbr_Band_Plan`: one band's kernel for one plan.
pub(crate) struct BandPlan {
    pub sftsize: u32,
    /// Index of the complex FFT of size `sftsize` in [`Analyzer::ffts`].
    pub sft: usize,
    pub kernel: Vec<f32>,
    pub shift_kernel: Vec<f32>,
    pub fq_offset_int: i32,
}

/// `Gbr_Band_Params`.
pub(crate) struct BandParams {
    pub dc: bool,
    pub ff: f64,
    pub ffsd: f64,
    pub step_log2: i32,
    pub ff_support: f64,
    pub time_support: f64,
    pub plans: Vec<BandPlan>,
}

/// `Gbr_Zone`: octaves with identical parameters.
pub(crate) struct Zone {
    pub bandparams: Vec<BandParams>,
    pub max_step_log2: i32,
    pub fat_size: i32,
}

/// `Gbr_Octave`.
#[derive(Clone, Copy, Default)]
pub(crate) struct Octave {
    pub zone: usize,
    pub n_bands: i32,
    pub n_bands_above: i32,
}

/// `Gbr_Ds_Filter`: the decimation filter.
#[derive(Clone, Copy, Default)]
pub(crate) struct DsFilter {
    pub f0: f64,
    pub ff: f64,
    pub ff_sd: f64,
    pub time_support: f64,
}

/// `Gbr_Plan`, with its `Gbr_Ds_Plan`.
pub(crate) struct Plan {
    pub fftsize: u32,
    pub inv_fftsize_double: f64,
    pub inv_fftsize_t: f32,
    pub sftsize_max: u32,
    /// Index of the real FFT of size `fftsize` in [`Analyzer::rffts`].
    pub rft: usize,
    pub ds_sftsize: u32,
    pub ds_kernel: Vec<f32>,
    pub ds_rsft: usize,
}

/// `Gbr_Analyzer`: the analysis path of `gaborator::analyzer<float>`.
pub struct Analyzer {
    pub(crate) scale: Scale,
    pub(crate) ds: DsFilter,
    pub(crate) n_bandpass_bands_total: i32,
    pub(crate) n_bands_total: i32,
    pub(crate) n_octaves: i32,
    pub(crate) max_step_log2: i32,
    /// `(oct, obno)` of every band, the lowpass band last.
    pub(crate) bands: Vec<(i32, i32)>,
    pub(crate) octaves: Vec<Octave>,
    pub(crate) zones: Vec<Zone>,
    pub(crate) plans: Vec<Plan>,
    pub(crate) fftsize_max: u32,
    pub(crate) sftsize_max: u32,
    /// Complex FFTs, one per size.
    pub(crate) ffts: Vec<(u32, Setup)>,
    /// Real FFTs, one per size.
    pub(crate) rffts: Vec<(u32, Setup)>,
}

fn next_power_of_two(x: i32) -> i32 {
    let mut x = x - 1;
    x |= x >> 1;
    x |= x >> 2;
    x |= x >> 4;
    x |= x >> 8;
    x |= x >> 16;
    x + 1
}

/// gbr's limit on FFT sizes. Plans for valid scales stay far below it.
fn fft_size_supported(n: u32) -> bool {
    n <= 1 << 26
}

/// A support (in samples or bins) that fits an `i32`. Supports of valid
/// scales always do.
fn fits_i32(x: f64) -> bool {
    x >= 0.0 && x <= f64::from(i32::MAX)
}

/// A band support that is a positive finite number, as it always is for
/// valid scales.
fn usable_support(x: f64) -> bool {
    !(x.is_nan() || x <= 0.0 || !x.is_finite())
}

/// Whether `support` rounded up to `align` fits an `i32`.
fn fits_aligned(support: i32, align: i32) -> bool {
    support <= i32::MAX - (align - 1)
}

/// Adds a kernel tap. Only magnitudes leave the analyzer, so negating
/// every tap would give the same output.
fn add_tap(k: &mut f32, ev: f64) {
    *k = (f64::from(*k) + ev) as f32;
}

/// The shift kernel alternates sign. Only magnitudes leave the analyzer, so
/// alternating on the other parity would give the same output.
fn alternate_sign(i: u32, t: (f32, f32)) -> (f32, f32) {
    if i & 1 == 1 {
        (-t.0, -t.1)
    } else {
        t
    }
}

/// How far a band's kernel taps reach, in bins. Taps further out are
/// exactly 0, so a longer reach adds only zeros.
fn tap_reach(ff_support: f64, fftsize: u32) -> i32 {
    m::ceil(ff_support * f64::from(fftsize)) as i32
}

/// Bins the decimation step needs in the band buffers. Every plan's high
/// bands use FFTs of at least half the plan size, which already covers it.
fn ds_buffer_bins(fftsize: u32) -> u32 {
    (fftsize >> 2) + 1
}

/// Whether octave `oct` gets a zone of its own. With repeating octaves,
/// octaves 2 to n-3 reuse the zone before; giving one its own builds the
/// same zone again.
fn own_zone(oct: i32, n_octaves: i32, repeat: bool) -> bool {
    oct < 2 || oct >= n_octaves - 2 || !repeat
}

/// gbr only allows sizes made of twos and threes and fives; plans are
/// powers of two.
fn cache(list: &mut Vec<(u32, Setup)>, n: u32, kind: Transform) -> Option<usize> {
    if let Some(i) = list.iter().position(|(size, _)| *size == n) {
        return Some(i);
    }
    // C also refuses 0 and sizes that aren't multiples of 32 (real) or 16
    // (complex) here; Setup::new refuses those itself.
    if !fft_size_supported(n) {
        return None;
    }
    list.push((n, Setup::new(n as usize, kind)?));
    Some(list.len() - 1)
}

impl Analyzer {
    fn ff_sd(&self, ff: f64) -> f64 {
        OVERLAP * self.scale.band_spacing_at(ff)
    }

    fn time_sd(&self, ff: f64) -> f64 {
        1.0 / (TAU * self.ff_sd(ff))
    }

    fn analysis_support(&self, gbno: f64) -> f64 {
        gaussian_support(self.time_sd(self.scale.bandpass_band_ff(gbno)), MAX_ERROR)
    }

    fn make_band(&self, oct: i32, gbno: f64, dc: bool) -> Option<BandParams> {
        let gbno = if dc {
            gbno - 0.875_052_659_680_695_2
        } else {
            gbno
        };
        let ff_global = self.scale.bandpass_band_ff(gbno);
        let ff = m::ldexp(ff_global, oct);
        let ffsd = m::ldexp(self.ff_sd(ff_global), oct);
        let bp_ff_support = gaussian_support(ffsd, MAX_ERROR * 0.5);
        let dc_support = if dc { ff } else { 0.0 };
        let band_support = bp_ff_support + dc_support;
        let mut band_2support = band_support * 2.0;
        if !usable_support(band_2support) {
            return None;
        }
        let mut exp = 0;
        while band_2support <= 0.5 {
            if exp >= 30 {
                return None;
            }
            band_2support *= 2.0;
            exp += 1;
        }
        Some(BandParams {
            dc,
            ff,
            ffsd,
            step_log2: exp,
            ff_support: band_support,
            time_support: m::ldexp(self.analysis_support(gbno), -oct),
            plans: Vec::new(),
        })
    }

    fn make_zone(&mut self, oct: i32, band0: i32, band1: i32, dc_zone: bool) -> Option<()> {
        let cap = (band1 - band0) + i32::from(dc_zone);
        let mut bandparams = Vec::with_capacity(cap.max(0) as usize);
        for i in 0..cap {
            bandparams.push(self.make_band(oct, f64::from(band0 + i), band0 + i == band1)?);
        }
        let max_step_log2 = bandparams.iter().map(|b| b.step_log2).fold(1, i32::max);
        self.max_step_log2 = self.max_step_log2.max(max_step_log2);
        let oct_support_d = self.ds.time_support * 2.0;
        if !fits_i32(oct_support_d) {
            return None;
        }
        let mut oct_support = oct_support_d as i32;
        for gbno in band0..band1 {
            let s = self.analysis_support(f64::from(gbno));
            let support = m::ceil(m::ldexp(s, -self.bands[gbno as usize].0));
            if !fits_i32(support) {
                return None;
            }
            oct_support = oct_support.max(support as i32);
        }
        let align = 1 << max_step_log2.max(2);
        if !fits_aligned(oct_support, align) {
            return None;
        }
        let fat_size = (oct_support + (align - 1)) & !(align - 1);
        self.zones.push(Zone {
            bandparams,
            max_step_log2,
            fat_size,
        });
        Some(())
    }

    fn make_zones(&mut self) -> Option<()> {
        let repeat = self.scale.octaves_repeat();
        for oct in 0..self.n_octaves {
            let o = self.octaves[oct as usize];
            let dc_oct = oct == self.n_octaves - 1;
            let bp_bands = o.n_bands - i32::from(dc_oct);
            if own_zone(oct, self.n_octaves, repeat) {
                self.make_zone(oct, o.n_bands_above, o.n_bands_above + bp_bands, dc_oct)?;
            }
            self.octaves[oct as usize].zone = self.zones.len() - 1;
        }
        Some(())
    }

    fn make_band_plan(&mut self, pno: usize, zone: usize, band: usize) -> Option<()> {
        let plan = &self.plans[pno];
        let (fftsize, inv_double, inv_t) =
            (plan.fftsize, plan.inv_fftsize_double, plan.inv_fftsize_t);
        let bp = &self.zones[zone].bandparams[band];
        let sftsize = (fftsize >> bp.step_log2).max(MIN_FFT_SIZE);
        let (dc, ff, ffsd, ff_support) = (bp.dc, bp.ff, bp.ffsd, bp.ff_support);
        self.plans[pno].sftsize_max = self.plans[pno].sftsize_max.max(sftsize);
        let sft = cache(&mut self.ffts, sftsize, Transform::Complex)?;
        let mut kernel = vec![0f32; sftsize as usize];
        let mut shift_kernel = vec![0f32; 2 * sftsize as usize];
        let center = if dc { 0.0 } else { ff * f64::from(fftsize) };
        let icenter = m::rint(center) as i32;
        let fq_offset_int = icenter - (sftsize >> 1) as i32;
        let fq_support = tap_reach(ff_support, fftsize);
        for i in -2 * fq_support..2 * fq_support {
            let ii = i + fq_offset_int + sftsize as i32 / 2;
            let this_ff = f64::from(ii) * inv_double;
            let ki = ii - fq_offset_int;
            let ev = eval_kernel(dc, ff, ffsd, this_ff);
            if sftsize == fftsize {
                add_tap(&mut kernel[(ki & (fftsize as i32 - 1)) as usize], ev);
            } else if ki >= 0 && ki < sftsize as i32 {
                add_tap(&mut kernel[ki as usize], ev);
            }
        }
        // Local phase: the shift removes only the integer centre bin (C
        // subtracts a fractional part of 0.0, which changes no value).
        for i in 0..sftsize {
            let arg = TAU * (f64::from(i) / f64::from(sftsize)) * f64::from(icenter);
            let (tr, ti) = alternate_sign(i, (m::cos(arg) as f32, m::sin(arg) as f32));
            shift_kernel[2 * i as usize] = tr;
            shift_kernel[2 * i as usize + 1] = ti;
        }
        let scale = COEF_SCALE as f32 * inv_t;
        for k in &mut kernel {
            *k *= scale;
        }
        self.zones[zone].bandparams[band].plans.push(BandPlan {
            sftsize,
            sft,
            kernel,
            shift_kernel,
            fq_offset_int,
        });
        Some(())
    }

    fn init_plan(&mut self, fftsize: u32) -> Option<Plan> {
        let inv_fftsize_double = 1.0 / f64::from(fftsize);
        let rft = cache(&mut self.rffts, fftsize, Transform::Real)?;
        let ds_sftsize = fftsize >> 1;
        let scale = 1.0 / f64::from(fftsize);
        let ds_kernel = (0..ds_sftsize)
            .map(|i| {
                (scale
                    * gaussian_windowed_lowpass_1(
                        self.ds.ff,
                        self.ds.ff_sd,
                        (f64::from(i) / f64::from(ds_sftsize)) - 0.5,
                    )) as f32
            })
            .collect();
        let ds_rsft = cache(&mut self.rffts, ds_sftsize, Transform::Real)?;
        Some(Plan {
            fftsize,
            inv_fftsize_double,
            inv_fftsize_t: inv_fftsize_double as f32,
            sftsize_max: ds_buffer_bins(fftsize),
            rft,
            ds_sftsize,
            ds_kernel,
            ds_rsft,
        })
    }

    /// `gbr_analyzer_new` with gbr's default parameters. `None` for an
    /// invalid scale or plans too large to build.
    #[must_use]
    pub fn new(scale: &Scale) -> Option<Analyzer> {
        if scale.n_bandpass_bands_total <= 0 || scale.n_bandpass_bands_total > i32::MAX - 2 {
            return None;
        }
        let mut a = Analyzer {
            scale: *scale,
            ds: DsFilter::default(),
            n_bandpass_bands_total: scale.n_bandpass_bands_total,
            n_bands_total: scale.n_bandpass_bands_total + 1,
            n_octaves: 0,
            max_step_log2: 0,
            bands: Vec::new(),
            octaves: Vec::new(),
            zones: Vec::new(),
            plans: Vec::new(),
            fftsize_max: 0,
            sftsize_max: 0,
            ffts: Vec::new(),
            rffts: Vec::new(),
        };
        let ds_f0 = (0.5 - 2.0 * gaussian_support(a.ff_sd(0.5), MAX_ERROR)).max(0.25);
        let f1 = 0.5;
        a.ds.f0 = ds_f0;
        a.ds.ff = (ds_f0 + f1) * 0.5;
        let support = (f1 - ds_f0) * 0.5;
        a.ds.ff_sd = gaussian_support_inv(support, MAX_ERROR);
        let tsd = sd_t2f(a.ds.ff_sd);
        a.ds.time_support = gaussian_support(tsd, MAX_ERROR * 0.4);

        let total = a.n_bands_total;
        a.bands = vec![(0, 0); total as usize];
        a.octaves = vec![Octave::default()];
        let (mut oct, mut obno) = (0, 0);
        for gbno in 0..a.n_bandpass_bands_total {
            let ff = a.scale.bandpass_band_ff(f64::from(gbno));
            let ffsd = a.ff_sd(ff);
            let ff_support = gaussian_support(ffsd, MAX_ERROR * 0.5);
            while oct <= total && ff + ff_support <= m::ldexp(a.ds.f0, -(oct + 1)) {
                oct += 1;
                a.octaves.push(Octave {
                    zone: 0,
                    n_bands: 0,
                    n_bands_above: gbno,
                });
                obno = 0;
            }
            if oct > total {
                return None;
            }
            a.bands[gbno as usize] = (oct, obno);
            a.octaves[oct as usize].n_bands += 1;
            obno += 1;
        }
        let lowpass = a.n_bandpass_bands_total as usize;
        a.bands[lowpass] = (oct, obno);
        a.octaves[oct as usize].n_bands += 1;
        a.n_octaves = oct + 1;
        a.make_zones()?;

        let mut fat_min = i32::MAX;
        let mut fat_max = 0;
        for z in &a.zones {
            if !z.bandparams.is_empty() {
                fat_min = fat_min.min(z.fat_size);
                fat_max = fat_max.max(z.fat_size);
            }
        }
        if fat_max > i32::MAX / 16 || fat_min > fat_max {
            return None;
        }
        let size_min = (next_power_of_two(fat_min * 2 + 1) as u32).max(MIN_FFT_SIZE * 2);
        let size_max = (next_power_of_two(fat_max * 2 + 1) as u32).max(MIN_FFT_SIZE * 2);
        let mut sizes = vec![size_min];
        let mut size = size_min;
        while size < size_max << 2 {
            size *= 2;
            sizes.push(size);
        }
        for s in sizes {
            let plan = a.init_plan(s)?;
            a.plans.push(plan);
        }
        let bands: Vec<(usize, usize)> = a
            .zones
            .iter()
            .enumerate()
            .flat_map(|(i, zone)| (0..zone.bandparams.len()).map(move |band| (i, band)))
            .collect();
        for pno in 0..a.plans.len() {
            for &(zone, band) in &bands {
                a.make_band_plan(pno, zone, band)?;
            }
        }
        a.fftsize_max = a.plans.iter().map(|p| p.fftsize).max().unwrap_or(0);
        a.sftsize_max = a.plans.iter().map(|p| p.sftsize_max).max().unwrap_or(0);

        Some(a)
    }

    /// `gbr_analyzer_band_step_log2`: log2 of the time step of band `gbno`.
    #[must_use]
    pub fn band_step_log2(&self, gbno: i32) -> i32 {
        let (oct, obno) = self.bands[gbno as usize];
        let z = &self.zones[self.octaves[oct as usize].zone];
        z.bandparams[obno as usize].step_log2 + oct
    }

    /// The number of bandpass bands.
    #[must_use]
    pub fn n_bandpass_bands(&self) -> i32 {
        self.n_bandpass_bands_total
    }

    /// The frequency scale.
    #[must_use]
    pub fn scale(&self) -> &Scale {
        &self.scale
    }

    pub(crate) fn zone(&self, oct: i32) -> &Zone {
        &self.zones[self.octaves[oct as usize].zone]
    }

    /// `gbr_analyzer_fat_size`.
    pub(crate) fn fat_size(&self, oct: i32) -> i32 {
        self.zone(oct).fat_size
    }

    /// `gbr_analyzer_align`.
    pub(crate) fn align(&self, oct: i32) -> i64 {
        1 << self.zone(oct).max_step_log2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powers_of_two() {
        crate::test_util::time_limited(|| {
            assert_eq!(next_power_of_two(1), 1);
            assert_eq!(next_power_of_two(5), 8);
            assert_eq!(next_power_of_two(64), 64);
            assert_eq!(next_power_of_two(65), 128);
            assert_eq!(next_power_of_two(1 << 20), 1 << 20);
        });
    }

    #[test]
    fn caches_one_fft_per_size() {
        crate::test_util::time_limited(|| {
            let mut list = Vec::new();
            assert_eq!(cache(&mut list, 64, Transform::Real), Some(0));
            assert_eq!(cache(&mut list, 128, Transform::Real), Some(1));
            assert_eq!(cache(&mut list, 64, Transform::Real), Some(0));
            assert_eq!(cache(&mut list, 16, Transform::Real), None);
            assert_eq!(cache(&mut list, 16, Transform::Complex), Some(2));
            assert_eq!(cache(&mut list, 0, Transform::Complex), None);
            assert_eq!(list.len(), 3);
        });
    }
}
