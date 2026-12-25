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

//! `olaf_gabor_run`: index, delete, cache or query one recording with the
//! Gabor pipeline, against an LMDB index.

use std::io::Write;

use super::{Frontend, GaborConfig, Source};
use crate::config::Config;
use crate::db::Db;
use crate::geometry::{Alignment, AlignmentResult, Geometry, Lookup, Point, INVARIANT};
use crate::log_peaks::LogPeaks;
use crate::meta::{identifier_id, Metadata};

/// What [`run`] does with the fingerprints (`OLAF_RUNNER_MODE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Add them to the index.
    Store,
    /// Remove them from the index.
    Delete,
    /// Match them against the index.
    Query,
    /// Write them to a cache file instead of the index.
    Cache,
}

/// Receives a match, the matched recording's path, and the seconds per hop
/// (`Olaf_Gabor_Callback`).
pub type Report<'a> = dyn FnMut(&AlignmentResult, &[u8], f64) + 'a;

/// Per-run measurements (`Olaf_Gabor_Stats`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Input duration in seconds.
    pub duration: f64,
    /// Process CPU seconds through fingerprint extraction.
    pub cpu: f64,
    /// Emitted fingerprints.
    pub fingerprints: usize,
}

/// Where [`run`] sends its output.
pub enum Settings<'a> {
    /// [`Mode::Store`], [`Mode::Delete`] or [`Mode::Query`] against an index.
    Index(Mode, &'a mut Db),
    /// [`Mode::Cache`]: fingerprints to `cache`, a summary to `meta`.
    Cache(&'a mut dyn Write, &'a mut dyn Write),
}

/// Process CPU time in seconds, as C's `clock()` measures it.
fn cpu_clock() -> f64 {
    crate::processor::cpu_clock()
}

/// Whether a match has fewer votes than `min_match_count` asks for.
fn below_minimum(count: u32, minimum: u32) -> bool {
    count < minimum
}

/// Whether a robust match scores under the preset's threshold; a score
/// equal to it passes, as in C.
fn below_threshold(score: f64, threshold: f64) -> bool {
    score < threshold
}

/// Whether a live match last seen `age` hops ago (of `step` seconds) is
/// past `keep_for` seconds; 0 keeps matches for good.
fn expired(age: i64, step: f64, keep_for: f32) -> bool {
    #[expect(clippy::cast_precision_loss, reason = "as in C")]
    let seconds = age as f64 * step;
    keep_for > 0.0 && seconds > f64::from(keep_for)
}

/// Best first: score, then count, then the lower identifier (scores are
/// never NaN).
fn better(x: &AlignmentResult, y: &AlignmentResult) -> bool {
    x.score
        .partial_cmp(&y.score)
        .unwrap_or(core::cmp::Ordering::Equal)
        .then(x.count.cmp(&y.count))
        .then(y.id.cmp(&x.id))
        .is_gt()
}

/// At most `cap` results between reports. Live, the previous report; for
/// files, the best verified window per recording.
struct Reports {
    window: Vec<AlignmentResult>,
    kept: Vec<AlignmentResult>,
}

impl Reports {
    fn remember(&mut self, cap: usize, x: AlignmentResult) {
        let v = &mut self.kept;
        if let Some(i) = v.iter().position(|r| r.id == x.id) {
            if !better(&x, &v[i]) {
                return;
            }
            v.remove(i);
        }
        if v.len() == cap && !better(&x, &v[cap - 1]) {
            return;
        }
        if v.len() == cap {
            v.pop();
        }
        let pos = v.iter().position(|r| better(&x, r)).unwrap_or(v.len());
        v.insert(pos, x);
    }

    /// Whether `current` continues a reported match. Predictions are compared
    /// at a common local time, as offsets alone drift with the slope.
    fn continuing(&self, current: &AlignmentResult, step: f64) -> bool {
        self.kept.iter().any(|prior| {
            if prior.id != current.id || prior.query_stop < current.query_start {
                return false;
            }
            if prior.query_stop == current.query_stop {
                return true;
            }
            let drift = prior.offset - current.offset
                + (prior.time_factor - current.time_factor) * f64::from(prior.query_stop);
            (drift * step).abs() <= 0.15
                && (prior.time_factor - current.time_factor).abs() <= 0.02
                && crate::gbr::m::log2(prior.pitch_factor / current.pitch_factor).abs()
                    <= 1.0 / 12.0
        })
    }
}

/// The index side of the pipeline (`struct Olaf_Gabor_Sink`).
struct Sink<'a> {
    mode: Mode,
    id: u32,
    db: Option<&'a mut Db>,
    cache: Option<&'a mut dyn Write>,
    alignment: Option<Alignment>,
    fingerprints: usize,
}

impl Sink<'_> {
    fn emit(&mut self, key: u64, frame: u32) -> bool {
        self.fingerprints += 1;
        if let (Some(a), Some(db)) = (self.alignment.as_mut(), self.db.as_deref_mut()) {
            return a.add(db, key, frame);
        }
        if let Some(cache) = self.cache.as_mut() {
            return writeln!(cache, "{key}, {frame}").is_ok();
        }
        let value = (u64::from(frame) << 32) | u64::from(self.id);
        if let Some(db) = self.db.as_deref_mut() {
            if self.mode == Mode::Delete {
                db.delete(&[key], &[value]);
            } else {
                db.store(&[key], &[value]);
            }
        }
        true
    }

    fn deliver(&mut self, r: &AlignmentResult, cb: &mut Report<'_>, step: f64) {
        let meta = self
            .db
            .as_deref_mut()
            .and_then(|db| db.find_meta_data(r.id))
            .unwrap_or_default();
        cb(r, &meta.path, step);
    }

    /// `report`: collect the current alignments; live streams deliver new
    /// matches now, files keep the best and deliver them at the end.
    #[expect(clippy::too_many_arguments, reason = "mirrors the C helper")]
    fn report(
        &mut self,
        g: &GaborConfig,
        c: &Config,
        cb: &mut Report<'_>,
        reports: &mut Reports,
        live: bool,
        frame: i64,
        last: bool,
    ) {
        let step = f64::from(c.audio_step_size) / f64::from(c.audio_sample_rate);
        let Some(alignment) = self.alignment.as_mut() else {
            return;
        };
        #[expect(clippy::cast_sign_loss, reason = "C converts the int to uint32_t")]
        let minimum = c.min_match_count as u32;
        let n = alignment.results_timed(&mut reports.window, step, minimum);
        let mut accepted = Vec::new();
        for i in 0..n {
            let r = reports.window[i];
            #[expect(clippy::cast_sign_loss, reason = "C converts the int to uint32_t")]
            if !g.candidates
                && (below_minimum(r.count, c.min_match_count as u32)
                    || (g.strategy == INVARIANT && below_threshold(r.score, g.threshold)))
            {
                continue;
            }
            if !live {
                reports.remember(c.max_results, r);
                continue;
            }
            // Silence yields no anchors to age the matcher's own state.
            if expired(frame - i64::from(r.query_stop), step, c.keep_matches_for) {
                continue;
            }
            if !reports.continuing(&r, step) {
                self.deliver(&r, cb, step);
            }
            accepted.push(r);
        }
        if live {
            reports.kept = accepted;
        } else if last {
            for r in core::mem::take(&mut reports.kept) {
                self.deliver(&r, cb, step);
            }
        }
    }
}

/// `olaf_gabor_run`: processes mono float PCM from `read`. `path` is the
/// file's name, or `None` for a live stream (stdin or a microphone), which
/// reports matches as they come instead of once at the end. `id` names the
/// recording in the index. A query needs `cb`.
///
/// Returns `None` on failure; abort any open write transaction then.
#[expect(clippy::too_many_lines, reason = "mirrors olaf_gabor_run")]
pub fn run(
    g: &GaborConfig,
    c: &Config,
    read: &mut Source<'_>,
    path: Option<&str>,
    id: &str,
    out: Settings<'_>,
    cb: Option<&mut Report<'_>>,
) -> Option<Stats> {
    // C first refuses a sample rate or hop of 0 or less; Frontend::new below
    // refuses them too, and nothing before it has an effect.
    let (mode, db, cache, meta) = match out {
        Settings::Index(Mode::Cache, _) => return None,
        Settings::Index(mode, db) => (mode, Some(db), None, None),
        Settings::Cache(cache, meta) => (Mode::Cache, None, Some(cache), Some(meta)),
    };
    let mut noop = |_: &AlignmentResult, _: &[u8], _: f64| {};
    let cb: &mut Report<'_> = match cb {
        Some(cb) => cb,
        None if mode == Mode::Query => return None,
        None => &mut noop,
    };
    let start = cpu_clock();
    let mut sink = Sink {
        mode,
        id: identifier_id(id.as_bytes()),
        db,
        cache,
        alignment: None,
        fingerprints: 0,
    };
    let mut front = Frontend::new(
        c.audio_sample_rate,
        c.audio_step_size,
        f64::from(g.bands),
        f64::from(g.low),
        f64::from(g.high),
        f64::from(g.reference),
        false,
    )?;
    if front.bin_count() > 512 {
        return None;
    }
    let mut peaks = LogPeaks::new(
        front.bin_count(),
        c.filter_size_frequency,
        c.filter_size_time,
        c.min_event_point_magnitude,
    )?;
    let mut reports = Reports {
        window: Vec::new(),
        kept: Vec::new(),
    };
    if mode == Mode::Query {
        let mut a = Alignment::new(g.strategy, g.bands, c.search_range)?;
        if g.lookup != Lookup::Broad && !a.set_lookup(g.lookup) {
            return None;
        }
        if c.max_results == 0 {
            return None;
        }
        reports.window = vec![AlignmentResult::default(); c.max_results];
        sink.alignment = Some(a);
    }
    let limit = if sink.alignment.is_some() {
        g.query_triplets
    } else {
        g.index_triplets
    };
    let mut geometry = if g.strategy == INVARIANT && limit != 0 {
        Geometry::invariant(g.bands, limit)
    } else {
        Geometry::new(g.strategy, g.bands)
    }?;
    if let Some(cache) = sink.cache.as_mut() {
        cache.write_all(b"fp_hash, t1\n").ok()?;
    }
    let emit = |sink: &mut Sink<'_>, key: u64, frame: u32| sink.emit(key, frame);
    let mut total: i64 = 0;
    let mut last: i64 = 0;
    let every = if c.print_result_every > 0.0 {
        f64::from(c.print_result_every)
    } else {
        3.0
    };
    let cadence = every * f64::from(c.audio_sample_rate);
    // The matcher's 3750-hop horizon, advanced by half to keep support
    // across adjacent windows.
    let mut next_window: i64 = 3750;
    let live = path.is_none();
    let mut samples = [0.0f32; 2048];
    loop {
        let n = read(&mut samples);
        let count = usize::try_from(n).ok().filter(|&n| n <= 2048)?;
        total += i64::from(n);
        if if count == 0 {
            !front.flush()
        } else {
            !front.feed(&samples[..count])
        } {
            return None;
        }
        while let Some(frame) = front.next() {
            let (index, time) = (frame.frame_index, frame.sample_time);
            let ok = peaks.feed(frame.power, index, &mut |t, b, p| {
                geometry.peak(t, b, p, &mut |k, f, _: &[Point]| emit(&mut sink, k, f))
            });
            if !ok {
                return None;
            }
            if sink.alignment.is_none() {
                continue;
            }
            #[expect(clippy::cast_precision_loss, reason = "as in C")]
            if live && (time - last) as f64 >= cadence {
                sink.report(g, c, cb, &mut reports, true, index, false);
                last = time;
            } else if !live && index >= next_window {
                sink.report(g, c, cb, &mut reports, false, index, false);
                next_window += 1875;
            }
        }
        if front.failed() {
            return None;
        }
        if count == 0 {
            break;
        }
    }
    let flushed = peaks.flush(&mut |t, b, p| {
        geometry.peak(t, b, p, &mut |k, f, _: &[Point]| emit(&mut sink, k, f))
    });
    if !flushed || !geometry.flush(&mut |k, f, _: &[Point]| emit(&mut sink, k, f)) {
        return None;
    }
    #[expect(clippy::cast_precision_loss, reason = "as in C")]
    let duration = total as f64 / f64::from(c.audio_sample_rate);
    let stats = Stats {
        duration,
        cpu: cpu_clock() - start,
        fingerprints: sink.fingerprints,
    };
    if sink.alignment.is_some() {
        sink.report(
            g,
            c,
            cb,
            &mut reports,
            live,
            total / i64::from(c.audio_step_size),
            true,
        );
    } else if let (Some(cache), Some(meta)) = (sink.cache.as_mut(), meta) {
        cache.flush().ok()?;
        write!(
            meta,
            "path={id}\nduration={}\nfingerprints={}\n",
            crate::cfmt::fx(duration, 6),
            stats.fingerprints
        )
        .ok()?;
        meta.flush().ok()?;
    } else if let Some(db) = sink.db.as_deref_mut() {
        if mode == Mode::Delete {
            db.delete_meta_data(sink.id);
        } else {
            #[expect(clippy::cast_possible_truncation, reason = "the C row stores a float")]
            let d = duration as f32;
            db.store_meta_data(
                sink.id,
                &Metadata::new(
                    d,
                    i64::try_from(stats.fingerprints).unwrap_or(i64::MAX),
                    id.as_bytes(),
                ),
            );
        }
    }
    Some(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    struct Rng(u32);

    impl Rng {
        fn below(&mut self, n: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 % n
        }

        fn result(&mut self) -> AlignmentResult {
            let id = 1 + self.below(6);
            let count = 1 + self.below(5);
            let score = [0.5, 0.6, 0.7][self.below(3) as usize];
            let query_start = self.below(100);
            let query_stop = query_start + self.below(100);
            let offset = f64::from(self.below(400)) - 200.0;
            let time_factor = [1.0, 1.01, 1.02, 1.03, 0.98][self.below(5) as usize];
            let pitch_factor =
                [1.0, 1.05, 1.059_463_094_359_295_3, 1.06, 0.95][self.below(5) as usize];
            AlignmentResult {
                id,
                count,
                query_start,
                query_stop,
                time_factor,
                pitch_factor,
                offset,
                score,
                ..AlignmentResult::default()
            }
        }
    }

    /// One case of `rust/bench/gabor/reports_cases.c`.
    fn case(c: u32) -> String {
        let mut rng = Rng(0x2545_f491 ^ c.wrapping_mul(2_654_435_761));
        let cap = 1 + rng.below(5) as usize;
        let mut reports = Reports {
            window: Vec::new(),
            kept: Vec::new(),
        };
        let mut out = format!("case {c} cap={cap}\n");
        for _ in 0..25 {
            let x = rng.result();
            let y = rng.result();
            let _ = write!(out, " better={}", u8::from(better(&x, &y)));
            reports.remember(cap, x);
            for r in &reports.kept {
                let _ = write!(out, " {}:{}", r.id, r.count);
            }
            out.push('\n');
        }
        out.push_str(" continuing");
        for _ in 0..40 {
            let current = rng.result();
            let step = if rng.below(2) == 0 { 0.008 } else { 0.016 };
            let _ = write!(out, " {}", u8::from(reports.continuing(&current, step)));
        }
        out.push('\n');
        out
    }

    fn fnv(data: &[u8]) -> u64 {
        data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn report_bookkeeping_matches_c() {
        crate::test_util::time_limited(|| {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../gabor-cases/reports.txt");
            let expected = std::fs::read_to_string(path).unwrap();
            let mut cases = 0;
            for (c, line) in expected.lines().enumerate() {
                let text = case(u32::try_from(c).unwrap());
                let (hash, header) = line.split_once(' ').unwrap();
                assert_eq!(text.lines().next().unwrap(), header);
                assert_eq!(
                    format!("{:016x}", fnv(text.as_bytes())),
                    hash,
                    "case {c}:\n{text}"
                );
                cases += 1;
            }
            assert_eq!(cases, 200);
        });
    }

    fn lcg(x: u64, i: u64) -> u64 {
        x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(i)
    }

    /// The process CPU clock counts this thread's work in seconds.
    #[test]
    fn cpu_clock_measures_work() {
        crate::test_util::time_limited(|| {
            let start = cpu_clock();
            let mut x = 0u64;
            while cpu_clock() - start < 0.05 {
                x = (0..10_000).fold(x, lcg);
            }
            let spent = cpu_clock() - start;
            assert!((0.05..1.0).contains(&spent), "{spent} {x}");
            // Microseconds, not just whole seconds: over 50 ms some reading
            // lies past the first millisecond of its second.
            let mut fine = false;
            let start = cpu_clock();
            while cpu_clock() - start < 0.05 {
                fine |= cpu_clock().fract() > 0.001;
            }
            assert!(fine);
            assert!(start > 0.0 && start < 1e6);
        });
    }

    #[test]
    fn matches_expire_after_keep_for() {
        crate::test_util::time_limited(|| {
            assert!(!expired(16, 0.125, 2.0));
            assert!(expired(17, 0.125, 2.0));
            assert!(!expired(1_000_000, 0.125, 0.0));
            assert!(below_minimum(3, 4) && !below_minimum(4, 4));
            assert!(below_threshold(0.49, 0.5) && !below_threshold(0.5, 0.5));
        });
    }

    #[test]
    fn run_checks_its_settings() {
        crate::test_util::time_limited(|| {
            let c = crate::config::Config::default_desktop();
            let dir = crate::test_util::temp_dir("runner-settings");
            let mut db = crate::db::Db::new(&dir, false);
            let mut silence = |_: &mut [f32]| 0;
            let mut cb = |_: &AlignmentResult, _: &[u8], _: f64| {};
            // A query needs somewhere to report.
            let g = GaborConfig::preset("gabor-triplet").unwrap();
            let q = Settings::Index(Mode::Query, &mut db);
            assert!(run(&g, &c, &mut silence, None, "q", q, None).is_none());
            // At most 512 bins: 96 bands per octave from 195 Hz to 7.9 kHz
            // are 512, from 194 Hz 513.
            let mut bins = |low: i32, db: &mut crate::db::Db| {
                let g = GaborConfig {
                    bands: 96,
                    low,
                    high: 7900,
                    ..GaborConfig::preset("gabor-triplet").unwrap()
                };
                let q = Settings::Index(Mode::Query, db);
                run(&g, &c, &mut |_: &mut [f32]| 0, None, "q", q, Some(&mut cb)).is_some()
            };
            assert!(bins(195, &mut db));
            assert!(!bins(194, &mut db));
            db.destroy();
        });
    }
}
