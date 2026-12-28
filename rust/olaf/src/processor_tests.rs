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

//! Tests of [`run`], the stream processor the desktop CLI drives: every
//! mode on samples from a callback, with headers, summaries and cache files.

use super::*;
use crate::db::Db;
use crate::test_util::{temp_dir, time_limited, time_limited_to};

/// Ten seconds of tones that change every quarter second.
fn audio() -> Vec<f32> {
    tones(10, 4)
}

/// `seconds` of three tones that change `changes` times a second.
#[allow(clippy::cast_precision_loss, reason = "sample indexes stay below 2^24")]
fn tones(seconds: usize, changes: usize) -> Vec<f32> {
    let rate = 16_000usize;
    let mut state = 12_345u32;
    let mut out = Vec::with_capacity(rate * seconds);
    let mut freqs = [0f32; 3];
    for i in 0..rate * seconds {
        if i % (rate / changes) == 0 {
            for f in &mut freqs {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *f = 200.0 + f32::from(u16::try_from(state >> 16).unwrap()) % 3000.0;
            }
        }
        let t = i as f32 / rate as f32;
        out.push(
            freqs
                .iter()
                .map(|f| (2.0 * core::f32::consts::PI * f * t).sin())
                .sum::<f32>()
                / 3.0,
        );
    }
    out
}

/// A reader that hands out `samples` in hops, or fails after `fail_after`.
fn pcm(samples: Vec<f32>, fail_after: Option<usize>) -> Reader {
    let mut at = 0;
    let mut calls = 0;
    Reader::from_pcm(
        128,
        Box::new(move |out: &mut [f32]| {
            calls += 1;
            if fail_after.is_some_and(|n| calls > n) {
                return -1;
            }
            let n = out.len().min(samples.len() - at);
            out[..n].copy_from_slice(&samples[at..at + n]);
            at += n;
            i32::try_from(n).unwrap()
        }),
    )
}

fn config(dir: &str) -> Config {
    Config {
        db_folder: format!("{dir}/"),
        ..Config::default_desktop()
    }
}

fn run_mode(dir: &str, mode: Mode, opts: RunOptions<'_>) -> Option<Summary> {
    let mut runner: Runner<Db> = Runner::new(mode, config(dir)).unwrap();
    let summary = run(&mut runner, pcm(audio(), None), b"tones", opts);
    if summary.is_some() {
        runner.destroy();
    } else {
        runner.abort();
    }
    summary
}

#[test]
#[allow(clippy::float_cmp, reason = "exact expected values")]
fn cache_mode_writes_what_print_mode_prints() {
    time_limited(|| {
        let dir = temp_dir("run-cache");
        let (mut fps, mut meta) = (Vec::new(), Vec::new());
        let (summary, out) = crate::out::capture(|| {
            run_mode(
                &dir,
                Mode::Cache,
                RunOptions {
                    cache: Some((&mut fps, &mut meta)),
                    ..RunOptions::default()
                },
            )
        });
        let summary = summary.unwrap();
        assert!(summary.fingerprints > 100);
        assert_eq!(summary.audio_duration, 10.0);
        assert!(out.stdout.is_empty());
        assert!(
            out.stderr
                .starts_with(&format!("Cached {} fp's from 10.0s", summary.fingerprints)),
            "{}",
            out.stderr
        );
        assert_eq!(
            String::from_utf8(meta).unwrap(),
            format!(
                "path=tones\nduration=10.000\nfingerprints={}\n",
                summary.fingerprints
            )
        );

        let (printed, out) = crate::out::capture(|| {
            run_mode(
                &dir,
                Mode::Print,
                RunOptions {
                    suppress_summary: true,
                    ..RunOptions::default()
                },
            )
        });
        assert_eq!(printed.unwrap().fingerprints, summary.fingerprints);
        assert!(out.stderr.is_empty());
        assert_eq!(out.stdout, fps);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).lines().count(),
            summary.fingerprints + 1
        );
    });
}

#[test]
fn store_query_and_delete() {
    time_limited(|| {
        let dir = temp_dir("run-store");
        let (stored, out) =
            crate::out::capture(|| run_mode(&dir, Mode::Store, RunOptions::default()));
        let stored = stored.unwrap();
        assert!(
            out.stderr
                .starts_with(&format!("Stored {} fp's", stored.fingerprints)),
            "{}",
            out.stderr
        );
        let mut db = Db::new(&format!("{dir}/"), true);
        let row = db
            .find_meta_data(crate::meta::identifier_id(b"tones"))
            .unwrap();
        assert_eq!(
            (row.duration, row.fingerprints, row.path.as_slice()),
            (
                10.0,
                i64::try_from(stored.fingerprints).unwrap(),
                &b"tones"[..]
            )
        );
        db.destroy();

        let mut results = Vec::new();
        let mut on_result =
            |m: &crate::matcher::Match<'_>| results.push((m.match_count, m.match_identifier));
        let (queried, out) = crate::out::capture(|| {
            run_mode(
                &dir,
                Mode::Query,
                RunOptions {
                    header: Some(b"HEADER\n"),
                    suppress_summary: true,
                    on_result: Some(&mut on_result),
                    cache: None,
                },
            )
        });
        // Queries keep more triplets per anchor than stores (4, not 2).
        assert!(queried.unwrap().fingerprints > stored.fingerprints);
        assert_eq!(out.stdout, b"HEADER\n");
        assert!(out.stderr.is_empty());
        assert!(
            results
                .iter()
                .any(|&(count, id)| count > 50 && id == crate::meta::identifier_id(b"tones")),
            "{results:?}"
        );

        // Without a callback, results are printed as olaf_c prints them.
        let (_, out) = crate::out::capture(|| run_mode(&dir, Mode::Query, RunOptions::default()));
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains(", tones, "), "{text}");
        assert!(out.stderr.starts_with("Matched "));

        let (deleted, _) =
            crate::out::capture(|| run_mode(&dir, Mode::Delete, RunOptions::default()));
        assert_eq!(deleted.unwrap().fingerprints, stored.fingerprints);
        let mut db = Db::new(&format!("{dir}/"), true);
        assert!(!db.has_meta_data(crate::meta::identifier_id(b"tones")));
        assert_eq!(db.storage().unwrap().entries, 0);
        db.destroy();
    });
}

/// A recording with more fingerprints than a writer buffers is stored, and
/// deleted, a block at a time.
#[test]
fn long_recordings_are_written_in_blocks() {
    // Two passes over 160 s of audio take several seconds in a debug build.
    time_limited_to(90, || {
        let dir = temp_dir("run-long");
        let once = |mode| {
            let mut runner: Runner<Db> = Runner::new(mode, config(&dir)).unwrap();
            let (summary, _) = crate::out::capture(|| {
                run(
                    &mut runner,
                    pcm(tones(160, 4), None),
                    b"long",
                    RunOptions::default(),
                )
            });
            runner.destroy();
            summary.unwrap()
        };
        let stored = once(Mode::Store);
        assert!(stored.fingerprints > 4096, "{}", stored.fingerprints);
        let mut db = Db::new(&format!("{dir}/"), true);
        // Repeated (hash, position) pairs are kept once.
        assert!(db.storage().unwrap().entries > 4096);
        db.destroy();
        once(Mode::Delete);
        let mut db = Db::new(&format!("{dir}/"), true);
        assert_eq!(db.storage().unwrap().entries, 0);
        db.destroy();
    });
}

#[test]
fn a_failed_read_aborts() {
    time_limited(|| {
        let dir = temp_dir("run-fail");
        let mut runner: Runner<Db> = Runner::new(Mode::Store, config(&dir)).unwrap();
        let (summary, _) = crate::out::capture(|| {
            run(
                &mut runner,
                pcm(audio(), Some(20)),
                b"tones",
                RunOptions::default(),
            )
        });
        assert!(summary.is_none());
        runner.abort();
        let mut db = Db::new(&format!("{dir}/"), true);
        assert_eq!(db.storage().unwrap().entries, 0);
        db.destroy();
    });
}

#[test]
#[allow(clippy::float_cmp, reason = "exact expected values")]
fn durations_and_rows() {
    assert_eq!(seconds(24_000, 16_000), 1.5);
    let row = recording(2.5, 7, b"p");
    assert_eq!(
        (row.duration, row.fingerprints, row.path.as_slice()),
        (2.5, 7, &b"p"[..])
    );
}

/// With `verbose`, opening a runner says whether and how it opens the index.
#[test]
fn verbose_runners_say_how_they_open_the_index() {
    time_limited(|| {
        let dir = temp_dir("run-verbose");
        let verbose = Config {
            verbose: true,
            ..config(&dir)
        };
        let open = |mode| {
            let (runner, out) =
                crate::out::capture(|| Runner::<Db>::new(mode, verbose.clone()).unwrap());
            runner.destroy();
            out.stderr
        };
        assert_eq!(open(Mode::Print), "No DB needed in PRINT or CACHE mode\n");
        assert_eq!(open(Mode::Cache), "No DB needed in PRINT or CACHE mode\n");
        assert_eq!(
            open(Mode::Store),
            format!("Open DB at in readonly mode 0 folder '{dir}/'\n")
        );
        assert_eq!(
            open(Mode::Query),
            format!("Open DB at in readonly mode 1 folder '{dir}/'\n")
        );
        let (runner, out) =
            crate::out::capture(|| Runner::<Db>::new(Mode::Query, config(&dir)).unwrap());
        runner.destroy();
        assert_eq!(out.stderr, "");
    });
}

#[test]
fn extraction_skips_empty_batches() {
    time_limited(|| {
        let cfg = Config::default_desktop();
        let mut extraction = Extraction::new(&cfg, pcm(audio(), None), false).unwrap();
        let mut batches = 0;
        let totals = extraction
            .run(|fps| {
                assert!(!fps.is_empty());
                batches += 1;
            })
            .unwrap();
        assert!(batches > 0 && totals.fingerprints > 0);
    });
}

#[test]
fn extract_for_store_stores_audio_and_measures_elapsed_cpu() {
    time_limited(|| {
        let dir = temp_dir("extract-store");
        let raw = format!("{dir}/clip.raw");
        let bytes: Vec<u8> = tones(2, 4).into_iter().flat_map(f32::to_le_bytes).collect();
        std::fs::write(&raw, bytes).unwrap();
        let cfg = config(&dir);
        let extracted = extract_for_store(&cfg, &raw, b"clip").unwrap().unwrap();
        assert!(extracted.fingerprints > 0);
        assert!(extracted.extract_cpu_time >= 0.0 && extracted.extract_cpu_time < 1.0);
        let mut runner: Runner<Db> = Runner::new(Mode::Store, cfg).unwrap();
        let ((), out) = crate::out::capture(|| extracted.store(&mut runner));
        runner.destroy();
        assert!(out.stderr.starts_with("Stored "), "{}", out.stderr);
        let mut db = Db::new(&format!("{dir}/"), true);
        assert!(db.has_meta_data(identifier_id(b"clip")));
        db.destroy();
    });
}
