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

//! `olaf-next.wasm`, the demo site's second matcher. It has the exports
//! and imports of `olaf.wasm` (`rust/wasm`, whose `exports.rs` it shares),
//! so the same JavaScript loads it, but it matches against an olaf-next
//! packed index, `targets/wasm/listen/reference-next.olafpk`, made by
//! `olaf_pack store` of the `olaf-rs-v0.2.0-next.1` pre-release
//! (`targets/wasm/listen/make.sh`). It uses the settings that index records:
//! triplets and the library settings; the index keeps hops in units of two
//! and no hash stored more than three times.
//!
//! [`Module`] is the platform-free part, tested on the host; the exported
//! functions only move pointers.

use olaf::config::Config;
use olaf::ep_extractor::BINS;
use olaf::listener::{Block, Listener};
use olaf::matcher::Match;
use olaf::packed::PackedDb;

/// The packed index compiled into the module.
pub static REFERENCE: &[u8] = include_bytes!("../../../targets/wasm/listen/reference-next.olafpk");

/// Where the module's callbacks go: the JavaScript imports in the browser,
/// a recorder in the tests.
pub trait Env {
    /// `olaf_fp_matcher_callback`.
    fn on_match(m: &Match<'_>);
    /// `olaf_spectrum_callback`: one block's magnitudes.
    fn on_spectrum(block_index: i32, magnitudes: &[f32; BINS]);
    /// `olaf_event_point_callback`.
    fn on_event_point(time_index: i32, frequency_bin: i32, magnitude: f32);
}

/// The matcher's state.
pub struct Module {
    config: &'static Config,
    listener: Listener<'static, PackedDb<'static>, fn(&Match<'_>)>,
}

/// `int` as C converts a `size_t` to it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "C's implicit size_t to int conversion"
)]
fn c_int(n: usize) -> i32 {
    n as i32
}

impl Module {
    /// The compiled-in index, with the settings it was made with.
    ///
    /// # Panics
    /// Never: the compiled-in index is valid (see the tests).
    #[must_use]
    pub fn new<E: Env>() -> Module {
        let db = PackedDb::new(REFERENCE).expect("a valid index"); // INFALLIBLE: tested below
        let config: &'static Config = Box::leak(Box::new(db.settings().config()));
        let on_match: fn(&Match<'_>) = E::on_match;
        let mut listener =
            Listener::new(config, db, on_match).expect("the index's settings are valid"); // INFALLIBLE: fixed settings
        listener.keep_peaks();
        Module { config, listener }
    }

    /// `olaf_wasm_describe`: sample rate, block size, step size and the
    /// event point latency in blocks.
    #[must_use]
    pub fn describe(&self) -> [i32; 4] {
        let c = self.config;
        [
            c.audio_sample_rate,
            c.audio_block_size,
            c.audio_step_size,
            c.filter_size_time - 1 - c.half_filter_size_time,
        ]
    }

    /// `olaf_fingerprint_match`: adds mono samples at 16 kHz and returns the
    /// index of the current audio block, or -1 once extraction failed.
    /// With `visualize`, every block's spectrum and new event points go to
    /// `E` before the block is matched.
    pub fn fingerprint_match<E: Env>(&mut self, samples: &[f32], visualize: bool) -> i32 {
        // Display the physical center. Hashes retain the legacy time label.
        let correction = 2 * self.config.half_filter_size_time + 1 - self.config.filter_size_time;
        self.listener.push_observed(samples, |block: &Block<'_>| {
            if visualize {
                E::on_spectrum(c_int(block.index), block.magnitudes);
                for ep in block.peaks {
                    E::on_event_point(ep.time_index + correction, ep.frequency_bin, ep.magnitude);
                }
            }
        });
        if self.listener.failed() {
            -1
        } else {
            c_int(self.listener.blocks())
        }
    }
}

#[cfg(target_arch = "wasm32")]
#[path = "../../wasm/src/exports.rs"]
mod exports;

#[cfg(test)]
mod tests {
    use super::*;
    use olaf::packed::Settings;

    struct Quiet;

    impl Env for Quiet {
        fn on_match(_: &Match<'_>) {}
        fn on_spectrum(_: i32, _: &[f32; BINS]) {}
        fn on_event_point(_: i32, _: i32, _: f32) {}
    }

    #[test]
    fn the_index_is_an_olaf_next_library_index() {
        assert_eq!(&REFERENCE[..8], b"OLAFPK2\0");
        let db = PackedDb::new(REFERENCE).expect("valid");
        assert_eq!(db.settings(), Settings::Esp32Library);
        assert_eq!(db.recordings(), 1);
    }

    #[test]
    fn describes_the_same_audio_grid_as_olaf_wasm() {
        let [rate, block, step, latency] = Module::new::<Quiet>().describe();
        assert_eq!([rate, block, step], [16000, 1024, 256]);
        assert!(latency >= 0);
    }
}
