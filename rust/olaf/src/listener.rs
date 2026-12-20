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

//! Live matching on a microcontroller: the audio loop of upstream's ESP32
//! sketch (`targets/ESP32/esp32_inmp441_olaf/esp32_inmp441_olaf.ino`).
//!
//! Samples arrive in small pieces. They fill a 1024-sample block; every full
//! block is windowed, transformed and handed to the feature extractor and the
//! matcher, then shifted by one hop. As in the sketch, the first block starts
//! with `block - hop` zeros. Matches go to the callback, every
//! `print_result_every` seconds with the embedded settings.
//!
//! This module has no platform code: the firmware reads the microphone and
//! reacts to matches; [`Listener`] does the rest. It works without `std`.

use alloc::{vec, vec::Vec};

use crate::config::Config;
use crate::ep_extractor::{EventPoint, BINS};
use crate::features::{Features, Status, Totals};
use crate::index::Index;
use crate::matcher::{Match, Matcher};
use crate::pffft::Pffft;
use crate::window::HAMMING_1024;

const BLOCK: usize = 1024;

/// Converts one microphone sample as the sketch does: amplify with integer
/// wrap-around to 16 bits, then scale to `[-1, 1)`.
#[must_use]
pub fn i16_sample(sample: i16, gain: u16) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "C stores the product in an int16_t"
    )]
    let amplified = (i32::from(gain) * i32::from(sample)) as i16;
    f32::from(amplified) / 32768.0
}

/// One processed audio block, as the browser module shows it
/// (`olaf_spectrum_callback` and `olaf_event_point_callback` in
/// `olaf_wasm.c`).
pub struct Block<'b> {
    /// Blocks processed before this one.
    pub index: usize,
    /// The block's power (or amplitude) spectrum.
    pub magnitudes: &'b [f32; BINS],
    /// Peaks found in this block's frame (empty unless
    /// [`Listener::keep_peaks`] was called).
    pub peaks: &'b [EventPoint],
}

/// Matches a live stream against an index (the sketch's `process_audio_block`
/// and `loop`).
pub struct Listener<'a, I: Index, F: FnMut(&Match<'_>)> {
    config: &'a Config,
    block: Vec<f32>,
    index: usize,
    fft: Pffft,
    fft_in: Vec<f32>,
    fft_out: Vec<f32>,
    power: [f32; BINS],
    features: Features,
    matcher: Matcher<'a, F>,
    db: I,
    hop: usize,
    failed: bool,
    blocks: usize,
}

impl<'a, I: Index, F: FnMut(&Match<'_>)> Listener<'a, I, F> {
    /// A listener with these settings (normally [`Config::esp_32`]) on `db`.
    /// Returns `None` for invalid settings or a block size other than 1024.
    pub fn new(config: &'a Config, db: I, on_result: F) -> Option<Self> {
        if config.error().is_some() || usize::try_from(config.audio_block_size) != Ok(BLOCK) {
            return None;
        }
        let hop = usize::try_from(config.audio_step_size).ok()?;
        if hop == 0 || hop > BLOCK {
            return None;
        }
        Some(Listener {
            config,
            block: vec![0.0; BLOCK],
            index: BLOCK - hop,
            fft: Pffft::new(BLOCK)?,
            fft_in: vec![0.0; BLOCK],
            fft_out: vec![0.0; BLOCK],
            power: [0.0; BINS],
            features: Features::new(config, true),
            matcher: Matcher::new(config, on_result),
            db,
            hop,
            failed: false,
            blocks: 0,
        })
    }

    /// Whether extraction failed; the sketch then stops processing audio.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Audio blocks processed so far (the browser module's block index).
    #[must_use]
    pub fn blocks(&self) -> usize {
        self.blocks
    }

    /// Keeps each block's new peaks for [`Block::peaks`].
    pub fn keep_peaks(&mut self) {
        self.features.keep_peaks();
    }

    /// Frame, peak and fingerprint counts so far.
    pub fn totals(&self) -> &Totals {
        self.features.totals()
    }

    /// The index matched against.
    pub fn index(&mut self) -> &mut I {
        &mut self.db
    }

    /// Adds samples (mono, at the configured rate, in `[-1, 1)`).
    pub fn push(&mut self, samples: &[f32]) {
        self.push_observed(samples, |_| {});
    }

    /// Adds samples like [`Self::push`] and shows every processed block to
    /// `on_block`, after its peaks are found and before it is matched (the
    /// order of `olaf_wasm.c`).
    pub fn push_observed(&mut self, samples: &[f32], mut on_block: impl FnMut(&Block<'_>)) {
        let hop = self.hop;
        let mut rest = samples;
        while !rest.is_empty() && !self.failed {
            let room = &mut self.block[self.index..];
            let take = rest.len().min(room.len());
            room[..take].copy_from_slice(&rest[..take]);
            self.index += take;
            rest = &rest[take..];
            if self.index == BLOCK {
                self.process_block(&mut on_block);
                self.block.copy_within(hop.., 0);
                self.index = BLOCK - hop;
            }
        }
    }

    fn process_block(&mut self, on_block: &mut impl FnMut(&Block<'_>)) {
        for ((x, &s), &w) in self
            .fft_in
            .iter_mut()
            .zip(&self.block)
            .zip(HAMMING_1024.iter())
        {
            *x = s * w;
        }
        self.fft.forward(&self.fft_in, &mut self.fft_out);
        for (p, c) in self.power.iter_mut().zip(self.fft_out.chunks_exact(2)) {
            *p = c[0] * c[0] + c[1] * c[1];
        }
        if self.config.sqrt_magnitude {
            for p in &mut self.power {
                #[expect(clippy::cast_possible_truncation, reason = "C's (float) sqrt(power)")]
                let root = crate::math::sqrt(f64::from(*p)) as f32;
                *p = root;
            }
        }
        self.features.push(&self.power);
        let mut status = self.features.next();
        on_block(&Block {
            index: self.blocks,
            magnitudes: self.features.magnitudes(),
            peaks: self.features.peaks(),
        });
        loop {
            match status {
                Status::Ready => {
                    let fingerprints = self.features.fingerprints();
                    if !fingerprints.is_empty() {
                        self.matcher.match_fingerprints(&mut self.db, fingerprints);
                    }
                }
                Status::Error => {
                    self.failed = true;
                    return;
                }
                _ => break,
            }
            status = self.features.next();
        }
        self.blocks += 1;
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    reason = "small test data, exact expected values"
)]
mod tests {
    use super::*;
    use crate::mem::{MemDb, Reference};

    fn listener(config: &Config) -> Listener<'_, MemDb<'static>, impl FnMut(&Match<'_>)> {
        let reference = Reference {
            fps: &[],
            audio_id: 1,
            audio_path: b"x",
            audio_duration: 1.0,
        };
        Listener::new(config, MemDb::new(reference), |_: &Match<'_>| {}).expect("settings")
    }

    /// A few seconds of a tone sweep with clicks: enough event points.
    fn sweep(seconds: usize) -> Vec<f32> {
        (0..16000 * seconds)
            .map(|i| {
                let t = i as f32 / 16000.0;
                let tone = (t * (400.0 + 300.0 * t) * core::f32::consts::TAU).sin();
                let click = if i % 3000 < 40 { 0.8 } else { 0.0 };
                0.3 * tone + click * ((i * 7919 % 101) as f32 / 50.0 - 1.0)
            })
            .collect()
    }

    #[test]
    fn observed_blocks_are_numbered_and_counted() {
        crate::test_util::time_limited(|| {
            let config = Config::esp_32();
            let mut l = listener(&config);
            let mut indexes = Vec::new();
            // The first block is full after one hop of samples.
            l.push_observed(&vec![0.25; 256 * 10 + 100], |b| indexes.push(b.index));
            assert_eq!(indexes, (0..10).collect::<Vec<_>>());
            assert_eq!(l.blocks(), 10);
            l.push_observed(&[0.25; 156], |b| indexes.push(b.index));
            assert_eq!(indexes.last(), Some(&10));
            assert_eq!(l.blocks(), 11);
        });
    }

    #[test]
    fn observed_spectra_and_peaks_line_up() {
        crate::test_util::time_limited(|| {
            let config = Config::esp_32();
            let mut l = listener(&config);
            l.keep_peaks();
            let mut spectra: Vec<[f32; BINS]> = Vec::new();
            let mut peaks = Vec::new();
            l.push_observed(&sweep(4), |b| {
                assert_eq!(b.index, spectra.len());
                spectra.push(*b.magnitudes);
                peaks.extend_from_slice(b.peaks);
            });
            assert_eq!(spectra.last(), Some(&l.power));
            assert!(peaks.len() > 20, "{} peaks", peaks.len());
            assert_eq!(peaks.len(), l.totals().peaks);
            // A peak is its spectrum's value, at the filter's centre block.
            let correction = 2 * config.half_filter_size_time + 1 - config.filter_size_time;
            for ep in &peaks {
                let block = (ep.time_index + correction) as usize;
                assert_eq!(spectra[block][ep.frequency_bin as usize], ep.magnitude);
            }

            let mut plain = listener(&config);
            let mut seen = 0;
            plain.push_observed(&sweep(4), |b| seen += b.peaks.len());
            assert_eq!(seen, 0);
            assert_eq!(plain.totals().peaks, peaks.len());
        });
    }

    #[test]
    fn samples_are_amplified_with_wrap_around() {
        assert_eq!(i16_sample(100, 40), 4000.0 / 32768.0);
        assert_eq!(i16_sample(-100, 40), -4000.0 / 32768.0);
        assert_eq!(i16_sample(-1000, 40), 25536.0 / 32768.0);
        // 1000 * 40 = 40000 wraps to 40000 - 65536 in an int16_t.
        assert_eq!(i16_sample(1000, 40), -25536.0 / 32768.0);
    }

    #[test]
    fn stops_after_the_last_frame_number() {
        crate::test_util::time_limited(|| {
            let config = Config::esp_32();
            let mut l = listener(&config);
            let samples: Vec<f32> = (0..4096)
                .map(|i| ((i * 7 % 13) as f32 - 6.0) / 8.0)
                .collect();
            l.push(&samples);
            assert!(!l.failed());
            let frames = l.totals().frames;
            assert!(frames > 0);
            l.features.skip_to_frame(i32::MAX as usize);
            l.push(&samples);
            assert!(l.failed());
            assert_eq!(l.totals().frames, i32::MAX as usize);
        });
    }

    #[test]
    fn rejects_other_block_sizes_and_hops() {
        let mut config = Config::esp_32();
        config.audio_step_size = 0;
        let reference = Reference {
            fps: &[],
            audio_id: 1,
            audio_path: b"x",
            audio_duration: 1.0,
        };
        assert!(Listener::new(&config, MemDb::new(reference), |_: &Match<'_>| {}).is_none());
    }

    #[test]
    fn amplitude_spectra_are_roots_of_power() {
        crate::test_util::time_limited(|| {
            let mut config = Config::esp_32();
            let samples: Vec<f32> = (0..2048)
                .map(|i| ((i * 37 % 101) as f32 - 50.0) / 64.0)
                .collect();
            let mut power = listener(&config);
            power.push(&samples);
            let p = power.power;
            config.sqrt_magnitude = true;
            let mut amplitude = listener(&config);
            amplitude.push(&samples);
            for (a, p) in amplitude.power.iter().zip(&p) {
                assert_eq!(a.to_bits(), (f64::from(*p).sqrt() as f32).to_bits());
            }
            assert!(p.iter().any(|&v| v > 1.0));
        });
    }
}
