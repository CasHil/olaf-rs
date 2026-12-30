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

//! Olaf: Overly Lightweight Acoustic Fingerprinting, ported from C to Rust.
//!
//! This crate is a faithful port of the C core in `src/` (the FFT pipeline,
//! the LMDB index, the in-memory index, the matcher and the CSV cache) and of
//! the standalone raw audio CLIs `olaf_c` and `olaf_mem` (`src/olaf.c`). It
//! keeps the extraction profile, hash layout and on-disk database format, so
//! an index written by one version can be queried by the other.
//!
//! Without default features the crate is `no_std` (it needs `alloc`), for
//! microcontrollers such as the ESP32: the FFT front end, the feature
//! extractor, the matcher and the in-memory index work without an operating
//! system. Messages the C code prints to `stderr` go to [`diag`].
//!
//! Copyright (C) 2019-2025 Joren Six. Licensed under the GNU Affero General
//! Public License, version 3 or later. See `LICENSE` in the repository root.

#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(target_arch = "xtensa", feature(asm_experimental_arch))]

extern crate alloc;

#[macro_use]
pub mod diag;

mod block_spectrum;
pub(crate) mod cast;
pub mod cfmt;
pub mod config;
#[cfg(all(feature = "std", target_arch = "x86_64"))]
pub(crate) mod cpu;
pub mod ep_extractor;
pub mod features;
pub mod fp_extractor;
pub mod gabor;
pub mod gbr;
pub mod geometry;
pub mod hash_table;
pub mod index;
#[cfg(any(lean_engine, test))]
mod lane_fft;
mod lean_kernels;
#[cfg(any(lean_engine, test))]
mod lean_peaks;
pub mod listener;
/// Recognises one recording in live audio as early as the evidence allows
/// (not in upstream Olaf).
///
/// [`crate::listener::Listener`] follows the C code: it collects 30 peaks,
/// combines them into at most 30 fingerprints and reports once a second.
/// [`live::LiveMatcher`] hashes the same way ([`crate::fp_extractor::hash`]) but
/// looks every pair of peaks up as soon as its second peak is found, leaves no pair out
/// and reports at the first audio block with enough evidence. Each hit
/// counts for how unlikely it is by chance: hits on a hash the recording
/// has often say little.
///
/// The recording is stored as its peaks ([`live::pack_peaks`]), and
/// [`live::LiveMatcher::new`] builds the index of pairs from them.
/// `rust/bench/live` chose the settings and measures them.
pub mod live;
pub mod log_peaks;
pub mod matcher;
pub mod max_filter;
pub mod mem;
pub mod meta;
pub mod packed;
pub mod pffft;
#[cfg(any(soft_engine, test))]
mod soft_float;
pub mod spectral;
pub mod window;
pub mod zig_sort;

#[cfg(feature = "lmdb")]
pub mod db;
#[cfg(feature = "std")]
pub mod out;
#[cfg(feature = "std")]
pub mod processor;
#[cfg(feature = "std")]
pub mod reader;
#[cfg(feature = "std")]
pub mod writers;

/// Small float helpers that use the standard library when it is there and
/// `libm` otherwise. `sqrt` rounds correctly either way. For `cosf` and
/// `sinf` a test checks that `libm` gives the platform's results for every
/// twiddle factor the 1024-point FFT uses.
pub(crate) mod math {
    pub fn sqrt(x: f64) -> f64 {
        #[cfg(feature = "std")]
        let r = x.sqrt();
        #[cfg(not(feature = "std"))]
        let r = libm::sqrt(x);
        r
    }
    pub fn ln(x: f32) -> f32 {
        #[cfg(feature = "std")]
        let r = x.ln();
        #[cfg(not(feature = "std"))]
        let r = libm::logf(x);
        r
    }
    pub fn cosf(x: f32) -> f32 {
        #[cfg(feature = "std")]
        let r = x.cos();
        #[cfg(not(feature = "std"))]
        let r = libm::cosf(x);
        r
    }
    pub fn sinf(x: f32) -> f32 {
        #[cfg(feature = "std")]
        let r = x.sin();
        #[cfg(not(feature = "std"))]
        let r = libm::sinf(x);
        r
    }

    #[cfg(test)]
    #[allow(clippy::float_cmp, reason = "exact expected values")]
    mod tests {
        #[test]
        fn square_root() {
            assert_eq!(super::sqrt(6.25), 2.5);
            assert_eq!(super::sqrt(0.0), 0.0);
        }
    }
}

/// Helpers for the unit tests.
#[cfg(all(test, feature = "std"))]
pub(crate) mod test_util {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::Duration;

    /// A fresh, empty directory for one test.
    pub fn temp_dir(name: &str) -> String {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("olaf-test-{}-{name}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().into_owned()
    }

    /// Runs `f` on its own thread. If it takes more than ten seconds, the
    /// whole test program stops with a failure: a search or chain walk that
    /// loops forever would otherwise keep the test run waiting for good.
    pub fn time_limited<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        time_limited_to(10, f)
    }

    /// [`time_limited`] with a limit of `seconds`, for slow tests.
    pub fn time_limited_to<T: Send + 'static>(
        seconds: u64,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let (done, finished) = channel();
        let worker = std::thread::spawn(move || {
            let result = f();
            let _ = done.send(());
            result
        });
        if let Err(RecvTimeoutError::Timeout) = finished.recv_timeout(Duration::from_secs(seconds))
        {
            eprintln!("a test ran for more than {seconds} seconds; stopping");
            std::process::exit(1);
        }
        match worker.join() {
            Ok(result) => result,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
}
