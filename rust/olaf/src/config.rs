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

//! Default settings and the configuration checks (`olaf_config.c`,
//! `olaf_config_internal.h`).

use alloc::string::{String, ToString};

/// Settings shared by every stage of the pipeline. Field names follow the C
/// `Olaf_Config` struct in snake case.
#[derive(Clone, Debug)]
pub struct Config {
    /// Folder that holds the LMDB files, with a trailing separator.
    pub db_folder: String,
    pub audio_block_size: i32,
    pub audio_sample_rate: i32,
    pub audio_step_size: i32,
    pub bytes_per_audio_sample: i32,
    pub verbose: bool,
    pub min_pair_frame_runs: u8,
    pub max_event_points_per_block: i32,
    pub filter_size_time: i32,
    pub half_filter_size_time: i32,
    pub filter_size_frequency: i32,
    pub half_filter_size_frequency: i32,
    pub min_event_point_magnitude: f32,
    pub min_frequency_bin: i32,
    pub max_frequency_bin: i32,
    pub max_event_point_usages: i32,
    pub max_event_points: i32,
    pub event_point_threshold: i32,
    pub sqrt_magnitude: bool,
    pub use_magnitude_info: bool,
    pub number_of_eps_per_fp: i32,
    pub min_time_distance: i32,
    pub max_time_distance: i32,
    pub min_freq_distance: i32,
    pub max_freq_distance: i32,
    pub max_fingerprints: usize,
    pub max_results: usize,
    pub search_range: i32,
    pub min_match_count: i32,
    pub min_match_time_diff: f32,
    pub keep_matches_for: f32,
    pub print_result_every: f32,
    pub max_db_collisions: usize,
    /// Matching changes that upstream Olaf does not have. All off by
    /// default, which keeps results byte-identical to upstream.
    pub ext: Extensions,
}

/// Opt-in changes to matching that are not in upstream Olaf (see
/// `rust/bench/embedded`). [`Extensions::default`] turns them all off.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extensions {
    /// Count a candidate's votes together with those of the neighbouring
    /// time offsets of the same recording. Upstream bins offsets by four
    /// hops, so a match whose offset sits on a bin edge splits its votes.
    pub merge_adjacent_offsets: bool,
    /// Grow the candidate table at one bucket per candidate instead of
    /// three: less RAM, and candidates come out in another order when
    /// counts tie.
    pub lean_candidate_table: bool,
}

impl Config {
    /// Desktop settings (`olaf_config_default`). The database lives in
    /// `$HOME/.olaf/db/`, or `db` when `HOME` is unset. Without the `std`
    /// feature there is no `HOME`, as on an ESP32, so it is always `db`.
    #[must_use]
    pub fn default_desktop() -> Config {
        #[cfg(feature = "std")]
        let home = std::env::var_os("HOME");
        #[cfg(not(feature = "std"))]
        let home: Option<String> = None;
        let db_folder = match home {
            #[cfg(feature = "std")]
            Some(home) => alloc::format!("{}/.olaf/db/", home.to_string_lossy()),
            #[cfg(not(feature = "std"))]
            Some(_) => unreachable!(),
            None => {
                no_home_message();
                "db".to_string()
            }
        };
        Config {
            db_folder,
            audio_block_size: 1024,
            audio_sample_rate: 16000,
            audio_step_size: 128,
            bytes_per_audio_sample: 4,
            verbose: false,
            min_pair_frame_runs: 1,
            max_event_points_per_block: 0,
            filter_size_time: 24,
            half_filter_size_time: 12,
            filter_size_frequency: 103,
            half_filter_size_frequency: 51,
            min_event_point_magnitude: 0.001,
            min_frequency_bin: 9,
            max_frequency_bin: 470,
            max_event_point_usages: 10,
            max_event_points: 60,
            event_point_threshold: 30,
            sqrt_magnitude: false,
            use_magnitude_info: false,
            number_of_eps_per_fp: 3,
            min_time_distance: 2,
            max_time_distance: 33,
            min_freq_distance: 1,
            max_freq_distance: 128,
            max_fingerprints: 300,
            max_results: 50,
            search_range: 4,
            min_match_count: 6,
            min_match_time_diff: 0.0,
            keep_matches_for: 0.0,
            print_result_every: 0.0,
            max_db_collisions: 2500,
            ext: Extensions::default(),
        }
    }

    /// Embedded settings (`olaf_config_esp_32`).
    #[must_use]
    pub fn esp_32() -> Config {
        let mut c = Config::default_desktop();
        c.verbose = false;
        c.number_of_eps_per_fp = 2;
        c.max_event_point_usages = 20;
        c.audio_step_size = 256;
        c.filter_size_time = 12;
        c.half_filter_size_time = 6;
        c.min_time_distance = 1;
        c.max_time_distance = 17;
        c.max_results = 20;
        c.max_event_points = 50;
        c.event_point_threshold = 30;
        c.max_fingerprints = 30;
        c.search_range = 5;
        c.max_db_collisions = 50;
        c.min_match_count = 4;
        c.min_pair_frame_runs = 5;
        c.min_match_time_diff = 1.0;
        c.keep_matches_for = 9.0;
        c.print_result_every = 1.0;
        c
    }

    /// Embedded settings for a microcontroller that recognises many
    /// recordings from a [`crate::packed`] index (not in upstream Olaf).
    ///
    /// Upstream's ESP32 settings match pairs of peaks against one short
    /// reference. Pair hashes carry few bits, so in an index of hours they
    /// collide often: recall drops and the matcher's candidate table outgrows
    /// a microcontroller's RAM. These settings use triplets, as the desktop
    /// does, with more fingerprints per frame, a stricter match count, a
    /// narrower search and a shorter memory. Peaks are taken up to 3.5 kHz
    /// only (bin 224), the band a small speaker and a MEMS microphone share,
    /// a little denser in time than the index's (see
    /// [`crate::packed::Settings::store_config`]), and votes of adjacent
    /// offsets count together, in a leaner candidate table ([`Extensions`]).
    /// Chosen with `rust/bench/embedded`: on a 12-hour index they find 92% of
    /// 10-second noisy clips against 73% for the upstream settings, with no
    /// false alarms, a fifth of the RAM and a fifth of the CPU time.
    #[must_use]
    pub fn esp_32_library() -> Config {
        let mut c = Config::esp_32();
        c.number_of_eps_per_fp = 3;
        c.max_time_distance = 33;
        c.max_fingerprints = 90;
        c.min_match_count = 5;
        c.search_range = 3;
        c.keep_matches_for = 4.0;
        c.max_frequency_bin = 224;
        c.filter_size_time = 10;
        c.half_filter_size_time = 5;
        c.ext.merge_adjacent_offsets = true;
        c.ext.lean_candidate_table = true;
        c
    }

    /// In-memory index settings (`olaf_config_mem`): the embedded settings,
    /// but more results and no streaming (results after the whole file).
    #[must_use]
    pub fn mem() -> Config {
        let mut c = Config::esp_32();
        c.max_results = 10;
        c.print_result_every = 0.0;
        c.keep_matches_for = 0.0;
        c.verbose = false;
        c
    }

    fn blocks(&self, seconds: f32) -> f64 {
        f64::from(seconds) * f64::from(self.audio_sample_rate) / f64::from(self.audio_step_size)
    }

    /// Converts seconds to analysis hops (`olaf_config_duration_blocks`).
    #[must_use]
    pub fn duration_blocks(&self, seconds: f32) -> i32 {
        crate::cast::to_i32(self.blocks(seconds))
    }

    fn audio_error(&self) -> Option<&'static str> {
        if self.audio_block_size <= 0 {
            return Some("audioBlockSize must be positive and fit an audio buffer");
        }
        if self.bytes_per_audio_sample != 4 {
            return Some("bytesPerAudioSample must be 4");
        }
        if self.audio_step_size < 1 || self.audio_step_size > self.audio_block_size {
            return Some("audioStepSize must be between 1 and audioBlockSize");
        }
        if self.audio_sample_rate <= 0 {
            return Some("audioSampleRate must be positive");
        }
        None
    }

    fn ep_error(&self) -> Option<&'static str> {
        if let Some(e) = self.audio_error() {
            return Some(e);
        }
        if self.audio_block_size != 1024 {
            return Some("audioBlockSize must be 1024 for the extraction pipeline");
        }
        if self.max_event_points <= 0 {
            return Some("maxEventPoints must be positive and fit an event point buffer");
        }
        if self.event_point_threshold < 0 || self.event_point_threshold >= self.max_event_points {
            return Some("eventPointThreshold must be nonnegative and below maxEventPoints");
        }
        if self.filter_size_time < 2 {
            return Some("filterSizeTime must be at least 2 and fit filter buffers");
        }
        if self.half_filter_size_time != self.filter_size_time / 2 {
            return Some("halfFilterSizeTime must equal filterSizeTime / 2");
        }
        if self.filter_size_frequency <= 0 {
            return Some("filterSizeFrequency must be positive");
        }
        if self.half_filter_size_frequency != self.filter_size_frequency / 2 {
            return Some("halfFilterSizeFrequency must equal filterSizeFrequency / 2");
        }
        if self.min_frequency_bin < 0 || self.min_frequency_bin >= self.audio_block_size / 2 {
            return Some("minFrequencyBin must be within the magnitude buffer");
        }
        if self.max_frequency_bin < 9
            || self.max_frequency_bin < self.min_frequency_bin
            || self.max_frequency_bin >= self.audio_block_size / 2
        {
            return Some("maxFrequencyBin must be within 9..511 and at least minFrequencyBin");
        }
        if !self.min_event_point_magnitude.is_finite() || self.min_event_point_magnitude < 0.0 {
            return Some("minEventPointMagnitude must be finite and nonnegative");
        }
        None
    }

    fn fp_error(&self) -> Option<&'static str> {
        if self.max_event_points <= 0 {
            return Some("maxEventPoints must be positive and fit an event point buffer");
        }
        if self.number_of_eps_per_fp != 2 && self.number_of_eps_per_fp != 3 {
            return Some("numberOfEPsPerFP must be 2 or 3");
        }
        if self.min_time_distance < 1 || self.max_time_distance < self.min_time_distance {
            return Some("minTimeDistance must be positive and at most maxTimeDistance");
        }
        if self.min_freq_distance < 0 || self.max_freq_distance < self.min_freq_distance {
            return Some("minFreqDistance must be nonnegative and at most maxFreqDistance");
        }
        if self.max_fingerprints == 0 {
            return Some("maxFingerprints must be positive and fit a fingerprint buffer");
        }
        if self.max_event_point_usages <= 0
            || usize::try_from(i32::MAX - self.max_event_point_usages)
                .is_ok_and(|room| self.max_fingerprints > room)
        {
            return Some("maxEventPointUsages plus maxFingerprints must fit int");
        }
        None
    }

    fn matcher_error(&self) -> Option<&'static str> {
        if self.audio_sample_rate <= 0 || self.audio_step_size <= 0 {
            return Some("audioSampleRate and audioStepSize must be positive");
        }
        if self.max_results == 0 {
            return Some("maxResults must be positive and fit a results buffer");
        }
        if self.max_db_collisions == 0 {
            return Some("maxDBCollisions must be positive and fit a collision buffer");
        }
        if self.search_range < 0 {
            return Some("searchRange must be nonnegative");
        }
        if self.min_pair_frame_runs > 5 {
            return Some("minPairFrameRuns exceeds five");
        }
        if self.min_match_count < 1 {
            return Some("minMatchCount must be positive");
        }
        if !self.min_match_time_diff.is_finite() || self.min_match_time_diff < 0.0 {
            return Some("minMatchTimeDiff must be finite and nonnegative");
        }
        if !self.keep_matches_for.is_finite()
            || self.keep_matches_for < 0.0
            || self.blocks(self.keep_matches_for) > f64::from(i32::MAX)
        {
            return Some("keepMatchesFor must be finite, nonnegative and fit int blocks");
        }
        if !self.print_result_every.is_finite()
            || self.print_result_every < 0.0
            || self.blocks(self.print_result_every) > f64::from(i32::MAX)
        {
            return Some("printResultEvery must be finite, nonnegative and fit int blocks");
        }
        None
    }

    /// The first problem with these settings, as `olaf_config_error` reports it.
    #[must_use]
    pub fn error(&self) -> Option<&'static str> {
        self.ep_error()
            .or_else(|| self.fp_error())
            .or_else(|| self.matcher_error())
    }

    /// Prints the problem like `olaf_config_check` and returns whether the
    /// settings are valid.
    #[must_use]
    pub fn check(&self) -> bool {
        match self.error() {
            None => true,
            Some(e) => {
                crate::ceprintln!("Invalid Olaf configuration: {e}");
                false
            }
        }
    }
}

/// C prints this without a newline, so the next message continues the line.
fn no_home_message() {
    let message = "No home directory found, will use './db' as db folder";
    #[cfg(feature = "std")]
    eprint!("{message}");
    #[cfg(not(feature = "std"))]
    crate::diag::emit_raw(format_args!("{message}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    type Setter = fn(&mut Config, f32);

    #[test]
    fn check_reports_invalid_settings() {
        let mut c = Config::esp_32();
        assert!(c.check());
        c.audio_block_size = 512;
        assert!(c.error().is_some());
        assert!(!c.check());
    }

    fn error_after(change: impl FnOnce(&mut Config)) -> Option<&'static str> {
        let mut c = Config::default_desktop();
        assert_eq!(c.error(), None);
        change(&mut c);
        c.error()
    }

    fn rejected(change: impl FnOnce(&mut Config), field: &str) {
        let message = error_after(change).unwrap_or_else(|| panic!("{field} accepted"));
        assert!(message.starts_with(field), "{field}: {message}");
    }

    #[test]
    fn audio_settings_are_bounded() {
        rejected(|c| c.audio_block_size = 0, "audioBlockSize");
        rejected(|c| c.bytes_per_audio_sample = 2, "bytesPerAudioSample");
        rejected(|c| c.audio_step_size = 0, "audioStepSize");
        rejected(
            |c| c.audio_step_size = c.audio_block_size + 1,
            "audioStepSize",
        );
        assert_eq!(error_after(|c| c.audio_step_size = 1), None);
        assert_eq!(
            error_after(|c| c.audio_step_size = c.audio_block_size),
            None
        );
        rejected(|c| c.audio_sample_rate = 0, "audioSampleRate");
    }

    #[test]
    fn extraction_settings_are_bounded() {
        rejected(|c| c.max_event_points = 0, "maxEventPoints");
        rejected(|c| c.event_point_threshold = -1, "eventPointThreshold");
        rejected(
            |c| c.event_point_threshold = c.max_event_points,
            "eventPointThreshold",
        );
        assert_eq!(error_after(|c| c.event_point_threshold = 0), None);
        assert_eq!(
            error_after(|c| c.event_point_threshold = c.max_event_points - 1),
            None
        );
        assert_eq!(
            error_after(|c| {
                c.filter_size_time = 2;
                c.half_filter_size_time = 1;
            }),
            None
        );
        assert_eq!(error_after(|c| c.min_frequency_bin = 0), None);
        assert_eq!(
            error_after(|c| {
                c.min_frequency_bin = 9;
                c.max_frequency_bin = 9;
            }),
            None
        );
        assert_eq!(error_after(|c| c.min_event_point_magnitude = 0.0), None);
        rejected(|c| c.filter_size_time = 1, "filterSizeTime");
        rejected(|c| c.half_filter_size_time += 1, "halfFilterSizeTime");
        rejected(|c| c.filter_size_frequency = 0, "filterSizeFrequency");
        rejected(
            |c| c.half_filter_size_frequency += 1,
            "halfFilterSizeFrequency",
        );
        rejected(|c| c.min_frequency_bin = -1, "minFrequencyBin");
        rejected(|c| c.min_frequency_bin = 512, "minFrequencyBin");
        rejected(|c| c.max_frequency_bin = 8, "maxFrequencyBin");
        rejected(|c| c.max_frequency_bin = 512, "maxFrequencyBin");
        rejected(
            |c| {
                c.min_frequency_bin = 100;
                c.max_frequency_bin = 99;
            },
            "maxFrequencyBin",
        );
        assert_eq!(error_after(|c| c.max_frequency_bin = 511), None);
        rejected(
            |c| c.min_event_point_magnitude = -1.0,
            "minEventPointMagnitude",
        );
        rejected(
            |c| c.min_event_point_magnitude = f32::NAN,
            "minEventPointMagnitude",
        );
    }

    #[test]
    fn fingerprint_settings_are_bounded() {
        rejected(|c| c.number_of_eps_per_fp = 4, "numberOfEPsPerFP");
        rejected(|c| c.min_time_distance = 0, "minTimeDistance");
        rejected(
            |c| c.max_time_distance = c.min_time_distance - 1,
            "minTimeDistance",
        );
        assert_eq!(
            error_after(|c| c.max_time_distance = c.min_time_distance),
            None
        );
        rejected(|c| c.min_freq_distance = -1, "minFreqDistance");
        rejected(
            |c| c.max_freq_distance = c.min_freq_distance - 1,
            "minFreqDistance",
        );
        assert_eq!(
            error_after(|c| c.max_freq_distance = c.min_freq_distance),
            None
        );
        assert_eq!(error_after(|c| c.min_freq_distance = 0), None);
        rejected(|c| c.max_fingerprints = 0, "maxFingerprints");
        assert_eq!(error_after(|c| c.max_fingerprints = 1), None);
        rejected(|c| c.max_event_point_usages = 0, "maxEventPointUsages");
        rejected(
            |c| {
                c.max_event_point_usages = 10;
                c.max_fingerprints = i32::MAX as usize - 9;
            },
            "maxEventPointUsages",
        );
        assert_eq!(
            error_after(|c| {
                c.max_event_point_usages = 10;
                c.max_fingerprints = i32::MAX as usize - 10;
            }),
            None
        );
    }

    #[test]
    fn matcher_rejects_each_nonpositive_audio_rate_alone() {
        let mut c = Config::default_desktop();
        c.audio_sample_rate = 0;
        assert!(c.matcher_error().is_some());
        let mut c = Config::default_desktop();
        c.audio_step_size = 0;
        assert!(c.matcher_error().is_some());
    }

    #[test]
    fn matcher_accepts_a_print_interval_of_exactly_i32_max_blocks() {
        let mut c = Config::default_desktop();
        c.audio_sample_rate = i32::MAX;
        c.audio_step_size = 1;
        c.keep_matches_for = 0.0;
        c.print_result_every = 1.0;
        assert_eq!(c.matcher_error(), None);
        c.print_result_every = 2.0;
        assert!(c.matcher_error().is_some());
        c.audio_sample_rate = 1 << 30;
        assert!(c.matcher_error().is_some());
    }

    #[test]
    fn matcher_settings_are_bounded() {
        rejected(|c| c.max_results = 0, "maxResults");
        assert_eq!(error_after(|c| c.max_results = 1), None);
        rejected(|c| c.max_db_collisions = 0, "maxDBCollisions");
        rejected(|c| c.search_range = -1, "searchRange");
        assert_eq!(error_after(|c| c.search_range = 0), None);
        rejected(|c| c.min_pair_frame_runs = 6, "minPairFrameRuns");
        assert_eq!(error_after(|c| c.min_pair_frame_runs = 5), None);
        rejected(|c| c.min_match_count = 0, "minMatchCount");
        assert_eq!(error_after(|c| c.min_match_count = 1), None);
        rejected(|c| c.min_match_time_diff = -0.5, "minMatchTimeDiff");
        rejected(
            |c| c.min_match_time_diff = f32::INFINITY,
            "minMatchTimeDiff",
        );
        assert_eq!(error_after(|c| c.min_match_time_diff = 0.0), None);
        let setters: [(&str, Setter); 2] = [
            ("keepMatchesFor", |c, v| c.keep_matches_for = v),
            ("printResultEvery", |c, v| c.print_result_every = v),
        ];
        for (field, set) in setters {
            rejected(|c| set(c, -1.0), field);
            rejected(|c| set(c, f32::NAN), field);
            rejected(|c| set(c, 1e12), field);
            assert_eq!(error_after(|c| set(c, 0.0)), None);
            assert_eq!(error_after(|c| set(c, 10.0)), None);
        }
    }
}
