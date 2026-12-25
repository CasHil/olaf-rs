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

//! Randomized extraction and alignment cases recorded from C by
//! `rust/bench/gabor/geometry_cases.c` (see `record_gabor_cases.sh`). This runs
//! the same generator and compares a hash of each case's output.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::too_many_lines,
    reason = "mirrors the C generator's integer arithmetic"
)]

use super::*;
use std::fmt::Write as _;

/// The sorted index of the C generator, with a failure switch.
#[derive(Default)]
struct Sorted {
    rows: Vec<DbHit>,
    fail: bool,
}

impl RangeIndex for Sorted {
    fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize> {
        if self.fail {
            return None;
        }
        let start = self.rows.partition_point(|h| h.key < lo);
        let mut n = 0;
        for h in self.rows[start..].iter().take_while(|h| h.key <= hi) {
            if n == out.len() {
                return Some(n + 1);
            }
            out[n] = *h;
            n += 1;
        }
        Some(n)
    }
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

const FNV: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv(mut h: u64, v: u64) -> u64 {
    for i in 0..8 {
        h = (h ^ ((v >> (8 * i)) & 255)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn fnv_bytes(data: &[u8]) -> u64 {
    data.iter().fold(FNV, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[derive(Clone, Copy, Default)]
struct Peak {
    frame: i64,
    bin: i32,
    power: f32,
}

fn song(rng: &mut Rng, count: usize, lo: i32, hi: i32) -> Vec<Peak> {
    let span = (hi - lo + 1) as u32;
    let mut t = i64::from(rng.below(20));
    let mut bin = lo + rng.below(span) as i32;
    let mut p = Vec::with_capacity(count);
    for _ in 0..count {
        t += if rng.below(9) == 0 {
            0
        } else {
            1 + i64::from(rng.below(7))
        };
        let r = rng.below(16);
        if r < 6 {
            bin += rng.below(9) as i32 - 4;
        } else if r < 15 {
            bin = lo + rng.below(span) as i32;
        } else {
            bin = if rng.below(2) == 0 { 511 } else { 0 };
        }
        bin = bin.clamp(0, 511);
        let power = (1 + rng.below(999)) as f32 / 37.0;
        p.push(Peak {
            frame: t,
            bin,
            power,
        });
    }
    p
}

/// Feeds peaks, hashing every return value; collects at most 20,000 keys.
fn feed(g: &mut Geometry, peaks: &[Peak], h: &mut u64) -> (bool, Vec<(u64, u32)>) {
    let mut keys = Vec::new();
    let mut emit = |key: u64, frame: u32, _: &[Point]| {
        if keys.len() == 20_000 {
            return false;
        }
        keys.push((key, frame));
        true
    };
    let mut ok = true;
    for p in peaks {
        let r = g.peak(p.frame, p.bin, p.power, &mut emit);
        *h = fnv(*h, u64::from(r));
        ok &= r;
    }
    let r = g.flush(&mut emit);
    *h = fnv(*h, u64::from(r));
    (ok && r, keys)
}

fn bits(out: &mut String, name: &str, v: f64) {
    let _ = write!(out, " {name}={:016x}", v.to_bits());
}

fn evidence_hash(a: &Alignment, r: &AlignmentResult) -> u64 {
    let mut h = FNV;
    a.evidence(r, &mut |q, key, frame| {
        h = fnv(fnv(fnv(h, u64::from(q)), key), u64::from(frame));
    });
    h
}

fn result(out: &mut String, r: &AlignmentResult) {
    let _ = write!(
        out,
        "  id={} count={} q={}..{}",
        r.id, r.count, r.query_start, r.query_stop
    );
    bits(out, "tf", r.time_factor);
    bits(out, "pf", r.pitch_factor);
    bits(out, "off", r.offset);
    bits(out, "cov", r.coverage);
    bits(out, "score", r.score);
    let _ = write!(out, " amb={}", u8::from(r.ambiguous));
    if r.ambiguous {
        bits(out, "aoff", r.alternative_offset);
        bits(out, "ascore", r.alternative_score);
    }
    out.push('\n');
}

const LOOKUPS: [Lookup; 6] = [
    Lookup::Broad,
    Lookup::AnchorWindow,
    Lookup::ExactGeometry,
    Lookup::RatioWindow,
    Lookup::Adaptive,
    Lookup::Bounded,
];

fn row(key: u64, frame: u64, id: u32) -> DbHit {
    DbHit {
        key,
        value: frame << 32 | u64::from(id),
    }
}

/// One case of `geometry_cases.c`, as text.
fn case(c: u32) -> String {
    let mut out = String::new();
    let mut rng = Rng(0x9e37_79b9 ^ c.wrapping_mul(2_654_435_761));
    let mut strategy = 2 + rng.below(3) as i32;
    if c.is_multiple_of(3) {
        strategy = INVARIANT;
    }
    let bands = [12, 24, 36, 48, 96, 300][rng.below(6) as usize];
    let fanout = if strategy == INVARIANT && rng.below(2) != 0 {
        1 + rng.below(10) as i32
    } else {
        0
    };
    let range = rng.below(9) as i32;
    let songs = 1 + rng.below(4) as usize;
    let lo = rng.below(200) as i32;
    let hi = (lo + 20 + rng.below(300) as i32).min(511);
    let _ = writeln!(
        out,
        "case {c} strategy={strategy} bands={bands} fanout={fanout} range={range} songs={songs} bins={lo}..{hi}"
    );
    let mut db = Sorted::default();
    let mut recordings = Vec::new();
    let mut keys = Vec::new();
    for s in 0..songs {
        let n = 200 + rng.below(500) as usize;
        let mut peaks = song(&mut rng, n, lo, hi);
        if rng.below(3) == 0 {
            let shift = peaks[n / 2].frame - peaks[0].frame + 1 + i64::from(rng.below(50));
            for i in n / 2..n {
                peaks[i] = peaks[i - n / 2];
                peaks[i].frame += shift;
            }
        }
        let mut g = if fanout > 0 {
            Geometry::invariant(bands, fanout)
        } else {
            Geometry::new(strategy, bands)
        }
        .unwrap();
        let mut h = FNV;
        let (ok, k) = feed(&mut g, &peaks, &mut h);
        for &(key, frame) in &k {
            h = fnv(fnv(h, key), u64::from(frame));
            db.rows.push(row(key, u64::from(frame), s as u32 + 1));
        }
        let _ = writeln!(
            out,
            " song {} peaks={n} ok={} keys={} hash={h:016x}",
            s + 1,
            u8::from(ok),
            k.len()
        );
        keys = k;
        recordings.push(peaks);
    }
    if rng.below(3) == 0 && !keys.is_empty() {
        let copies = 200 + rng.below(1500);
        for i in 0..copies {
            let key = keys[rng.below(keys.len() as u32) as usize].0;
            db.rows.push(row(key, u64::from(i), 99));
        }
    }
    db.rows.sort_unstable_by_key(|h| (h.key, h.value));
    for qn in 0..3 {
        let s = rng.below(songs as u32) as usize;
        let length = recordings[s].len();
        let start = rng.below((length / 2) as u32) as usize;
        let len = (60 + rng.below(200) as usize).min(length - start);
        let num = i64::from(90 + rng.below(21));
        let shift = if strategy == INVARIANT {
            rng.below(9) as i32 - 4
        } else {
            0
        };
        let base = recordings[s][start].frame;
        let mut shaped = Vec::new();
        for i in 0..len {
            if rng.below(10) == 0 {
                continue;
            }
            let mut p = recordings[s][start + i];
            p.frame = (p.frame - base) * num / 100 + 3;
            p.bin += shift;
            if !(0..=511).contains(&p.bin) {
                continue;
            }
            if rng.below(12) == 0 {
                p.bin = rng.below(512) as i32;
            }
            shaped.push(p);
        }
        let qfan = if strategy == INVARIANT {
            1 + rng.below(10) as i32
        } else {
            0
        };
        let mut g = if qfan > 0 {
            Geometry::invariant(bands, qfan)
        } else {
            Geometry::new(strategy, bands)
        }
        .unwrap();
        let mut h = FNV;
        let (_, query) = feed(&mut g, &shaped, &mut h);
        for &(key, frame) in &query {
            h = fnv(fnv(h, key), u64::from(frame));
        }
        let _ = writeln!(
            out,
            " query {qn} song={} start={start} len={len} speed={num} shift={shift} fanout={qfan} keys={} hash={h:016x}",
            s + 1,
            query.len()
        );
        let mode = rng.below(4);
        if mode == 0 && !query.is_empty() {
            for _ in 0..=rng.below(3) {
                let key = query[rng.below(query.len() as u32) as usize].0;
                let hops = (1..=1025 + rng.below(200)).rev();
                db.rows.extend(hops.map(|i| row(key, u64::from(i), 98)));
            }
        } else if mode == 1 {
            for (i, &(key, _)) in query.iter().enumerate().take(140) {
                let hop = i as u64 * 7;
                db.rows
                    .extend((0..520).map(|j| row(key, hop + u64::from(j % 3), 1000 + j)));
            }
        }
        if mode < 2 {
            db.rows.sort_unstable_by_key(|h| (h.key, h.value));
        }
        let _ = writeln!(out, " mode {mode} rows={}", db.rows.len());
        let lookups = if strategy == INVARIANT && mode != 1 {
            6
        } else {
            1
        };
        for (l, &lookup) in LOOKUPS.iter().enumerate().take(lookups) {
            let mut a = Alignment::new(strategy, bands, range).unwrap();
            let set = a.set_lookup(lookup);
            let mut ah = FNV;
            let fail_at = if rng.below(8) == 0 {
                rng.below(query.len() as u32 + 1) as usize
            } else {
                usize::MAX
            };
            for (i, &(key, frame)) in query.iter().enumerate() {
                db.fail |= i == fail_at;
                let r = a.add_traced(&mut db, key, frame, i as u32);
                ah = fnv(ah, u64::from(r));
            }
            db.fail = false;
            let st = a.stats();
            let _ = writeln!(
                out,
                "  lookup {l} set={} adds={ah:016x} scans={} hits={} suppressed={} dropped={}",
                u8::from(set),
                st.scans,
                st.hits,
                st.suppressed_ranges,
                st.dropped_hits
            );
            let mut results = [AlignmentResult::default(); 4];
            let cap = rng.below(5) as usize;
            let n = a.results(&mut results[..cap]);
            let _ = writeln!(out, "  results cap={cap} n={n}");
            for r in &results[..n] {
                result(&mut out, r);
                let _ = writeln!(out, "  evidence 1 {:016x}", evidence_hash(&a, r));
            }
            let step = f64::from(1 + rng.below(20)) / 1000.0;
            let minimum = rng.below(12);
            let n = a.results_timed(&mut results, step, minimum);
            let _ = writeln!(out, "  timed minimum={minimum} n={n}");
            for r in &results[..n] {
                result(&mut out, r);
            }
        }
    }
    out
}

/// Checks the recorded cases `first..first + 5`.
fn check(first: usize) {
    crate::test_util::time_limited(move || {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../gabor-cases/geometry.txt");
        let expected = std::fs::read_to_string(path).unwrap();
        let lines: Vec<&str> = expected.lines().collect();
        assert_eq!(lines.len(), 20);
        for (c, line) in lines.iter().enumerate().skip(first).take(5) {
            let text = case(c as u32);
            let (hash, header) = line.split_once(' ').unwrap();
            assert_eq!(text.lines().next().unwrap(), header);
            assert_eq!(
                format!("{:016x}", fnv_bytes(text.as_bytes())),
                hash,
                "case {c} differs from C; Rust printed:\n{text}"
            );
        }
    });
}

// Four tests so each stays well inside the time limit in debug builds.
#[test]
fn randomized_cases_0_to_4_match_c() {
    check(0);
}

#[test]
fn randomized_cases_5_to_9_match_c() {
    check(5);
}

#[test]
fn randomized_cases_10_to_14_match_c() {
    check(10);
}

#[test]
fn randomized_cases_15_to_19_match_c() {
    check(15);
}
