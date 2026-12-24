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

//! Port of upstream `support/test/olaf_geometry_tests.c`, with the same
//! brute-force range oracle in place of LMDB.

#![allow(
    clippy::float_cmp,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    clippy::fn_params_excessive_bools,
    clippy::decimal_bitwise_operands,
    reason = "test values mirror the C test"
)]

use super::*;
use crate::test_util::time_limited;

/// `struct Olaf_DB` of the C test: unsorted rows and a failure switch.
#[derive(Default)]
struct Oracle {
    rows: Vec<DbHit>,
    fail: bool,
}

impl RangeIndex for Oracle {
    fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize> {
        if self.fail {
            return None;
        }
        assert!(lo <= hi);
        let mut n = 0;
        for item in self.rows.iter().filter(|h| h.key >= lo && h.key <= hi) {
            if n == out.len() {
                return Some(n + 1);
            }
            out[n] = *item;
            n += 1;
        }
        Some(n)
    }
}

impl Oracle {
    /// `index_key`: store a key for recording 42.
    fn index(&mut self, key: u64, time: u32) {
        assert!(self.rows.len() < 4096);
        self.rows.push(DbHit {
            key,
            value: u64::from(time) << 32 | 42,
        });
    }

    fn push(&mut self, key: u64, time: u64, id: u32) {
        self.rows.push(DbHit {
            key,
            value: time << 32 | u64::from(id),
        });
    }
}

fn encode(a: i32, b: i32, c: i32, middle: i32, span: i32) -> u64 {
    Triplet {
        a,
        b,
        c,
        middle,
        span,
    }
    .encode()
    .unwrap()
}

fn best(a: &mut Alignment) -> Option<AlignmentResult> {
    let mut out = [AlignmentResult::default()];
    (a.results(&mut out) == 1).then_some(out[0])
}

#[test]
fn packing() {
    time_limited(|| {
        let k = encode(30, 42, 35, 15, 40);
        assert_eq!(k >> 19, encode(33, 45, 38, 12, 32) >> 19);
        assert_eq!(k, (517 << 37) | (1043 << 26) | (24 << 19) | (30 << 10) | 40);
        let out = Triplet::decode(k).unwrap();
        assert_eq!(
            (out.a, out.b, out.c, out.middle, out.span),
            (30, 42, 35, 15, 40)
        );
        assert!(Triplet::decode(k | 1 << 47).is_none());
        assert!(Triplet::decode(k ^ 1 << 26).is_none());
        assert!(Triplet::decode(0).is_none());
        for bad in [(0, 1, 2, 2, 2), (0, 1, 2, 1, 1024), (0, 1, 512, 1, 2)] {
            let t = Triplet {
                a: bad.0,
                b: bad.1,
                c: bad.2,
                middle: bad.3,
                span: bad.4,
            };
            assert!(t.encode().is_none(), "{t:?}");
        }
        for span in 2..1024 {
            for m in 1..span {
                let out = Triplet::decode(encode(0, 511, 0, m, span)).unwrap();
                assert!((out.middle - m).abs() <= 8 && out.span == span);
            }
        }
    });
}

/// Feeds peaks and stores every emitted key with its anchor hop.
fn store(g: &mut Geometry, db: &mut Oracle, peaks: &[(i64, i32, f32)]) {
    let mut emit = |key: u64, time: u32, _: &[Point]| {
        db.index(key, time);
        true
    };
    for &(t, b, p) in peaks {
        assert!(g.peak(t, b, p, &mut emit));
    }
    assert!(g.flush(&mut emit));
}

#[test]
fn extraction() {
    time_limited(|| {
        for strategy in PAIR..=INVARIANT {
            let mut db = Oracle::default();
            let mut g = Geometry::new(strategy, 24).unwrap();
            let mut peaks = Vec::new();
            for i in 0..10 {
                peaks.push((i * 100, 30, 1.0));
                peaks.push((i * 100, 30, 1.0));
                peaks.push((i * 100 + 15, 42, 2.0));
                peaks.extend((strategy != PAIR).then_some((i * 100 + 30, 35, 3.0)));
            }
            store(&mut g, &mut db, &peaks);
            assert_eq!(db.rows.len(), 10, "strategy {strategy}");
            assert!(!g.peak(1000, 30, 1.0, &mut |_, _, _| true));
            if strategy == PAIR {
                assert_eq!(db.rows[0].key, (30 << 20) | (524 << 10) | 15);
            }
            if strategy == INVARIANT {
                assert_eq!(db.rows[0].key, encode(30, 42, 35, 15, 30));
            }
            let key = db.rows[0].key;
            let mut a = Alignment::new(strategy, 24, 5).unwrap();
            for i in 0..10 {
                assert!(a.add(&mut db, key, 20 + i * 100));
            }
            let r = best(&mut a).unwrap();
            assert_eq!((r.id, r.count, r.offset), (42, 10, -20.0), "{strategy}");
            assert!(a.add(&mut db, key, 6000));
            assert_eq!(best(&mut a).unwrap().count, 1);
        }
    });
}

#[test]
fn query_fanout() {
    time_limited(|| {
        assert!(Geometry::invariant(36, 0).is_none());
        assert!(Geometry::invariant(36, 11).is_none());
        let mut ranked = Vec::new();
        for k in (0..=10).rev() {
            let mut db = Oracle::default();
            let mut g = if k > 0 {
                Geometry::invariant(36, k).unwrap()
            } else {
                Geometry::new(INVARIANT, 36).unwrap()
            };
            let peaks: Vec<_> = (0..10).map(|i| (i * 5, i as i32, 1.0 + i as f32)).collect();
            store(&mut g, &mut db, &peaks);
            let first = db.rows.iter().take_while(|r| r.value >> 32 == 0);
            let first: Vec<u64> = first.map(|r| r.key).collect();
            assert_eq!(first.len(), if k > 0 { k as usize } else { 5 });
            if k == 10 {
                ranked.clone_from(&first);
            }
            assert_eq!(first, ranked[..first.len()], "fanout {k}");
        }
    });
}

fn alignment(scale: u32, shift: i32) {
    let mut db = Oracle::default();
    let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
    for i in 0..20 {
        let t = 500 + i * 100;
        let reference = encode(30, 42, 35, 2 * scale as i32, 4 * scale as i32);
        db.index(reference, t * scale / 10 - 150);
        db.push(reference, u64::from(500 + i * 150), 15);
    }
    for i in 0..20 {
        let q = encode(30 + shift, 42 + shift, 35 + shift + (i % 2), 20, 40);
        for _ in 0..3 {
            assert!(a.add(&mut db, q, 500 + i as u32 * 100));
        }
    }
    let mut out = [AlignmentResult::default(); 2];
    assert_eq!(a.results(&mut out), 2);
    assert_eq!((out[0].count, out[0].id, out[1].id), (20, 42, 15));
    assert!((out[0].time_factor - f64::from(scale) / 10.0).abs() < 1e-6);
    assert!((out[0].offset + 150.0).abs() < 1e-6);
    assert!((24.0 * out[0].pitch_factor.log2() - f64::from(shift)).abs() < 0.5);
    assert!(out[0].score > 0.5);
    assert!(a.stats().scans <= 60 * 15);
}

#[test]
fn alignment_fits_scale_and_shift() {
    time_limited(|| {
        alignment(9, -4);
        alignment(11, 3);
        alignment(10, 3);
        alignment(11, 0);
    });
}

/// More than 65,536 plausible hits. Only the first anchors support the
/// target. A FIFO alone loses every one of them before the final query.
#[test]
fn pressure() {
    time_limited(|| {
        let mut db = Oracle::default();
        let k = encode(30, 42, 35, 20, 40);
        let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
        for i in 0..150u32 {
            db.rows.clear();
            if i < 15 {
                db.index(k, 100 + i * 10);
            }
            for j in 0..512 {
                db.push(k, u64::from(i) * 10, 1000 + i * 512 + j);
            }
            assert!(a.add(&mut db, k, i * 10));
        }
        assert!(a.stats().dropped_hits > 0);
        let r = best(&mut a).unwrap();
        assert_eq!((r.id, r.count, r.offset), (42, 15, 100.0));
    });
}

#[test]
fn anchor_window() {
    time_limited(|| {
        for band in [0, 511] {
            let mut db = Oracle::default();
            let other = if band == 0 { 511 } else { 0 };
            let near = if band == 0 { 5 } else { 506 };
            for i in 0..1025 {
                db.index(encode(other, other, other, 20, 40), i);
            }
            db.index(encode(near, near, near, 20, 40), 37);
            let query = encode(band, band, band, 20, 40);
            let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
            assert!(a.set_lookup(Lookup::AnchorWindow));
            assert!(a.add(&mut db, query, 0));
            assert!(!a.set_lookup(Lookup::AnchorWindow));
            let stats = a.stats();
            assert_eq!(
                (stats.hits, stats.suppressed_ranges, stats.scans),
                (1, 0, 35),
                "band {band}"
            );
            assert_eq!(best(&mut a).unwrap().offset, 37.0);
        }
    });
}

#[test]
fn exact_geometry() {
    time_limited(|| {
        let mut db = Oracle::default();
        db.index(encode(30, 42, 35, 22, 44), 60);
        db.index(encode(30, 42, 36, 22, 44), 61);
        db.index(encode(30, 42, 35, 23, 44), 62);
        let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
        assert!(a.set_lookup(Lookup::ExactGeometry));
        assert!(a.add(&mut db, encode(33, 45, 38, 20, 40), 0));
        let stats = a.stats();
        assert_eq!((stats.scans, stats.hits), (1, 1));
        assert!(!a.set_lookup(Lookup::ExactGeometry));

        db.index(encode(30, 42, 35, 21, 44), 63);
        db.index(encode(30, 42, 35, 24, 44), 64);
        db.index(encode(27, 39, 32, 22, 44), 65);
        let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
        assert!(a.set_lookup(Lookup::RatioWindow));
        assert!(a.add(&mut db, encode(33, 45, 38, 20, 40), 0));
        let stats = a.stats();
        assert_eq!((stats.scans, stats.hits), (3, 3));
        assert!(!a.set_lookup(Lookup::Broad));
        // Ratios 0 and 64 each have only one neighbor.
        assert!(a.add(&mut db, encode(33, 45, 38, 1, 200), 1));
        assert!(a.add(&mut db, encode(33, 45, 38, 199, 200), 2));
        assert_eq!(a.stats().scans, 7);
    });
}

#[test]
fn adaptive() {
    time_limited(|| {
        let center = encode(30, 42, 35, 20, 40);
        let neighbor = encode(30, 42, 36, 20, 40);
        let mut db = Oracle::default();
        db.index(neighbor, 1);
        for n in 0..=1025u64 {
            if n > 0 {
                db.index(center, n as u32 + 1);
            }
            if ![0, 7, 8, 1025].contains(&n) {
                continue;
            }
            let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
            assert!(a.set_lookup(Lookup::Adaptive));
            assert!(a.add(&mut db, center, 0));
            let stats = a.stats();
            // Sparse shapes include exactly one copy of the center cell.
            // Suppressed ranges must not trigger extra scans.
            assert_eq!(stats.scans, if n < 8 { 21 } else { 3 }, "n {n}");
            assert_eq!(stats.suppressed_ranges, u64::from(n == 1025), "n {n}");
            let hits = if n == 1025 { 0 } else { n + u64::from(n < 8) };
            assert_eq!(stats.hits, hits, "n {n}");
        }
    });
}

#[test]
fn bounded() {
    time_limited(|| {
        let mut db = Oracle::default();
        let key = encode(30, 42, 35, 20, 40);
        for i in 0..1025 {
            db.index(encode(30, 42, 35, 40, 80), i);
        }
        db.index(key, 123);
        for b in [24, 48, 96] {
            let mut a = Alignment::new(INVARIANT, b, 5).unwrap();
            assert!(a.set_lookup(Lookup::Bounded));
            assert!(a.add(&mut db, key, 0));
            let s = a.stats();
            assert!(s.suppressed_ranges == 1 && s.scans <= 21, "{b}: {s:?}");
            assert_eq!(s.hits, u64::from(b == 24), "bands {b}");
            if b == 24 {
                assert_eq!(best(&mut a).unwrap().offset, 123.0);
            }
        }
    });
}

#[test]
fn collisions() {
    time_limited(|| {
        let mut db = Oracle::default();
        let k = encode(30, 42, 35, 20, 40);
        for i in 0..1500 {
            db.index(k, i);
        }
        let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
        assert!(a.add(&mut db, k, 0));
        assert_eq!(a.stats().suppressed_ranges, 1);
        assert!(best(&mut a).is_none());
        db.fail = true;
        assert!(!a.add(&mut db, k, 1));
    });
}

/// Two copies of the same ten query anchors, with distinct shapes per
/// anchor. Omit middle votes so both support spans still cover the query.
fn repeated(distance: u32, missing: u32, step: f64, minimum: u32, expected: bool) {
    let mut db = Oracle::default();
    let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
    for i in 0..10 {
        let key = encode(30, 42, 35 + i as i32 * 3, 20, 40);
        db.index(key, 500 + i * 100);
        if i < 4 || i >= 4 + missing {
            db.index(key, 500 + i * 100 + distance);
        }
        for _ in 0..3 {
            assert!(a.add(&mut db, key, i * 100));
        }
    }
    let case = (distance, missing, step, minimum);
    let mut out = [AlignmentResult::default()];
    assert_eq!(a.results_timed(&mut out, step, minimum), 1);
    let r = out[0];
    assert_eq!((r.id, r.offset, r.count, r.score), (42, 500.0, 10, 1.0));
    assert_eq!(r.ambiguous, expected, "{case:?}");
    if expected {
        assert_eq!(r.alternative_offset, f64::from(500 + distance));
        assert!((r.alternative_score - f64::from(10 - missing) / 10.0).abs() < 1e-8);
    }
    // Checking a different timing policy must not mutate the live history.
    let r = best(&mut a).unwrap();
    assert_eq!(r.ambiguous, distance > 16 && missing <= 1, "{case:?}");
}

#[test]
fn repeated_material_is_flagged() {
    time_limited(|| {
        repeated(1177, 0, 0.008, 6, true);
        repeated(1177, 1, 0.008, 6, true);
        repeated(1177, 2, 0.008, 6, false);
        repeated(1177, 1, 0.008, 10, false);
        repeated(16, 0, 0.008, 6, false);
        repeated(17, 0, 0.008, 6, true);
        repeated(17, 0, 0.004, 6, false);
    });
}

// Cases beyond upstream's tests, with expected values printed by the C
// build for the same inputs.

impl Oracle {
    fn saturate(&mut self, key: u64, from: u32) {
        for i in 0..1025 {
            self.index(key, from + i);
        }
    }

    fn sort(&mut self) {
        self.rows.sort_unstable_by_key(|h| (h.key, h.value));
    }
}

/// Bounded retries use exact span bounds, and a second saturated ratio
/// waits for budget.
#[test]
fn bounded_spans_and_budget() {
    time_limited(|| {
        for extra in [false, true] {
            let mut db = Oracle::default();
            let key = encode(30, 42, 35, 20, 40);
            db.saturate(encode(30, 42, 35, 40, 80), 0);
            if extra {
                db.saturate(encode(30, 42, 35, 33, 64), 2000);
            }
            // Same cell, but a span below the tolerance.
            db.index(encode(30, 42, 35, 5, 10), 7);
            db.index(key, 123);
            db.sort();
            let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
            assert!(a.set_lookup(Lookup::Bounded));
            assert!(a.add(&mut db, key, 0));
            let s = a.stats();
            assert_eq!(
                (s.scans, s.hits, s.suppressed_ranges),
                (14, 1, 1 + u64::from(extra)),
                "extra {extra}"
            );
        }
    });
}

/// Pair and FFT-triplet lookups stay inside the key's own time field.
#[test]
fn time_fields_bound_the_search() {
    time_limited(|| {
        let pair = (7 << 20) | (600 << 10) | 60;
        let triplet = (5 << 12) | (3 << 6);
        for (strategy, q, hits) in [(PAIR, pair, [1, 1, 1, 0]), (TRIPLET, triplet, [0, 1, 0, 0])] {
            for (near, want) in [q - 1, q + 5, q - 5, q + 9].into_iter().zip(hits) {
                let mut db = Oracle::default();
                db.index(near, 50);
                let mut a = Alignment::new(strategy, 24, 8).unwrap();
                assert!(a.add(&mut db, q, 0));
                assert_eq!(a.stats().hits, want, "{strategy} {near}");
            }
        }
    });
}

/// `repeated` with a second copy that runs `stretch` hops per 100 faster.
fn repeated_stretched(distance: u32, minimum: u32, stretch: i32) -> AlignmentResult {
    let mut db = Oracle::default();
    let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
    for i in 0..10 {
        let key = encode(30, 42, 35 + i * 3, 20, 40);
        db.index(key, 500 + i as u32 * 100);
        db.index(key, (500 + i * (100 + stretch)) as u32 + distance);
        for _ in 0..3 {
            assert!(a.add(&mut db, key, i as u32 * 100));
        }
    }
    db.sort();
    let mut out = [AlignmentResult::default()];
    assert_eq!(a.results_timed(&mut out, 0.008, minimum), 1);
    out[0]
}

#[test]
fn repeats_need_enough_anchors_and_distance() {
    time_limited(|| {
        // Ten anchors support the repeat.
        let r = repeated_stretched(1177, 10, 0);
        assert!(r.ambiguous);
        assert_eq!((r.alternative_offset, r.alternative_score), (1677.0, 1.0));
        assert!(!repeated_stretched(1177, 11, 0).ambiguous);
        // A slower copy: the offsets differ by more than 128 ms at the
        // middle of the shared span only from 42 hops on.
        assert!(!repeated_stretched(40, 6, -4).ambiguous);
        let r = repeated_stretched(42, 6, -4);
        assert!(r.ambiguous);
        assert_eq!((r.alternative_offset, r.alternative_score), (542.0, 1.0));
    });
}

/// FFT triplets allow frequency steps up to 255 bins, also with wide bands.
#[test]
fn fft_triplets_limit_frequency_steps() {
    time_limited(|| {
        let cases: [(i32, i32, u64, u64); 5] = [
            (255, 0, 1, 17_175_675_018),
            (255, 1, 1, 17_175_683_466),
            (255, 511, 0, 0),
            (256, 0, 0, 0),
            (300, 1, 0, 0),
        ];
        for (b, c, n, hash) in cases {
            let mut g = Geometry::new(TRIPLET, 300).unwrap();
            let (mut count, mut h) = (0u64, 0u64);
            let mut emit = |key: u64, time: u32, _: &[Point]| {
                count += 1;
                h = h
                    .wrapping_mul(31)
                    .wrapping_add(key)
                    .wrapping_add(u64::from(time));
                true
            };
            for (t, bin, p) in [(0, 0, 1.0), (5, b, 2.0), (10, c, 3.0)] {
                assert!(g.peak(t, bin, p, &mut emit));
            }
            assert!(g.flush(&mut emit));
            assert_eq!((count, h), (n, hash), "b {b} c {c}");
        }
    });
}

/// With 12 bands per octave a second saturated ratio still fits the
/// budget, a third does not.
#[test]
fn bounded_budget_with_narrow_bands() {
    time_limited(|| {
        for (extra, scans) in [(0, 10), (1, 17), (2, 17)] {
            let mut db = Oracle::default();
            let key = encode(30, 42, 35, 20, 40);
            db.saturate(encode(30, 42, 35, 40, 80), 0);
            if extra > 0 {
                db.saturate(encode(30, 42, 35, 33, 64), 2000);
            }
            if extra > 1 {
                db.saturate(encode(30, 42, 35, 31, 64), 4000);
            }
            db.index(key, 123);
            db.sort();
            let mut a = Alignment::new(INVARIANT, 12, 5).unwrap();
            assert!(a.set_lookup(Lookup::Bounded));
            assert!(a.add(&mut db, key, 0));
            let s = a.stats();
            assert_eq!(
                (s.scans, s.hits, s.suppressed_ranges),
                (scans, 1, 1 + extra),
                "extra {extra}"
            );
        }
    });
}

/// Ten anchors with a primary copy at offset 500 and a second copy
/// `distance` hops later, `stretch` hops per 100 faster, each added `votes`
/// times.
fn rep(
    distance: i32,
    stretch: i32,
    votes: usize,
    minimum: u32,
    step: f64,
) -> (usize, AlignmentResult) {
    let mut db = Oracle::default();
    let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
    for i in 0..10 {
        let key = encode(30, 42, 35 + i * 3, 20, 40);
        db.index(key, 500 + i as u32 * 100);
        db.index(key, (500 + i * (100 + stretch) + distance) as u32);
        for _ in 0..votes {
            assert!(a.add(&mut db, key, i as u32 * 100));
        }
    }
    db.sort();
    let mut out = [AlignmentResult::default()];
    let n = a.results_timed(&mut out, step, minimum);
    (n, out[0])
}

#[test]
fn repeats_compare_offsets_mid_span() {
    time_limited(|| {
        // The faster copy wins; 35 hops before it the slow copy is 10 hops
        // off mid-span, 25 hops before it 20 hops (160 ms) off.
        let (n, r) = rep(-35, 10, 3, 6, 0.008);
        assert_eq!(n, 1);
        assert_eq!(r.time_factor, 1.1);
        assert!(!r.ambiguous);
        let (_, r) = rep(-25, 10, 3, 6, 0.008);
        assert!(r.ambiguous);
        assert_eq!((r.alternative_offset, r.alternative_score), (500.0, 1.0));
        // One vote per anchor: exactly enough votes remain for the repeat.
        let (_, r) = rep(1177, 0, 1, 10, 0.008);
        assert!(r.ambiguous);
        assert_eq!((r.alternative_offset, r.alternative_score), (1677.0, 1.0));
        assert!(!rep(1177, 0, 1, 11, 0.008).1.ambiguous);
        for step in [-1.0, 0.0, f64::INFINITY, f64::NAN] {
            assert_eq!(rep(1177, 0, 3, 6, step).0, 0, "step {step}");
        }
    });
}

/// One recorded copy of a query whose anchors span more than the history.
fn long_query(base: u32) -> (usize, AlignmentResult, AlignmentStats) {
    let mut db = Oracle::default();
    let key = |i: i32| encode(10 + i * 5, 20 + i * 5, 15 + i * 5, 20, 40);
    for i in 0..80 {
        db.index(key(i), 700 + i as u32 * 100);
    }
    db.sort();
    let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
    for i in 0..80 {
        for _ in 0..2 {
            assert!(a.add(&mut db, key(i), base + i as u32 * 100));
        }
    }
    let mut out = [AlignmentResult::default()];
    let n = a.results(&mut out);
    (n, out[0], a.stats())
}

#[test]
fn history_ages_by_hop_distance() {
    time_limited(|| {
        for base in [0, 2000] {
            let (n, r, s) = long_query(base);
            assert_eq!(n, 1);
            assert_eq!(
                (r.id, r.count, r.query_start, r.query_stop),
                (42, 38, base + 4200, base + 7900)
            );
            assert_eq!(
                (r.offset, r.coverage, r.score),
                (600.0 - f64::from(base), 1.0, 1.0)
            );
            assert_eq!(
                (s.scans, s.hits, s.suppressed_ranges, s.dropped_hits),
                (1120, 12_800, 0, 0)
            );
        }
    });
}

fn bounded_stats(bands: i32, query: u64, rows: &[(u64, u32, u32)]) -> AlignmentStats {
    let mut db = Oracle::default();
    for &(key, first, copies) in rows {
        for i in 0..copies {
            db.index(key, first + i);
        }
    }
    db.sort();
    let mut a = Alignment::new(INVARIANT, bands, 5).unwrap();
    assert!(a.set_lookup(Lookup::Bounded));
    assert!(a.add(&mut db, query, 0));
    a.stats()
}

#[test]
fn bounded_tolerance_edges_and_budget() {
    time_limited(|| {
        let s = |s: AlignmentStats| (s.scans, s.hits, s.suppressed_ranges);
        let key = encode(30, 42, 35, 20, 40);
        let saturated = (encode(30, 42, 35, 40, 80), 0, 1025);
        // A span of 32 is within 13 % + 5 of 40.
        let near = (encode(30, 42, 35, 16, 32), 9, 1);
        assert_eq!(
            s(bounded_stats(24, key, &[saturated, near, (key, 123, 1)])),
            (14, 2, 1)
        );
        // Ratios 0 and 64 have one neighbour.
        for (q, sat) in [
            (encode(30, 42, 35, 1, 200), encode(30, 42, 35, 1, 150)),
            (encode(30, 42, 35, 199, 200), encode(30, 42, 35, 149, 150)),
        ] {
            assert_eq!(
                s(bounded_stats(24, q, &[(sat, 0, 1025), (q, 123, 1)])),
                (13, 1, 1)
            );
        }
        // 20 bands per octave: nine bands, and a budget of exactly nine left
        // for the second saturated ratio.
        let second = (encode(30, 42, 35, 33, 64), 2000, 1025);
        assert_eq!(
            s(bounded_stats(20, key, &[saturated, second, (key, 123, 1)])),
            (21, 1, 2)
        );
    });
}

#[test]
fn fft_triplet_search_stays_below_the_time_field_end() {
    time_limited(|| {
        let q = (5 << 12) | (3 << 6) | 60;
        for (near, hits) in [(q + 3, 1), (q + 5, 0)] {
            let mut db = Oracle::default();
            db.index(near, 50);
            let mut a = Alignment::new(TRIPLET, 24, 8).unwrap();
            assert!(a.add(&mut db, q, 0));
            assert_eq!((a.stats().scans, a.stats().hits), (1, hits));
        }
    });
}

/// Votes for cells that share a slot cancel out (C prints the same model).
#[test]
fn colliding_offset_votes_cancel() {
    time_limited(|| {
        // Cells 100 and 2684 share slot 3290.
        let v: Vec<Hit> = (0..24u32)
            .map(|i| {
                let cell = if i % 2 == 1 { 2684 } else { 100 };
                Hit {
                    id: 1,
                    q: i * 10,
                    r: i * 10 + cell * 8 + 4,
                    ..Hit::default()
                }
            })
            .collect();
        let mut model = Model::default();
        let mut best = Support::default();
        vote_offsets(&v, &mut model, &mut best);
        assert_eq!((model.a, model.b, model.k), (0.9775, 808.95, 0.0));
        assert_eq!((best.n, best.first, best.last), (9, 60, 220));
        assert_eq!(best.error, 16.200_000_000_000_387);
    });
}

/// A full bucket of 1,024 entries is used; one more suppresses the range.
#[test]
fn full_buckets_are_kept() {
    time_limited(|| {
        let k = encode(30, 42, 35, 20, 40);
        for (rows, hits, suppressed) in [(1024u32, 1024u64, 0), (1025, 0, 1)] {
            let mut db = Oracle::default();
            for i in 0..rows {
                db.push(k, u64::from(i), 42);
            }
            let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
            assert!(a.set_lookup(Lookup::ExactGeometry));
            assert!(a.add(&mut db, k, 0));
            let s = a.stats();
            assert_eq!(
                (s.scans, s.hits, s.suppressed_ranges),
                (1, hits, suppressed)
            );
            assert_eq!(a.size, hits as usize);
        }
    });
}

/// Retrieved shapes must start within the band radius (5 at 24 bands) and
/// span within 13 % + 5 hops.
#[test]
fn retrieved_shapes_are_filtered() {
    time_limited(|| {
        let rows = [
            encode(35, 47, 40, 20, 40),
            encode(36, 48, 41, 20, 40),
            encode(25, 37, 30, 20, 40),
            encode(24, 36, 29, 20, 40),
            encode(30, 42, 35, 25, 50),
            encode(30, 42, 35, 25, 51),
            encode(30, 42, 35, 15, 30),
            encode(30, 42, 35, 15, 29),
        ];
        let mut db = Oracle::default();
        for (i, &k) in rows.iter().enumerate() {
            db.push(k, 100 + i as u64, i as u32 + 1);
        }
        let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
        assert!(a.add(&mut db, encode(30, 42, 35, 20, 40), 0));
        assert_eq!((a.stats().scans, a.stats().hits), (7, 8));
        let ids: Vec<u32> = (0..a.size).map(|i| a.hit(i).id).collect();
        assert_eq!(ids, [1, 3, 5, 7]);
    });
}

/// At span 100 the tolerance is exactly 18 hops, and 18 is accepted.
#[test]
fn span_tolerance_is_inclusive() {
    time_limited(|| {
        let rows = [
            encode(30, 42, 35, 59, 118),
            encode(30, 42, 35, 41, 82),
            encode(30, 42, 35, 40, 81),
        ];
        let mut db = Oracle::default();
        for (i, &k) in rows.iter().enumerate() {
            db.push(k, 100 + i as u64, i as u32 + 1);
        }
        let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
        assert!(a.add(&mut db, encode(30, 42, 35, 50, 100), 0));
        assert_eq!(a.stats().hits, 3);
        let ids: Vec<u32> = (0..a.size).map(|i| a.hit(i).id).collect();
        assert_eq!(ids, [1, 2]);
    });
}

/// Anchors one hop apart with 600 hits each refill the history right after
/// each compaction, so compaction runs at most every 32 hops.
#[test]
fn dense_anchors_compact_every_32_hops() {
    time_limited(|| {
        let k = encode(30, 42, 35, 20, 40);
        let mut db = Oracle::default();
        let mut a = Alignment::new(INVARIANT, 24, 5).unwrap();
        for i in 0..400u32 {
            db.rows.clear();
            for j in 0..400u32 {
                db.push(k, u64::from(1000 + i + j * 7), 7 + j % 3);
            }
            for j in 0..200u32 {
                let t = u64::from(i * 31 + j * 977) % 50_000;
                db.push(k, t, 100 + (i * 200 + j) % 5000);
            }
            assert!(a.add(&mut db, k, i));
        }
        let s = a.stats();
        assert_eq!(
            (s.scans, s.hits, s.dropped_hits, a.size),
            (2800, 240_000, 174_464, 65_536)
        );
        let mut out = [AlignmentResult::default(); 3];
        assert_eq!(a.results(&mut out), 3);
        for (r, (id, offset)) in out.iter().zip([(7, 3163.0), (8, 3170.0), (9, 3156.0)]) {
            assert_eq!((r.id, r.count, r.offset), (id, 149, offset));
            assert_eq!(r.score, 0.227_347_098_343_040_2);
        }
    });
}
