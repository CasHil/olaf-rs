// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
//
// This file is a translation of cgaborator (gbr) v0.1.1 (`gbr_grid.c`).
// Gaborator: Copyright (C) 1992-2023 Andreas Gustafsson. C port portions
// Copyright (C) 2026 Joren Six. Rust port: Copyright (C) 2026 the olaf-rs
// contributors. Licensed under the GNU Affero General Public License,
// version 3 only. See `src/vendored/gbr/LICENSE` and `NOTICE`.

//! `Gbr_Grid`: streaming constant-Q magnitudes on a uniform hop grid.

use alloc::{vec, vec::Vec};
use core::ops::Range;

use super::analyze::Coefs;
use super::{Analyzer, Scale};

#[cfg(test)]
mod cases;

/// `GRID_CORE`: input samples analysed together. The output does not
/// depend on it.
const GRID_CORE: i64 = 1 << 14;

/// `Gbr_Grid_Config`.
#[derive(Clone, Copy, Debug)]
pub struct GridConfig {
    pub sample_rate: f64,
    pub bands_per_octave: f64,
    pub f_min: f64,
    pub f_ref: f64,
    pub hop_samples: i32,
}

/// `Gbr_Grid_Frame`: magnitudes at one grid time, highest band first.
#[derive(Clone, Copy, Debug)]
pub struct GridFrame<'a> {
    pub frame_index: i64,
    pub sample_time: i64,
    pub mags: &'a [f32],
}

/// `Gbr_Grid`.
pub struct Grid {
    analyzer: Analyzer,
    scale: Scale,
    sample_rate: f64,
    hop: i64,
    n_bands: i32,
    read_bands: Range<i32>,
    shifts: Vec<i32>,
    margin: i64,
    align: i64,
    buf: Vec<f32>,
    buf_base: i64,
    fed_end: i64,
    flushed: bool,
    failed: bool,
    next_frame: i64,
    coefs: Option<Coefs>,
    blk1: i64,
    mags: Vec<f32>,
}

impl Grid {
    /// `gbr_grid_new`. `None` for invalid settings.
    #[must_use]
    pub fn new(cfg: &GridConfig) -> Option<Grid> {
        if cfg.hop_samples <= 0
            || !cfg.sample_rate.is_finite()
            || cfg.sample_rate <= 0.0
            || !cfg.f_min.is_finite()
            || cfg.f_min <= 0.0
            || cfg.f_min >= 0.5 * cfg.sample_rate
            || !cfg.f_ref.is_finite()
            || cfg.f_ref <= 0.0
        {
            return None;
        }
        let scale = Scale::new(
            cfg.bands_per_octave,
            cfg.f_min / cfg.sample_rate,
            cfg.f_ref / cfg.sample_rate,
        )?;
        let analyzer = Analyzer::new(&scale)?;
        let n_bands = analyzer.n_bandpass_bands_total;
        let margin = (0..analyzer.n_octaves)
            .map(|oct| i64::from(analyzer.fat_size(oct)) << oct)
            .fold(0, i64::max);
        let align = 1i64 << analyzer.max_step_log2;
        Some(Grid {
            scale,
            sample_rate: cfg.sample_rate,
            hop: i64::from(cfg.hop_samples),
            n_bands,
            read_bands: 0..n_bands,
            shifts: (0..n_bands).map(|b| analyzer.band_step_log2(b)).collect(),
            margin,
            align,
            buf: Vec::new(),
            buf_base: 0,
            fed_end: 0,
            flushed: false,
            failed: false,
            next_frame: 0,
            coefs: None,
            blk1: 0,
            mags: vec![0.0; n_bands.max(1) as usize],
            analyzer,
        })
    }

    /// Computes only `bands` from the next block on; the others read as zero.
    pub fn read_only(&mut self, bands: Range<i32>) {
        self.read_bands = bands.start.max(0)..bands.end.min(self.n_bands);
        self.mags.fill(0.0);
    }

    /// `gbr_grid_n_bands`.
    #[must_use]
    pub fn n_bands(&self) -> i32 {
        self.n_bands
    }

    /// `gbr_grid_band_frequency`: centre of band `b` in Hz, 0 when out of
    /// range.
    #[must_use]
    pub fn band_frequency(&self, b: i32) -> f64 {
        if b < 0 || b >= self.n_bands {
            return 0.0;
        }
        self.scale.bandpass_band_ff(f64::from(b)) * self.sample_rate
    }

    /// `gbr_grid_latency_samples`: the analysis look-ahead.
    #[must_use]
    pub fn latency_samples(&self) -> i64 {
        self.margin
    }

    /// `gbr_grid_block_samples`.
    #[must_use]
    pub fn block_samples(&self) -> i64 {
        GRID_CORE
    }

    /// The analyzer behind the grid.
    #[must_use]
    pub fn analyzer(&self) -> &Analyzer {
        &self.analyzer
    }

    /// `gbr_grid_failed`.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// `gbr_grid_feed`. `false` after a flush or for input past the
    /// supported length; the grid then stays failed.
    pub fn feed(&mut self, samples: &[f32]) -> bool {
        if self.failed {
            return false;
        }
        if samples.is_empty() {
            return true;
        }
        let n = samples.len() as i64;
        if self.flushed || !self.has_room_for(n) {
            self.failed = true;
            return false;
        }
        self.buf.extend_from_slice(samples);
        self.fed_end += n;
        true
    }

    /// Whether `n` more samples keep every sample time in `i64`, which
    /// holds until 2^63 samples have been fed.
    fn has_room_for(&self, n: i64) -> bool {
        n <= i64::MAX - self.fed_end - GRID_CORE - self.margin - self.hop
    }

    /// `gbr_grid_flush`: end of input.
    pub fn flush(&mut self) {
        self.flushed = true;
    }

    fn drop_before(&mut self, keep_from: i64) {
        let drop = (keep_from - self.buf_base).clamp(0, self.buf.len() as i64);
        self.buf.drain(..drop as usize);
        self.buf_base += drop;
    }

    /// First sample of the analysis window of the block at `blk0`: its
    /// margin before, rounded down to the alignment as in C
    /// (`w0 -= w0 % align` for a w0 that is never negative).
    fn window_start(&self, blk0: i64) -> i64 {
        (blk0 - self.margin).max(0) & !(self.align - 1)
    }

    fn analyze_block_for(&mut self, c: i64) -> bool {
        let blk0 = (c / GRID_CORE) * GRID_CORE;
        let blk1 = blk0 + GRID_CORE;
        let w0 = self.window_start(blk0);
        let w1 = (blk1 + self.margin).min(self.fed_end);
        // C also fails when the window is empty or not buffered. Neither
        // happens: `next` asks only for blocks that hold a fed sample and
        // keeps everything from the window start on.
        let mut coefs = match self.coefs.take() {
            Some(mut old) => {
                old.clear();
                old
            }
            None => Coefs::new(&self.analyzer),
        };
        for b in 0..self.analyzer.n_bands_total {
            let shift = self.analyzer.band_step_log2(b);
            let read = if self.read_bands.contains(&b) {
                blk0 >> shift..((blk1 - 1) >> shift) + 1
            } else {
                0..0
            };
            coefs.compute_only(b, read);
        }
        let window = &self.buf[(w0 - self.buf_base) as usize..(w1 - self.buf_base) as usize];
        if !self.analyzer.analyze(window, w0, w1, &mut coefs) {
            return false;
        }
        self.coefs = Some(coefs);
        self.blk1 = blk1;
        true
    }

    /// `gbr_grid_next`: the next frame whose block is final, if any.
    #[expect(
        clippy::should_implement_trait,
        reason = "lends a buffer the iterator trait can't"
    )]
    pub fn next(&mut self) -> Option<GridFrame<'_>> {
        if self.failed {
            return None;
        }
        let c = self.next_frame * self.hop;
        if c >= self.fed_end {
            return None;
        }
        let blk0 = (c / GRID_CORE) * GRID_CORE;
        let blk1 = blk0 + GRID_CORE;
        if !(self.fed_end >= blk1 + self.margin || self.flushed) {
            return None;
        }
        // C also analyzes when no block is analyzed yet or `c` lies before
        // the block. Frames only move forward and `blk1` starts at 0, so
        // `c >= blk1` already covers both.
        if c >= self.blk1 {
            self.drop_before(self.window_start(blk0));
            if !self.analyze_block_for(c) {
                self.failed = true;
                return None;
            }
        }
        let coefs = self.coefs.as_ref()?;
        for b in self.read_bands.clone() {
            self.mags[b as usize] = coefs.magnitude(b, c >> self.shifts[b as usize]);
        }
        let frame = GridFrame {
            frame_index: self.next_frame,
            sample_time: c,
            mags: &self.mags[..self.n_bands as usize],
        };
        self.next_frame += 1;
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_keeps_a_bounded_buffer() {
        crate::test_util::time_limited(|| {
            let cfg = GridConfig {
                sample_rate: 16000.0,
                bands_per_octave: 12.0,
                f_min: 400.0,
                f_ref: 440.0,
                hop_samples: 128,
            };
            let mut g = Grid::new(&cfg).unwrap();
            let chunk: Vec<f32> = (0..1000).map(|i| ((i * 37) % 101) as f32 / 101.0).collect();
            let (mut frames, mut most) = (0, 0);
            for _ in 0..300 {
                assert!(g.feed(&chunk));
                frames += core::iter::from_fn(|| g.next().map(|_| ())).count();
                most = most.max(g.buf.len() as i64);
            }
            g.flush();
            while g.next().is_some() {
                frames += 1;
            }
            assert_eq!(frames, 300_000 / 128 + 1);
            assert!(most <= 2 * GRID_CORE + 2 * g.margin + 1000, "{most}");
            assert!(g.buf_base > 250_000);
        });
    }

    #[test]
    fn limited_bands_match_a_full_grid_and_the_rest_reads_zero() {
        crate::test_util::time_limited(|| {
            let cfg = GridConfig {
                sample_rate: 16000.0,
                bands_per_octave: 12.0,
                f_min: 200.0,
                f_ref: 440.0,
                hop_samples: 128,
            };
            let samples: Vec<f32> = (0..50_000)
                .map(|i| ((i * 37) % 101) as f32 / 101.0)
                .collect();
            let mut full = Grid::new(&cfg).unwrap();
            let mut limited = Grid::new(&cfg).unwrap();
            let read = 13..40;
            limited.read_only(read.clone());
            for g in [&mut full, &mut limited] {
                assert!(g.feed(&samples));
                g.flush();
            }
            let mut frames = 0;
            while let Some(f) = full.next() {
                let l = limited.next().expect("same frame count");
                let expected: Vec<u32> = (0..)
                    .zip(f.mags)
                    .map(|(b, m)| if read.contains(&b) { m.to_bits() } else { 0 })
                    .collect();
                let got: Vec<u32> = l.mags.iter().map(|m| m.to_bits()).collect();
                assert_eq!(got, expected, "frame {frames}");
                frames += 1;
            }
            assert!(limited.next().is_none());
            assert_eq!(frames, 50_000 / 128 + 1);
        });
    }
}
