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

//! Matches query fingerprints against the index and reports aligned matches
//! (`olaf_fp_matcher.c`).

use alloc::{vec, vec::Vec};

use crate::cast::ToF32;
use crate::config::Config;
use crate::fp_extractor::{hash, Fingerprint};
use crate::hash_table::HashTable;
use crate::index::Index;

#[derive(Clone, Copy, Debug)]
struct MatchResult {
    reference_t1: i32,
    query_t1: i32,
    first_reference_t1: i32,
    last_reference_t1: i32,
    match_count: i32,
    frame_runs: u32,
    /// The recording (the low half of the table key). The table holds the
    /// whole key, so keeping only the id here saves RAM per candidate.
    id: u32,
}

/// Lookup radius for a key. Equal quantised gaps produce crowded triplet
/// ranges, so those search a narrower interval.
#[must_use]
pub fn radius(c: &Config, key: u64) -> i32 {
    if c.number_of_eps_per_fp != 3 {
        return c.search_range;
    }
    let first = (key >> 22) & 63;
    let second = (key >> 28) & 63;
    let radius = if first == second {
        c.search_range / 2
    } else {
        c.search_range
    };
    if radius > 1 && ((key >> 14) & 255) < 8 && first < 8 && second < 8 {
        return 1;
    }
    radius
}

/// Sorts results from the most to the fewest matches, as C's `qsort` with
/// `olaf_fp_sort_results_by_match_count` does. Ties stay in order with
/// glibc's stable merge sort; the browser module's libc is Zig's, whose
/// unstable sort orders them its own way.
fn sort_by_count(results: &mut [MatchResult]) {
    if cfg!(target_arch = "wasm32") {
        sort_by_count_zig(results);
    } else {
        results.sort_by_key(|m| core::cmp::Reverse(m.match_count));
    }
}

fn sort_by_count_zig(results: &mut [MatchResult]) {
    crate::zig_sort::sort(results, |a, b| a.match_count > b.match_count);
}

fn keep_best(best: &mut Vec<MatchResult>, max: usize, m: MatchResult) {
    if best.len() < max {
        best.push(m);
        return;
    }
    sort_by_count(best);
    if m.match_count > best[max - 1].match_count {
        best[max - 1] = m;
    }
}

/// One reported match, the arguments of `Olaf_FP_Matcher_Result_Callback`.
/// An empty result (no match) has a count of 0 and an empty path.
#[derive(Clone, Copy, Debug)]
pub struct Match<'p> {
    pub match_count: i32,
    pub query_start: f32,
    pub query_stop: f32,
    pub path: &'p [u8],
    pub match_identifier: u32,
    pub reference_start: f32,
    pub reference_stop: f32,
}

/// Accumulated votes for one query. Results go to `on_result`, as the C
/// matcher hands them to its callback.
pub struct Matcher<'a, F: FnMut(&Match<'_>)> {
    config: &'a Config,
    results: HashTable<MatchResult>,
    db_results: Vec<u64>,
    max_age: i32,
    print_interval: i32,
    last_print_at: i32,
    on_result: F,
    header: Option<alloc::vec::Vec<u8>>,
}

impl<'a, F: FnMut(&Match<'_>)> Matcher<'a, F> {
    /// A matcher with these settings that reports to `on_result`.
    pub fn new(config: &'a Config, on_result: F) -> Matcher<'a, F> {
        Matcher {
            config,
            results: HashTable::with_spread(if config.ext.lean_candidate_table {
                1
            } else {
                3
            }),
            db_results: vec![0; config.max_db_collisions],
            max_age: config.duration_blocks(config.keep_matches_for),
            print_interval: config.duration_blocks(config.print_result_every),
            last_print_at: 0,
            on_result,
            header: None,
        }
    }

    /// Text printed to standard output before every block of results
    /// (`olaf_fp_matcher_set_header`).
    pub fn set_header(&mut self, header: Option<&[u8]>) {
        self.header = header.map(<[u8]>::to_vec);
    }

    /// Prints the header, if there is one (`olaf_fp_matcher_print_header`).
    pub fn print_header(&self) {
        #[cfg(feature = "std")]
        if let Some(h) = &self.header {
            crate::out::write_bytes(h);
        }
    }

    fn tally(&mut self, query_t1: i32, reference_t1: i32, id: u32, allow_new: bool) {
        let time_diff = query_t1.wrapping_sub(reference_t1) >> 2;
        let key = (u64::from(time_diff.cast_unsigned()) << 32).wrapping_add(u64::from(id));
        if let Some(m) = self.results.get_mut(key) {
            if m.frame_runs < 5 && m.query_t1 != query_t1 {
                m.frame_runs += 1;
            }
            m.reference_t1 = reference_t1;
            m.query_t1 = query_t1;
            m.match_count += 1;
            m.first_reference_t1 = m.first_reference_t1.min(reference_t1);
            m.last_reference_t1 = m.last_reference_t1.max(reference_t1);
        } else if allow_new {
            self.results.insert_new(
                key,
                MatchResult {
                    reference_t1,
                    query_t1,
                    first_reference_t1: reference_t1,
                    last_reference_t1: reference_t1,
                    match_count: 1,
                    frame_runs: 1,
                    id,
                },
            );
        }
    }

    fn match_single<I: Index + ?Sized>(&mut self, db: &mut I, query_t1: u32, key: u64) {
        let range = radius(self.config, key);
        let lo = key.wrapping_sub(i64::from(range).cast_unsigned());
        let hi = key.wrapping_add(i64::from(range).cast_unsigned());
        let mut results = core::mem::take(&mut self.db_results);
        let n = db.find(lo, hi, &mut results);
        let max = self.config.max_db_collisions;
        if self.config.verbose {
            crate::ceprintln!("Matched fp hash {key} with database at q t1 {query_t1}, search range {range}.\n\tNumber of results: {n} \n\tMax num results: {max} ");
        }
        if n >= max {
            crate::ceprintln!("Expected less results for fp hash {key}, Number of results: {n}, search range {range}, max: {max} ");
        }
        let allow_new = self.config.number_of_eps_per_fp != 3 || n <= 1024;
        for &value in results.iter().take(n.min(max)) {
            let reference_t1 = (value >> 32) as u32;
            let id = (value & 0xFFFF_FFFF) as u32;
            if self.config.verbose {
                let delta = query_t1.cast_signed() - reference_t1.cast_signed();
                crate::ceprintln!(
                    "\taudio id: {id}\n\tref t1: {reference_t1} \n\tdelta qt1-ft1: {delta} "
                );
            }
            self.tally(
                query_t1.cast_signed(),
                reference_t1.cast_signed(),
                id,
                allow_new,
            );
        }
        self.db_results = results;
    }

    /// Matches one fingerprint key with anchor hop `query_t1`
    /// (`olaf_fp_matcher_match_single_fingerprint`), without printing or
    /// ageing results.
    pub fn match_single_fingerprint<I: Index + ?Sized>(
        &mut self,
        db: &mut I,
        query_t1: u32,
        key: u64,
    ) {
        self.match_single(db, query_t1, key);
    }

    /// Matches one batch of fingerprints, printing interim results and
    /// forgetting old matches when the settings ask for it.
    pub fn match_fingerprints<I: Index + ?Sized>(
        &mut self,
        db: &mut I,
        fingerprints: &[Fingerprint],
    ) {
        for f in fingerprints {
            self.match_single(db, f.time_index1.cast_unsigned(), hash(f));
        }
        let Some(last) = fingerprints.last() else {
            return;
        };
        let now = last.time_index3;
        if self.config.print_result_every != 0.0 && now - self.last_print_at > self.print_interval {
            self.print_header();
            self.print_results(db);
            self.last_print_at = now;
        }
        if self.config.keep_matches_for != 0.0 {
            let max_age = self.max_age;
            self.results.remove_where(|m| now - m.query_t1 > max_age);
        }
    }

    /// `m` with the votes of the offsets one bin before and after it, for
    /// the same recording ([`crate::config::Extensions`]).
    fn with_neighbours(&self, key: u64, m: &MatchResult) -> MatchResult {
        let bin = (key >> 32) as u32;
        let id = key & 0xFFFF_FFFF;
        let mut merged = *m;
        for next in [bin.wrapping_sub(1), bin.wrapping_add(1)] {
            if let Some(n) = self.results.get((u64::from(next) << 32) + id) {
                merged.match_count += n.match_count;
                merged.frame_runs = merged.frame_runs.max(n.frame_runs);
            }
        }
        merged
    }

    /// Reports the best matches, or one empty result.
    pub fn print_results<I: Index + ?Sized>(&mut self, db: &mut I) {
        let c = self.config;
        let required_runs = if c.number_of_eps_per_fp == 3 {
            3.min(c.min_match_count)
        } else {
            i32::from(c.min_pair_frame_runs)
        };
        let max = c.max_results;
        let mut best: Vec<MatchResult> = Vec::with_capacity(max);
        for (key, m) in self.results.iter() {
            let m = &if c.ext.merge_adjacent_offsets {
                self.with_neighbours(key, m)
            } else {
                *m
            };
            if m.frame_runs < required_runs.cast_unsigned() || m.match_count < c.min_match_count {
                continue;
            }
            keep_best(&mut best, max, *m);
        }
        if !best.is_empty() {
            sort_by_count(&mut best);
        }
        let seconds_per_block = c.audio_step_size.to_f32() / c.audio_sample_rate.to_f32();
        for m in &best {
            let time_delta = seconds_per_block * (m.query_t1 - m.reference_t1).to_f32();
            let reference_start = m.first_reference_t1.to_f32() * seconds_per_block;
            let reference_stop = m.last_reference_t1.to_f32() * seconds_per_block;
            if reference_stop - reference_start >= c.min_match_time_diff {
                let query_start = m.first_reference_t1.to_f32() * seconds_per_block + time_delta;
                let query_stop = m.last_reference_t1.to_f32() * seconds_per_block + time_delta;
                let id = m.id;
                let path = db
                    .find_meta_data(id)
                    .map(|row| row.path)
                    .unwrap_or_default();
                (self.on_result)(&Match {
                    match_count: m.match_count,
                    query_start,
                    query_stop,
                    path: &path,
                    match_identifier: id,
                    reference_start,
                    reference_stop,
                });
            }
        }
        if best.is_empty() {
            (self.on_result)(&Match {
                match_count: 0,
                query_start: 0.0,
                query_stop: 0.0,
                path: b"",
                match_identifier: 0,
                reference_start: 0.0,
                reference_stop: 0.0,
            });
        }
    }
}

/// Prints one CSV result line (`olaf_fp_matcher_callback_print_result`).
#[cfg(feature = "std")]
pub fn print_result(m: &Match<'_>) {
    use crate::cfmt::fx;
    crate::cprint!(
        "{}, {}, {}, ",
        m.match_count,
        fx(m.query_start, 2),
        fx(m.query_stop, 2)
    );
    crate::out::write_bytes(m.path);
    crate::cprint!(
        ", {}, {}, {}\n",
        m.match_identifier,
        fx(m.reference_start, 2),
        fx(m.reference_stop, 2)
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::Metadata;

    fn result(match_count: i32, id: u32) -> MatchResult {
        MatchResult {
            reference_t1: 0,
            query_t1: 0,
            first_reference_t1: 0,
            last_reference_t1: 0,
            match_count,
            frame_runs: 5,
            id,
        }
    }

    fn kept_ids(best: &[MatchResult]) -> alloc::vec::Vec<u32> {
        let mut ids: alloc::vec::Vec<u32> = best.iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn keep_best_never_holds_more_than_max() {
        let mut best = alloc::vec::Vec::new();
        for (id, count) in [(0, 5), (1, 3), (2, 1)] {
            keep_best(&mut best, 2, result(count, id));
        }
        assert_eq!(kept_ids(&best), [0, 1]);
    }

    #[test]
    fn keep_best_replaces_the_weakest_only_with_a_stronger_result() {
        let mut best = alloc::vec::Vec::new();
        keep_best(&mut best, 2, result(3, 1));
        keep_best(&mut best, 2, result(5, 0));
        keep_best(&mut best, 2, result(3, 2));
        assert_eq!(kept_ids(&best), [0, 1]);
        keep_best(&mut best, 2, result(4, 3));
        assert_eq!(kept_ids(&best), [0, 3]);
        keep_best(&mut best, 2, result(1, 4));
        assert_eq!(kept_ids(&best), [0, 3]);
    }

    #[test]
    fn zig_order_sorts_by_count_and_orders_ties_like_zig() {
        let counts = [4, 9, 4, 7, 9, 4, 12, 7];
        let keys = |r: &[MatchResult]| r.iter().map(|m| m.id).collect::<alloc::vec::Vec<_>>();
        // Up to 24 results Zig's sort is an insertion sort, so ties keep
        // their order.
        let mut few: alloc::vec::Vec<MatchResult> =
            counts.iter().zip(0..).map(|(&c, k)| result(c, k)).collect();
        sort_by_count_zig(&mut few);
        assert_eq!(keys(&few), [6, 1, 4, 3, 7, 0, 2, 5]);
        // More than 24: pattern-defeating quicksort, ties in an order of its
        // own (recorded from Zig 0.17.1).
        let mut many: alloc::vec::Vec<MatchResult> = (0..40u32)
            .map(|k| result((k * 7 % 5).cast_signed(), k))
            .collect();
        sort_by_count_zig(&mut many);
        assert!(many
            .windows(2)
            .all(|w| w[0].match_count >= w[1].match_count));
        assert_eq!(keys(&many[..8]), [32, 2, 27, 7, 22, 12, 17, 37]);
    }

    /// One hit: id 7 at reference hop 10.
    struct OneHit;

    impl Index for OneHit {
        fn find(&mut self, _start: u64, _stop: u64, results: &mut [u64]) -> usize {
            results[0] = (10 << 32) | 7;
            1
        }
        fn find_meta_data(&mut self, _id: u32) -> Option<Metadata> {
            None
        }
    }

    #[test]
    fn lean_candidate_table_when_asked() {
        let mut config = Config::esp_32();
        let spread = |c: &Config| Matcher::new(c, |_: &Match<'_>| {}).results.spread();
        assert_eq!(spread(&config), 3);
        config.ext.lean_candidate_table = true;
        assert_eq!(spread(&config), 1);
        assert!(Config::esp_32_library().ext.lean_candidate_table);
    }

    /// (id, count) of every reported match, with votes split over offset
    /// bins, with and without merging adjacent bins.
    fn reported(merge: bool) -> alloc::vec::Vec<(u32, i32)> {
        let mut config = Config::esp_32_library();
        config.ext.merge_adjacent_offsets = merge;
        let mut out = alloc::vec::Vec::new();
        let mut matcher = Matcher::new(&config, |m: &Match<'_>| {
            out.push((m.match_identifier, m.match_count));
        });
        // Recording 9: offset 8 (bin 2) four times, offset 12 (bin 3) three.
        for q in [10, 40, 80, 120] {
            matcher.tally(q, q - 8, 9, true);
        }
        for q in [200, 230, 270] {
            matcher.tally(q, q - 12, 9, true);
        }
        // Recording 5: bins 2 and 4, not adjacent.
        for q in [10, 40, 80, 120] {
            matcher.tally(q, q - 8, 5, true);
        }
        for q in [200, 230, 270] {
            matcher.tally(q, q - 16, 5, true);
        }
        // Recording 6: offsets -4 (bin -1) and 0 (bin 0), across the wrap.
        for q in [300, 340, 380] {
            matcher.tally(q, q + 4, 6, true);
        }
        for q in [400, 470] {
            matcher.tally(q, q, 6, true);
        }
        matcher.print_results(&mut OneHit);
        drop(matcher);
        out.sort_unstable();
        out
    }

    #[test]
    fn adjacent_offsets_vote_together_when_asked() {
        crate::test_util::time_limited(|| {
            assert_eq!(reported(false), [(0, 0)]);
            assert_eq!(reported(true), [(6, 5), (6, 5), (9, 7), (9, 7)]);
        });
    }

    #[cfg(feature = "std")]
    fn ignore(_: &Match<'_>) {}

    #[cfg(feature = "std")]
    #[test]
    fn verbose_matching_prints_the_time_difference() {
        crate::test_util::time_limited(|| {
            let mut config = Config::esp_32();
            config.verbose = true;
            let ((), captured) = crate::out::capture(|| {
                let mut matcher = Matcher::new(&config, ignore);
                matcher.match_single(&mut OneHit, 25, 1000);
                // The inspector's entry point matches the same way.
                matcher.match_single_fingerprint(&mut OneHit, 31, 1000);
            });
            assert!(
                captured
                    .stderr
                    .contains("\taudio id: 7\n\tref t1: 10 \n\tdelta qt1-ft1: 15 \n")
                    && captured.stderr.contains("\tdelta qt1-ft1: 21 \n"),
                "{}",
                captured.stderr
            );
        });
    }
}
