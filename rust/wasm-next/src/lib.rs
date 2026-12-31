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

//! `olaf-next.wasm`, the demo site's first matcher: it takes the
//! microphone at the browser's own sample rate, resamples it to 16 kHz and
//! recognises one recording with [`olaf_next`]. It holds only that, so
//! that it starts quickly and needs little memory; the exact port is
//! `rust/wasm`.
//!
//! [`Module`] is the platform-free part, tested on the host; the exported
//! functions only move pointers.

pub mod resampler;

use olaf::ep_extractor::EventPoint;
use olaf::matcher::Match;
use olaf_next::{Matcher, Recording};
use resampler::Resampler;

/// The recording's peaks, made by `targets/wasm/listen/make.sh`.
pub static REFERENCE: &[u8] = include_bytes!("../../../targets/wasm/listen/reference-next.peaks");

const HOP: usize = 256;

/// Resampler and matcher for one stream.
pub struct Module<F: FnMut(&Match<'_>)> {
    resampler: Resampler,
    matcher: Matcher<'static, F>,
    hop: Vec<f32>,
}

impl<F: FnMut(&Match<'_>)> Module<F> {
    /// A matcher for audio at `sample_rate` Hz, or `None` when the
    /// resampler can't take that rate.
    ///
    /// # Panics
    /// Never: the compiled-in recording has pairs of peaks (see the tests).
    pub fn new(sample_rate: u32, on_match: F) -> Option<Self> {
        let reference = Recording {
            peaks: REFERENCE,
            audio_id: 1,
            audio_path: b"",
        };
        Some(Module {
            resampler: Resampler::new(sample_rate)?,
            matcher: Matcher::new(reference, on_match).expect("a recording with peaks"),
            hop: Vec::with_capacity(HOP),
        })
    }

    /// Adds mono samples, shows every peak found in them to `on_peak` and
    /// returns how many blocks were matched so far.
    pub fn push(&mut self, samples: &[f32], mut on_peak: impl FnMut(&EventPoint)) -> usize {
        let (matcher, hop) = (&mut self.matcher, &mut self.hop);
        self.resampler.push(samples, |sample| {
            hop.push(sample);
            if hop.len() == HOP {
                matcher.push_observed(hop, |block| block.peaks.iter().for_each(&mut on_peak));
                hop.clear();
            }
        });
        matcher.blocks()
    }
}

#[cfg(target_arch = "wasm32")]
mod exports;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_rates_browsers_use() {
        for rate in [
            16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000, 192_000,
        ] {
            let mut module = Module::new(rate, |_| {}).expect("a common rate");
            let second = vec![0.0; rate as usize];
            assert!(
                (61..=62).contains(&module.push(&second, |_| {})),
                "{rate} Hz"
            );
        }
    }

    #[test]
    fn silence_never_matches() {
        let mut found = 0;
        let mut module = Module::new(48_000, |m| found += m.match_count).expect("a common rate");
        module.push(&vec![0.0; 48_000 * 5], |_| {});
        drop(module);
        assert_eq!(found, 0);
    }
}
