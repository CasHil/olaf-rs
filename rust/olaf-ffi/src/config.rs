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

//! `olaf_config.h` and the private checks of `olaf_config_internal.h`.

use std::ffi::{c_char, c_int, c_void};
use std::ptr;

use olaf_core::config::Config;

/// `struct Olaf_Config`, field for field.
#[repr(C)]
pub struct OlafConfig {
    pub db_folder: *mut c_char,
    pub audio_block_size: c_int,
    pub audio_sample_rate: c_int,
    pub audio_step_size: c_int,
    pub bytes_per_audio_sample: c_int,
    pub verbose: bool,
    pub min_pair_frame_runs: u8,
    pub max_event_points_per_block: c_int,
    pub filter_size_time: c_int,
    pub half_filter_size_time: c_int,
    pub filter_size_frequency: c_int,
    pub half_filter_size_frequency: c_int,
    pub min_event_point_magnitude: f32,
    pub min_frequency_bin: c_int,
    pub max_frequency_bin: c_int,
    pub max_event_point_usages: c_int,
    pub max_event_points: c_int,
    pub event_point_threshold: c_int,
    pub sqrt_magnitude: bool,
    pub use_magnitude_info: bool,
    pub number_of_eps_per_fp: c_int,
    pub min_time_distance: c_int,
    pub max_time_distance: c_int,
    pub min_freq_distance: c_int,
    pub max_freq_distance: c_int,
    pub max_fingerprints: usize,
    pub max_results: usize,
    pub search_range: c_int,
    pub min_match_count: c_int,
    pub min_match_time_diff: f32,
    pub keep_matches_for: f32,
    pub print_result_every: f32,
    pub max_db_collisions: usize,
    pub pcm_read: Option<unsafe extern "C" fn(*mut c_void, *mut f32, c_int) -> c_int>,
    pub pcm_context: *mut c_void,
}

impl OlafConfig {
    /// The Rust settings with these values. The database folder is not
    /// needed by the parts that take a `Config`.
    pub fn to_core(&self) -> Config {
        Config {
            db_folder: String::new(),
            audio_block_size: self.audio_block_size,
            audio_sample_rate: self.audio_sample_rate,
            audio_step_size: self.audio_step_size,
            bytes_per_audio_sample: self.bytes_per_audio_sample,
            verbose: self.verbose,
            min_pair_frame_runs: self.min_pair_frame_runs,
            max_event_points_per_block: self.max_event_points_per_block,
            filter_size_time: self.filter_size_time,
            half_filter_size_time: self.half_filter_size_time,
            filter_size_frequency: self.filter_size_frequency,
            half_filter_size_frequency: self.half_filter_size_frequency,
            min_event_point_magnitude: self.min_event_point_magnitude,
            min_frequency_bin: self.min_frequency_bin,
            max_frequency_bin: self.max_frequency_bin,
            max_event_point_usages: self.max_event_point_usages,
            max_event_points: self.max_event_points,
            event_point_threshold: self.event_point_threshold,
            sqrt_magnitude: self.sqrt_magnitude,
            use_magnitude_info: self.use_magnitude_info,
            number_of_eps_per_fp: self.number_of_eps_per_fp,
            min_time_distance: self.min_time_distance,
            max_time_distance: self.max_time_distance,
            min_freq_distance: self.min_freq_distance,
            max_freq_distance: self.max_freq_distance,
            max_fingerprints: self.max_fingerprints,
            max_results: self.max_results,
            search_range: self.search_range,
            min_match_count: self.min_match_count,
            min_match_time_diff: self.min_match_time_diff,
            keep_matches_for: self.keep_matches_for,
            print_result_every: self.print_result_every,
            max_db_collisions: self.max_db_collisions,
            ext: olaf_core::config::Extensions::default(),
        }
    }

    fn from_core(c: &Config, db_folder: *mut c_char) -> OlafConfig {
        OlafConfig {
            db_folder,
            audio_block_size: c.audio_block_size,
            audio_sample_rate: c.audio_sample_rate,
            audio_step_size: c.audio_step_size,
            bytes_per_audio_sample: c.bytes_per_audio_sample,
            verbose: c.verbose,
            min_pair_frame_runs: c.min_pair_frame_runs,
            max_event_points_per_block: c.max_event_points_per_block,
            filter_size_time: c.filter_size_time,
            half_filter_size_time: c.half_filter_size_time,
            filter_size_frequency: c.filter_size_frequency,
            half_filter_size_frequency: c.half_filter_size_frequency,
            min_event_point_magnitude: c.min_event_point_magnitude,
            min_frequency_bin: c.min_frequency_bin,
            max_frequency_bin: c.max_frequency_bin,
            max_event_point_usages: c.max_event_point_usages,
            max_event_points: c.max_event_points,
            event_point_threshold: c.event_point_threshold,
            sqrt_magnitude: c.sqrt_magnitude,
            use_magnitude_info: c.use_magnitude_info,
            number_of_eps_per_fp: c.number_of_eps_per_fp,
            min_time_distance: c.min_time_distance,
            max_time_distance: c.max_time_distance,
            min_freq_distance: c.min_freq_distance,
            max_freq_distance: c.max_freq_distance,
            max_fingerprints: c.max_fingerprints,
            max_results: c.max_results,
            search_range: c.search_range,
            min_match_count: c.min_match_count,
            min_match_time_diff: c.min_match_time_diff,
            keep_matches_for: c.keep_matches_for,
            print_result_every: c.print_result_every,
            max_db_collisions: c.max_db_collisions,
            pcm_read: None,
            pcm_context: ptr::null_mut(),
        }
    }
}

/// A `malloc`ed copy of `bytes` with a NUL, so C callers can `free` it.
fn c_string(bytes: &[u8]) -> *mut c_char {
    // SAFETY: plain allocation; checked for NULL below.
    let p = unsafe { libc::malloc(bytes.len() + 1) }.cast::<u8>();
    if !p.is_null() {
        // SAFETY: p has room for bytes and the NUL.
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            *p.add(bytes.len()) = 0;
        }
    }
    p.cast()
}

/// `calloc`s a configuration from `settings`, as the C constructors do.
fn allocate(settings: &Config, db_folder: *mut c_char) -> *mut OlafConfig {
    if db_folder.is_null() {
        crate::set_errno(libc::ENOMEM);
        return ptr::null_mut();
    }
    // SAFETY: plain allocation; checked for NULL below.
    let config = unsafe { libc::calloc(1, std::mem::size_of::<OlafConfig>()) }.cast::<OlafConfig>();
    if config.is_null() {
        // SAFETY: db_folder was allocated with malloc above.
        unsafe { libc::free(db_folder.cast()) };
        crate::set_errno(libc::ENOMEM);
        return ptr::null_mut();
    }
    // SAFETY: config is a fresh allocation of the right size and alignment.
    unsafe { config.write(OlafConfig::from_core(settings, db_folder)) };
    config
}

/// The database folder of `olaf_config_default`: `$HOME/.olaf/db/`, or `db`.
/// `Config::default_desktop` has already printed the message for a missing HOME.
fn default_folder() -> *mut c_char {
    // SAFETY: getenv returns NULL or a NUL-terminated string.
    let home = unsafe { libc::getenv(c"HOME".as_ptr()) };
    if home.is_null() {
        return c_string(b"db");
    }
    // SAFETY: home is a NUL-terminated string from getenv.
    let mut path = unsafe { crate::cio::c_bytes(home) }.to_vec();
    path.extend_from_slice(b"/.olaf/db/");
    c_string(&path)
}

/// Desktop settings.
#[no_mangle]
pub extern "C" fn olaf_config_default() -> *mut OlafConfig {
    let settings = Config::default_desktop();
    allocate(&settings, default_folder())
}

/// The desktop settings with the test database folder.
#[no_mangle]
pub extern "C" fn olaf_config_test() -> *mut OlafConfig {
    let settings = Config::default_desktop();
    allocate(&settings, c_string(b"support/test/olaf_test_db"))
}

/// ESP32 settings.
#[no_mangle]
pub extern "C" fn olaf_config_esp_32() -> *mut OlafConfig {
    let settings = Config::esp_32();
    allocate(&settings, default_folder())
}

/// In-memory matching settings.
#[no_mangle]
pub extern "C" fn olaf_config_mem() -> *mut OlafConfig {
    let settings = Config::mem();
    allocate(&settings, default_folder())
}

/// Frees a configuration and its folder string.
#[no_mangle]
pub unsafe extern "C" fn olaf_config_destroy(config: *mut OlafConfig) {
    if config.is_null() {
        return;
    }
    // SAFETY: config came from one of the constructors above (calloc), and its
    // folder from malloc or the caller's own malloc.
    unsafe {
        libc::free((*config).db_folder.cast());
        libc::free(config.cast());
    }
}

type Check = Option<&'static str>;

macro_rules! require {
    ($cond:expr, $msg:expr) => {
        if !($cond) {
            return Some($msg);
        }
    };
}

const EVENT_POINT_BYTES: usize = 16;
const FINGERPRINT_BYTES: usize = 36;

/// `olaf_config_audio_error`.
pub fn audio_error(c: Option<&OlafConfig>) -> Check {
    let Some(c) = c else {
        return Some("config must not be NULL");
    };
    require!(
        c.audio_block_size > 0 && c.audio_block_size as usize <= usize::MAX / 4,
        "audioBlockSize must be positive and fit an audio buffer"
    );
    require!(
        c.bytes_per_audio_sample == 4,
        "bytesPerAudioSample must be 4"
    );
    require!(
        c.audio_step_size >= 1 && c.audio_step_size <= c.audio_block_size,
        "audioStepSize must be between 1 and audioBlockSize"
    );
    require!(c.audio_sample_rate > 0, "audioSampleRate must be positive");
    None
}

/// `olaf_config_fft_error`.
pub fn fft_error(c: Option<&OlafConfig>) -> Check {
    if let Some(e) = audio_error(c) {
        return Some(e);
    }
    let c = c?;
    require!(
        c.audio_block_size == 1024,
        "audioBlockSize must be 1024 for the extraction pipeline"
    );
    None
}

/// `olaf_config_ep_error`.
pub fn ep_error(c: Option<&OlafConfig>) -> Check {
    if let Some(e) = fft_error(c) {
        return Some(e);
    }
    let c = c?;
    require!(
        c.max_event_points > 0 && c.max_event_points as usize <= usize::MAX / EVENT_POINT_BYTES,
        "maxEventPoints must be positive and fit an event point buffer"
    );
    require!(
        c.event_point_threshold >= 0 && c.event_point_threshold < c.max_event_points,
        "eventPointThreshold must be nonnegative and below maxEventPoints"
    );
    require!(
        c.filter_size_time >= 2 && c.filter_size_time as usize <= usize::MAX / 8,
        "filterSizeTime must be at least 2 and fit filter buffers"
    );
    require!(
        c.half_filter_size_time == c.filter_size_time / 2,
        "halfFilterSizeTime must equal filterSizeTime / 2"
    );
    require!(
        c.filter_size_frequency > 0,
        "filterSizeFrequency must be positive"
    );
    require!(
        c.half_filter_size_frequency == c.filter_size_frequency / 2,
        "halfFilterSizeFrequency must equal filterSizeFrequency / 2"
    );
    require!(
        c.min_frequency_bin >= 0 && c.min_frequency_bin < c.audio_block_size / 2,
        "minFrequencyBin must be within the magnitude buffer"
    );
    require!(
        c.max_frequency_bin >= 9
            && c.max_frequency_bin >= c.min_frequency_bin
            && c.max_frequency_bin < c.audio_block_size / 2,
        "maxFrequencyBin must be within 9..511 and at least minFrequencyBin"
    );
    require!(
        c.min_event_point_magnitude.is_finite() && c.min_event_point_magnitude >= 0.0,
        "minEventPointMagnitude must be finite and nonnegative"
    );
    None
}

/// `olaf_config_fp_error`.
pub fn fp_error(c: Option<&OlafConfig>) -> Check {
    let Some(c) = c else {
        return Some("config must not be NULL");
    };
    require!(
        c.max_event_points > 0 && c.max_event_points as usize <= usize::MAX / EVENT_POINT_BYTES,
        "maxEventPoints must be positive and fit an event point buffer"
    );
    require!(
        c.number_of_eps_per_fp == 2 || c.number_of_eps_per_fp == 3,
        "numberOfEPsPerFP must be 2 or 3"
    );
    require!(
        c.min_time_distance >= 1 && c.max_time_distance >= c.min_time_distance,
        "minTimeDistance must be positive and at most maxTimeDistance"
    );
    require!(
        c.min_freq_distance >= 0 && c.max_freq_distance >= c.min_freq_distance,
        "minFreqDistance must be nonnegative and at most maxFreqDistance"
    );
    require!(
        c.max_fingerprints > 0 && c.max_fingerprints <= usize::MAX / FINGERPRINT_BYTES,
        "maxFingerprints must be positive and fit a fingerprint buffer"
    );
    require!(
        c.max_event_point_usages > 0
            && c.max_fingerprints <= (c_int::MAX - c.max_event_point_usages) as usize,
        "maxEventPointUsages plus maxFingerprints must fit int"
    );
    None
}

/// `olaf_config_matcher_error`.
pub fn matcher_error(c: Option<&OlafConfig>) -> Check {
    let Some(c) = c else {
        return Some("config must not be NULL");
    };
    let blocks =
        |s: f32| f64::from(s) * f64::from(c.audio_sample_rate) / f64::from(c.audio_step_size);
    require!(
        c.audio_sample_rate > 0 && c.audio_step_size > 0,
        "audioSampleRate and audioStepSize must be positive"
    );
    require!(
        c.max_results > 0 && c.max_results <= usize::MAX / 8,
        "maxResults must be positive and fit a results buffer"
    );
    require!(
        c.max_db_collisions > 0 && c.max_db_collisions <= usize::MAX / 8,
        "maxDBCollisions must be positive and fit a collision buffer"
    );
    require!(c.search_range >= 0, "searchRange must be nonnegative");
    require!(c.min_pair_frame_runs <= 5, "minPairFrameRuns exceeds five");
    require!(c.min_match_count >= 1, "minMatchCount must be positive");
    require!(
        c.min_match_time_diff.is_finite() && c.min_match_time_diff >= 0.0,
        "minMatchTimeDiff must be finite and nonnegative"
    );
    require!(
        c.keep_matches_for.is_finite()
            && c.keep_matches_for >= 0.0
            && blocks(c.keep_matches_for) <= f64::from(c_int::MAX),
        "keepMatchesFor must be finite, nonnegative and fit int blocks"
    );
    require!(
        c.print_result_every.is_finite()
            && c.print_result_every >= 0.0
            && blocks(c.print_result_every) <= f64::from(c_int::MAX),
        "printResultEvery must be finite, nonnegative and fit int blocks"
    );
    None
}

/// `olaf_config_check`: prints the problem, sets `errno` to `EINVAL` and
/// returns false; returns true when there is none.
pub fn check(error: Check) -> bool {
    match error {
        None => true,
        Some(e) => {
            crate::eprintf!("Invalid Olaf configuration: {e}\n");
            crate::set_errno(libc::EINVAL);
            false
        }
    }
}

/// The configuration behind a C pointer, if it is not NULL.
///
/// # Safety
/// `p` is NULL or points to a live configuration.
pub unsafe fn get<'a>(p: *const OlafConfig) -> Option<&'a OlafConfig> {
    // SAFETY: guaranteed by the caller.
    unsafe { p.as_ref() }
}
