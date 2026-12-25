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

//! Gabor fingerprints and their matcher (`olaf_geometry.c`): log-frequency
//! peaks combined into pair, triplet or invariant-triplet keys, and the
//! alignment matcher that fits time stretch, pitch shift and offset.
//!
//! The inspector hooks of the C build (`OLAF_INSPECTOR`) are always here:
//! the peak combiner hands the member points of each key to its callback,
//! and [`Alignment::add_traced`] / [`Alignment::evidence`] replay the votes
//! behind a result. They change no result: the extra sort keys only order
//! votes that are otherwise identical.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    reason = "conversions follow the C code's int, uint32_t and double arithmetic"
)]
#![allow(
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::float_cmp,
    clippy::too_many_lines,
    clippy::manual_midpoint,
    reason = "names, exact comparisons and integer averages follow the C code"
)]

use alloc::{vec, vec::Vec};
use core::cmp::Ordering;
use core::ops::RangeInclusive;

use crate::fp_extractor::{hash, Fingerprint};

const MAX_BIN: i32 = 511;
const MAX_SPAN: i32 = 1023;
const DEFAULT_FANOUT: usize = 5;
const MAX_FANOUT: usize = 10;
const WINDOW: i64 = 64;
const MAX_PEAKS: usize = 512;
const MAX_BUCKET: usize = 1024;
const MAX_HITS: usize = 65536;
/// 30 seconds with the default 8 ms hop.
const HISTORY: u32 = 3750;
const MAX_TRIALS: usize = 96;
const SPARSE_LIMIT: u64 = 8;

/// `enum Olaf_Geometry_Strategy`.
pub const PAIR: i32 = 2;
/// Triplets with the legacy FFT hash.
pub const TRIPLET: i32 = 3;
/// Pitch- and tempo-invariant triplets.
pub const INVARIANT: i32 = 4;

/// `enum Olaf_Lookup`: the query-side search policy for invariant triplets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lookup {
    /// Neighbouring shapes across all anchor bands.
    #[default]
    Broad,
    /// Split those ranges by ratio and restrict the pitch.
    AnchorWindow,
    /// Both frequency differences and the time ratio.
    ExactGeometry,
    /// One adjacent time-ratio step either way.
    RatioWindow,
    /// Sparse ratio searches widen to adjacent shapes.
    Adaptive,
    /// Saturated shapes retried with exact span bounds, at most 21 probes.
    Bounded,
}

fn valid_bin(f: i32) -> bool {
    (0..=MAX_BIN).contains(&f)
}

/// Three peaks in time order, relative to the anchor A (`Olaf_Triplet`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Triplet {
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub middle: i32,
    pub span: i32,
}

impl Triplet {
    /// `olaf_triplet_encode`. `None` for out-of-range bins or an invalid
    /// order (0 < middle < span <= 1023).
    #[must_use]
    pub fn encode(&self) -> Option<u64> {
        let t = self;
        if !valid_bin(t.a)
            || !valid_bin(t.b)
            || !valid_bin(t.c)
            || t.middle <= 0
            || t.middle >= t.span
            || t.span > MAX_SPAN
        {
            return None;
        }
        let d = t.c - t.a;
        let e = 2 * t.b - t.a - t.c;
        let r = (64 * t.middle + t.span / 2) / t.span;
        Some(
            ((d + 512) as u64) << 37
                | ((e + 1024) as u64) << 26
                | (r as u64) << 19
                | (t.a as u64) << 10
                | t.span as u64,
        )
    }

    /// `olaf_triplet_decode`. `None` for reserved bits or impossible
    /// geometry.
    #[must_use]
    pub fn decode(key: u64) -> Option<Triplet> {
        if key >> 47 != 0 {
            return None;
        }
        let d = (key >> 37) as i32 - 512;
        let e = ((key >> 26) & 2047) as i32 - 1024;
        let r = ((key >> 19) & 127) as i32;
        let span = (key & MAX_SPAN as u64) as i32;
        let a = ((key >> 10) & MAX_BIN as u64) as i32;
        if early_reject(d, e, r) || span < 2 {
            return None;
        }
        let middle = ((r * span + 32) / 64).clamp(1, span - 1);
        let t = Triplet {
            a,
            b: a + (d + e) / 2,
            c: a + d,
            middle,
            span,
        };
        (t.encode()? == key).then_some(t)
    }
}

/// C's early rejection in decode: `d + e` must be even (`d ^ e` has the
/// same lowest bit) and `r` at most 64. The round trip through `encode` at
/// the end of decode rejects such keys anyway, so this only saves work and
/// its mutants are equivalent.
fn early_reject(d: i32, e: i32, r: i32) -> bool {
    (d ^ e) & 1 != 0 || r > 64
}

/// A pending peak (`Olaf_Geometry_Peak`).
#[derive(Clone, Copy, Debug, Default)]
struct Peak {
    time: u32,
    bin: i32,
    power: f32,
}

/// Original coordinates of a fingerprint member (`Olaf_Geometry_Point`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub frame: u32,
    pub bin: i32,
}

/// A candidate key and its rank among an anchor's combinations.
#[derive(Clone, Copy, Debug, Default)]
struct Candidate {
    rank: f64,
    key: u64,
    middle: usize,
    end: usize,
}

/// Receives each emitted key, its anchor hop and its member points (two or
/// three). Return `false` to stop extraction.
pub type Emit<'a> = dyn FnMut(u64, u32, &[Point]) -> bool + 'a;

/// Pending peaks of one recording (`Olaf_Geometry`).
pub struct Geometry {
    strategy: i32,
    bands: i32,
    fanout: usize,
    closed: bool,
    peaks: Vec<Peak>,
}

fn valid_strategy(strategy: i32, bands: i32) -> bool {
    (PAIR..=INVARIANT).contains(&strategy) && (1..=MAX_BIN).contains(&bands)
}

/// `offer`: keep the `top` best distinct keys, earlier ones first on ties.
fn offer(top: &mut [Candidate], c: Candidate) {
    let limit = top.len();
    for i in 0..limit {
        if top[i].key != c.key {
            continue;
        }
        if top[i].rank >= c.rank {
            return;
        }
        top.copy_within(i + 1.., i);
        top[limit - 1] = Candidate::default();
        break;
    }
    for i in 0..limit {
        if top[i].rank < c.rank {
            top.copy_within(i..limit - 1, i + 1);
            top[i] = c;
            return;
        }
    }
}

fn triplet_key(a: Peak, b: Peak, c: Peak, bands: i32, invariant: bool) -> Option<u64> {
    let gap = if invariant { 4 } else { 2 };
    let ab = b.time.wrapping_sub(a.time) as i32;
    let ac = c.time.wrapping_sub(a.time) as i32;
    let bc = ac - ab;
    let (df, cf) = ((b.bin - a.bin).abs(), (c.bin - b.bin).abs());
    if bc < gap || cf == 0 || cf > bands {
        return None;
    }
    if invariant {
        let t = Triplet {
            a: a.bin,
            b: b.bin,
            c: c.bin,
            middle: ab,
            span: ac,
        };
        return if (c.bin - a.bin).abs() > bands {
            None
        } else {
            t.encode()
        };
    }
    if ab > 33 || bc > 33 || ac > 63 || df > 255 || cf > 255 {
        return None;
    }
    let f = Fingerprint {
        frequency_bin1: a.bin,
        frequency_bin2: b.bin,
        frequency_bin3: c.bin,
        time_index2: ab,
        time_index3: ac,
        ..Fingerprint::default()
    };
    // Bit 11 refines linear FFT gaps only.
    Some(hash(&f) & !(1 << 11))
}

impl Geometry {
    /// `olaf_geometry_new`: five keys per anchor.
    #[must_use]
    pub fn new(strategy: i32, bands: i32) -> Option<Geometry> {
        valid_strategy(strategy, bands).then(|| Geometry {
            strategy,
            bands,
            fanout: DEFAULT_FANOUT,
            closed: false,
            peaks: Vec::with_capacity(MAX_PEAKS),
        })
    }

    /// `olaf_geometry_invariant_new`: invariant triplets, 1 to 10 per
    /// anchor.
    #[must_use]
    pub fn invariant(bands: i32, fanout: i32) -> Option<Geometry> {
        if !(1..=MAX_FANOUT as i32).contains(&fanout) {
            return None;
        }
        let mut g = Geometry::new(INVARIANT, bands)?;
        g.fanout = fanout as usize;
        Some(g)
    }

    fn reaches(&self, b: Peak, gap: i32) -> bool {
        let a = self.peaks[0];
        let df = (b.bin - a.bin).abs();
        b.time.wrapping_sub(a.time) as i32 >= gap && df != 0 && df <= self.bands
    }

    fn offer_pairs(&self, top: &mut [Candidate]) {
        let a = self.peaks[0];
        for (i, &b) in self.peaks.iter().enumerate().skip(1) {
            if !self.reaches(b, 2) {
                continue;
            }
            let ab = b.time.wrapping_sub(a.time) as i32;
            if ab > 33 {
                break;
            }
            let df = b.bin - a.bin;
            offer(
                top,
                Candidate {
                    rank: f64::from(b.power),
                    key: (a.bin as u64) << 20 | ((df + 512) as u64) << 10 | ab as u64,
                    middle: i,
                    end: 0,
                },
            );
        }
    }

    fn offer_triplets(&self, middle: usize, top: &mut [Candidate]) {
        let (a, b) = (self.peaks[0], self.peaks[middle]);
        let invariant = self.strategy == INVARIANT;
        if !self.reaches(b, if invariant { 4 } else { 2 }) {
            return;
        }
        for (end, &c) in self.peaks.iter().enumerate().skip(middle + 1) {
            let Some(key) = triplet_key(a, b, c, self.bands, invariant) else {
                continue;
            };
            let ac = c.time.wrapping_sub(a.time) as i32;
            let rank = f64::from(b.power) * f64::from(c.power) * f64::from(ac);
            offer(
                top,
                Candidate {
                    rank,
                    key,
                    middle,
                    end,
                },
            );
        }
    }

    fn consume_anchor(&mut self, emit: &mut Emit<'_>) -> bool {
        let a = self.peaks[0];
        let mut top = [Candidate::default(); MAX_FANOUT];
        let top = &mut top[..self.fanout];
        if self.strategy == PAIR {
            self.offer_pairs(top);
        } else {
            (1..self.peaks.len()).for_each(|i| self.offer_triplets(i, top));
        }
        for t in top.iter().take_while(|t| t.rank != 0.0) {
            let (b, c) = (self.peaks[t.middle], self.peaks[t.end]);
            let points = [
                Point {
                    frame: a.time,
                    bin: a.bin,
                },
                Point {
                    frame: b.time,
                    bin: b.bin,
                },
                Point {
                    frame: c.time,
                    bin: c.bin,
                },
            ];
            let count = if t.end != 0 { 3 } else { 2 };
            if !emit(t.key, a.time, &points[..count]) {
                return false;
            }
        }
        self.peaks.remove(0);
        true
    }

    /// `olaf_geometry_peak`: add a peak, in nondecreasing hop order; bin 0
    /// is the lowest band. Anchors older than the window are combined and
    /// emitted.
    pub fn peak(&mut self, frame: i64, bin: i32, power: f32, emit: &mut Emit<'_>) -> bool {
        if self.closed
            || frame < 0
            || frame > i64::from(u32::MAX)
            || !valid_bin(bin)
            || !power.is_finite()
            || power <= 0.0
            || self.peaks.last().is_some_and(|p| frame < i64::from(p.time))
        {
            return false;
        }
        while !self.peaks.is_empty() && frame - i64::from(self.peaks[0].time) > WINDOW {
            if !self.consume_anchor(emit) {
                self.closed = true;
                return false;
            }
        }
        for p in self.peaks.iter().rev() {
            if i64::from(p.time) != frame {
                break;
            }
            if p.bin == bin {
                return true;
            }
        }
        if self.peaks.len() == MAX_PEAKS {
            return false;
        }
        self.peaks.push(Peak {
            time: frame as u32,
            bin,
            power,
        });
        true
    }

    /// `olaf_geometry_flush`: combine the remaining anchors, once.
    pub fn flush(&mut self, emit: &mut Emit<'_>) -> bool {
        if self.closed {
            return false;
        }
        self.closed = true;
        while !self.peaks.is_empty() {
            if !self.consume_anchor(emit) {
                return false;
            }
        }
        true
    }
}

/// An index entry from an ordered range lookup (`struct Olaf_DB_Hit`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DbHit {
    /// The stored key, context bits included.
    pub key: u64,
    /// Anchor hop in the upper 32 bits, recording identifier below.
    pub value: u64,
}

/// What the alignment needs from an index: `olaf_db_range`.
pub trait RangeIndex {
    /// Writes the entries with keys in `lo..=hi`, in key order, to `out`.
    /// Returns how many, `out.len() + 1` when there were more, or `None` on
    /// an error.
    fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize>;
}

/// One query-reference correspondence (`Olaf_Alignment_Hit`).
#[derive(Clone, Copy, Debug, Default)]
struct Hit {
    id: u32,
    q: u32,
    r: u32,
    k: [i16; 3],
    qm: i16,
    rm: i16,
    qs: i16,
    rs: i16,
    query_fingerprint: u32,
    reference_key: u64,
}

/// Best alignment of a query with one reference (`Olaf_Alignment_Result`):
/// reference hop = `time_factor` × query hop + `offset`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AlignmentResult {
    pub id: u32,
    pub count: u32,
    pub query_start: u32,
    pub query_stop: u32,
    pub time_factor: f64,
    pub pitch_factor: f64,
    pub offset: f64,
    pub coverage: f64,
    pub score: f64,
    pub ambiguous: bool,
    pub alternative_offset: f64,
    pub alternative_score: f64,
}

/// Retrieval counters (`Olaf_Alignment_Stats`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlignmentStats {
    pub scans: u64,
    pub hits: u64,
    pub suppressed_ranges: u64,
    pub dropped_hits: u64,
}

/// Bounded candidate history of one query stream (`Olaf_Alignment`).
pub struct Alignment {
    strategy: i32,
    bands: i32,
    range: i32,
    query_fingerprint: u32,
    start: usize,
    size: usize,
    compact_after: u64,
    lookup: Lookup,
    anchors: Vec<u32>,
    stats: AlignmentStats,
    bucket: Vec<DbHit>,
    history: Vec<Hit>,
}

/// A fitted model: time factor `a`, offset `b`, pitch shift `k` in bands.
#[derive(Clone, Copy, Debug, Default)]
struct Model {
    a: f64,
    b: f64,
    k: f64,
}

/// The hits agreeing with a model.
#[derive(Clone, Copy, Debug, Default)]
struct Support {
    n: usize,
    first: u32,
    last: u32,
    error: f64,
}

fn pitch(h: &Hit) -> f64 {
    f64::from(i32::from(h.k[0]) + i32::from(h.k[1]) + i32::from(h.k[2])) / 3.0
}

/// `order_hits` with the inspector's final keys.
fn order_hits(a: &Hit, b: &Hit) -> Ordering {
    a.id.cmp(&b.id)
        .then(a.q.cmp(&b.q))
        .then(a.r.cmp(&b.r))
        .then(a.k.cmp(&b.k))
        .then(a.qm.cmp(&b.qm))
        .then(a.rm.cmp(&b.rm))
        .then(a.qs.cmp(&b.qs))
        .then(a.rs.cmp(&b.rs))
        .then(a.query_fingerprint.cmp(&b.query_fingerprint))
        .then(a.reference_key.cmp(&b.reference_key))
}

/// `verify`: per query frame the best compatible vote, with strictly
/// increasing reference positions. Writes the chosen votes' indices to
/// `chosen` when given.
fn verify(hits: &[Hit], m: Model, mut chosen: Option<&mut Vec<usize>>) -> Support {
    let mut s = Support::default();
    let mut prev = 0u32;
    if let Some(c) = chosen.as_deref_mut() {
        c.clear();
    }
    let n = hits.len();
    let mut i = 0;
    while i < n {
        let mut pick = None;
        let mut best = f64::INFINITY;
        let q = hits[i].q;
        let prediction = m.a * f64::from(q) + m.b;
        loop {
            let h = &hits[i];
            let index = i;
            i += 1;
            'vote: {
                if s.n != 0 && h.r <= prev {
                    break 'vote;
                }
                let dt = f64::from(h.r) - prediction;
                if dt.abs() > 4.0
                    || (dt + f64::from(h.rm) - m.a * f64::from(h.qm)).abs() > 5.0
                    || (dt + f64::from(h.rs) - m.a * f64::from(h.qs)).abs() > 5.0
                {
                    break 'vote;
                }
                if h.k.iter().any(|&k| (f64::from(k) - m.k).abs() > 1.5) {
                    break 'vote;
                }
                let error = dt.abs() + (pitch(h) - m.k).abs();
                if error < best {
                    best = error;
                    pick = Some(index);
                }
            }
            if i >= n || hits[i].q != q {
                break;
            }
        }
        let Some(p) = pick else { continue };
        if let Some(c) = chosen.as_deref_mut() {
            c.push(p);
        }
        if s.n == 0 {
            s.first = q;
        }
        s.last = q;
        s.error += best;
        prev = hits[p].r;
        s.n += 1;
    }
    s
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let n = v.len();
    (v[n / 2] + v[(n - 1) / 2]) * 0.5
}

/// `refine`: a Huber-weighted least-squares fit in local coordinates.
fn refine(hits: &[Hit], chosen: &[usize], m: Model, affine: bool) -> Model {
    let (mut sw, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let q0 = f64::from(hits[chosen[0]].q);
    let r0 = f64::from(hits[chosen[0]].r);
    let mut k = Vec::with_capacity(chosen.len());
    for &c in chosen {
        let h = &hits[c];
        let x = f64::from(h.q) - q0;
        let y = f64::from(h.r) - r0;
        let residual = (f64::from(h.r) - (m.a * f64::from(h.q) + m.b)).abs();
        let w = if residual <= 1.0 { 1.0 } else { 1.0 / residual };
        sw += w;
        sx += w * x;
        sy += w * y;
        sxx += w * x * x;
        sxy += w * x * y;
        k.push(pitch(h));
    }
    let mut m = m;
    let denom = sw * sxx - sx * sx;
    if affine && denom > 0.0 {
        let a = (sw * sxy - sx * sy) / denom;
        if (0.87..=1.13).contains(&a) {
            m.a = a;
        }
    }
    m.b = r0 - m.a * q0 + (sy - m.a * sx) / sw;
    m.k = median(&mut k);
    m
}

fn consider(v: &[Hit], trial: Model, model: &mut Model, best: &mut Support) {
    let s = verify(v, trial, None);
    if s.n > best.n || (s.n == best.n && s.error < best.error) {
        *best = s;
        *model = trial;
    }
}

fn through_pair(h: &Hit, other: &Hit) -> Option<Model> {
    let dt = f64::from(other.q) - f64::from(h.q);
    if too_close(dt) || !similar_pitch(pitch(other), pitch(h)) {
        return None;
    }
    let a = (f64::from(other.r) - f64::from(h.r)) / dt;
    (0.87..=1.13).contains(&a).then(|| Model {
        a,
        b: f64::from(h.r) - a * f64::from(h.q),
        k: (pitch(h) + pitch(other)) / 2.0,
    })
}

fn best_trial(v: &[Hit], nanchors: usize, affine: bool) -> (Model, Support) {
    let n = v.len();
    let seeds = n.min(MAX_TRIALS);
    let mut best = Support::default();
    let mut m = Model {
        a: 1.0,
        b: 0.0,
        k: 0.0,
    };
    for i in 0..seeds {
        let h = &v[i * n / seeds];
        let trial = Model {
            a: 1.0,
            b: f64::from(h.r) - f64::from(h.q),
            k: pitch(h),
        };
        consider(v, trial, &mut m, &mut best);
        let other = match i {
            0 => n - 1,
            _ => ((i * 97 + seeds / 2) % seeds) * n / seeds,
        };
        if let Some(trial) = through_pair(h, &v[other]).filter(|_| affine) {
            consider(v, trial, &mut m, &mut best);
        }
        if best.n == nanchors && best.error == 0.0 {
            break;
        }
    }
    (m, best)
}

/// `vote_offsets`: coarse offset votes over a bounded set of slopes.
fn vote_offsets(v: &[Hit], model: &mut Model, best: &mut Support) {
    #[derive(Clone, Copy, Default)]
    struct Vote {
        cell: i64,
        last: u32,
        generation: u16,
        count: u16,
    }
    let mut votes = vec![Vote::default(); 4096];
    // Generations 1 to 105 tag the slopes' votes (C: step + 53).
    for (step, generation) in (-52i32..=52).zip(1u16..) {
        let slope = 1.0 + f64::from(step) / 400.0;
        let mut maximum = 0u16;
        let mut trial = Model::default();
        for h in v {
            let offset = f64::from(h.r) - slope * f64::from(h.q);
            let cell = libm::floor(offset / 8.0) as i64;
            let slot = ((cell as u64).wrapping_mul(11_400_714_819_323_198_485) >> 52) as usize;
            let vote = &mut votes[slot];
            if vote.generation != generation || vote.count == 0 {
                *vote = Vote {
                    cell,
                    last: h.q,
                    generation,
                    count: 1,
                };
            } else if vote.cell != cell {
                vote.count -= 1;
                continue;
            } else if vote.last != h.q {
                vote.last = h.q;
                vote.count += 1;
            }
            if vote.count > maximum {
                maximum = vote.count;
                trial = Model {
                    a: slope,
                    b: offset,
                    k: pitch(h),
                };
            }
        }
        if maximum < 3 {
            continue;
        }
        consider(v, trial, model, best);
    }
}

/// Whether two votes are too close in time for their time factor to mean
/// much. Pairs 16 hops apart within the 0.87..=1.13 time factors stay
/// within the 4-hop vote tolerance of the trial through either vote alone,
/// so which side of 16 counts doesn't change a fit the tests can see.
fn too_close(dt: f64) -> bool {
    dt.abs() < 16.0
}

/// Whether two votes' pitches (means of three bins) are close enough for a
/// pair trial. Their difference is a multiple of 1/3, never exactly 1.5, so
/// `>` and `>=` don't differ there.
fn similar_pitch(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.5
}

/// Whether a fit of `n` votes whose best trial covers fewer than half of
/// `nanchors` anchors gets the offset vote.
fn needs_offset_votes(n: usize, best: usize, nanchors: usize) -> bool {
    n > 32 && best * 2 < nanchors
}

/// An affine refit that lost votes is kept only when it keeps at least six,
/// loses at most one and improves the error by more than 5.5.
fn refit_too_weak(updated: Support, s: Support) -> bool {
    updated.n < 6 || updated.n + 1 < s.n || updated.error + 5.5 >= s.error
}

/// Higher score, then more votes, then the lower id (scores are never NaN).
fn better(a: &AlignmentResult, b: &AlignmentResult) -> bool {
    a.score
        .partial_cmp(&b.score)
        .unwrap_or(Ordering::Equal)
        .then(a.count.cmp(&b.count))
        .then(b.id.cmp(&a.id))
        .is_gt()
}

#[derive(Clone, Copy, Default)]
struct HopCount {
    last: u16,
    count: u16,
}

impl HopCount {
    fn add(&mut self, hop: u16) {
        if self.count == 0 || self.last != hop {
            self.last = hop;
            self.count = self.count.wrapping_add(1);
        }
    }
}

/// `vote_cell`: one of two staggered 32-hop offset cells.
fn vote_cell(h: &Hit, stagger: u32) -> usize {
    let offset = h.r.wrapping_sub(h.q).wrapping_add(stagger);
    ((h.id.wrapping_mul(2_654_435_761) ^ (offset >> 5).wrapping_mul(2_246_822_519)) >> 14) as usize
}

struct Search {
    frame: u32,
    q: Triplet,
    first: i32,
    last: i32,
    low_band: i32,
    high_band: i32,
}

impl Alignment {
    /// `olaf_alignment_new`: `search_range` is the time radius of
    /// conventional hashes, in hops.
    #[must_use]
    pub fn new(strategy: i32, bands: i32, search_range: i32) -> Option<Alignment> {
        if !valid_strategy(strategy, bands) || search_range < 0 {
            return None;
        }
        Some(Alignment {
            strategy,
            bands,
            range: search_range,
            query_fingerprint: 0,
            start: 0,
            size: 0,
            compact_after: 0,
            lookup: Lookup::Broad,
            anchors: Vec::with_capacity(HISTORY as usize),
            stats: AlignmentStats::default(),
            bucket: vec![DbHit::default(); MAX_BUCKET],
            history: vec![Hit::default(); MAX_HITS],
        })
    }

    /// `olaf_alignment_set_lookup`: before the first key, invariant
    /// triplets only.
    pub fn set_lookup(&mut self, lookup: Lookup) -> bool {
        if !self.anchors.is_empty() || self.strategy != INVARIANT {
            return false;
        }
        self.lookup = lookup;
        true
    }

    /// The retrieval counters.
    #[must_use]
    pub fn stats(&self) -> AlignmentStats {
        self.stats
    }

    fn hit(&self, i: usize) -> &Hit {
        &self.history[(self.start + i) % MAX_HITS]
    }

    fn compact_history(&mut self) {
        let mut cells = vec![HopCount::default(); 1 << 18];
        for i in 0..self.size {
            let h = *self.hit(i);
            for shift in [0, 16] {
                cells[vote_cell(&h, shift)].add(h.q as u16);
            }
        }
        let mut kept = 0;
        for i in 0..self.size {
            let h = *self.hit(i);
            if cells[vote_cell(&h, 0)].count >= 6 || cells[vote_cell(&h, 16)].count >= 6 {
                self.history[(self.start + kept) % MAX_HITS] = h;
                kept += 1;
            }
        }
        self.stats.dropped_hits += (self.size - kept) as u64;
        self.size = kept;
    }

    fn band_radius(&self) -> i32 {
        (0.18 * f64::from(self.bands) + 1.0) as i32
    }

    fn scan(
        &mut self,
        db: &mut dyn RangeIndex,
        frame: u32,
        lo: u64,
        hi: u64,
        q: Option<&Triplet>,
    ) -> bool {
        let Some(n) = (if lo > hi {
            Some(0)
        } else {
            db.range(lo, hi, &mut self.bucket)
        }) else {
            self.stats.scans += 1;
            return false;
        };
        self.stats.scans += 1;
        if n > MAX_BUCKET {
            self.stats.suppressed_ranges += 1;
            return true;
        }
        self.stats.hits += n as u64;
        (0..n).all(|i| self.record(self.bucket[i], frame, q))
    }

    fn record(&mut self, item: DbHit, frame: u32, q: Option<&Triplet>) -> bool {
        let mut h = Hit {
            id: item.value as u32,
            q: frame,
            r: (item.value >> 32) as u32,
            query_fingerprint: self.query_fingerprint,
            reference_key: item.key,
            ..Hit::default()
        };
        if let Some(q) = q {
            let Some(r) = Triplet::decode(item.key) else {
                return false;
            };
            if (q.a - r.a).abs() > self.band_radius()
                || f64::from((q.span - r.span).abs()) > 0.13 * f64::from(q.span) + 5.0
            {
                return true;
            }
            h.k = [(q.a - r.a) as i16, (q.b - r.b) as i16, (q.c - r.c) as i16];
            h.qm = q.middle as i16;
            h.rm = r.middle as i16;
            h.qs = q.span as i16;
            h.rs = r.span as i16;
            if self.size == MAX_HITS && u64::from(frame) >= self.compact_after {
                self.compact_history();
                self.compact_after = u64::from(frame) + 32;
            }
        }
        if self.size == MAX_HITS {
            self.start = (self.start + 1) % MAX_HITS;
            self.stats.dropped_hits += 1;
            self.size -= 1;
        }
        let at = (self.start + self.size) % MAX_HITS;
        self.history[at] = h;
        self.size += 1;
        true
    }

    fn scan_ratios(
        &mut self,
        db: &mut dyn RangeIndex,
        s: &Search,
        prefix: u64,
        mut ratios: RangeInclusive<i32>,
    ) -> bool {
        ratios.all(|ratio| {
            let cell = prefix | (ratio as u64) << 19;
            let lo = cell | (s.low_band as u64) << 10;
            let hi = cell | (s.high_band as u64) << 10 | MAX_SPAN as u64;
            self.scan(db, s.frame, lo, hi, Some(&s.q))
        })
    }

    fn scan_bounded(&mut self, db: &mut dyn RangeIndex, s: &Search, prefix: u64, r: i32) -> bool {
        let mut budget = 21 - (s.last - s.first + 1);
        let bands = s.high_band - s.low_band + 1;
        let tolerance = (13 * s.q.span) / 100 + 5;
        let lo = (s.q.span - tolerance).max(1);
        let hi = (s.q.span + tolerance).min(MAX_SPAN);
        for ratio in [r, r - 1, r + 1] {
            if ratio < s.first || ratio > s.last {
                continue;
            }
            let rejected = self.stats.suppressed_ranges;
            if !self.scan_ratios(db, s, prefix, ratio..=ratio) {
                return false;
            }
            if self.stats.suppressed_ranges == rejected || budget < bands {
                continue;
            }
            budget -= bands;
            let row = prefix | (ratio as u64) << 19;
            let scanned = (s.low_band..=s.high_band).all(|band| {
                let cell = row | (band as u64) << 10;
                self.scan(db, s.frame, cell | lo as u64, cell | hi as u64, Some(&s.q))
            });
            if !scanned {
                return false;
            }
        }
        true
    }

    fn scan_neighbours(
        &mut self,
        db: &mut dyn RangeIndex,
        s: &Search,
        key: u64,
        adaptive: bool,
    ) -> bool {
        let d0 = (key >> 37) as i32;
        let e0 = ((key >> 26) & 2047) as i32;
        let mut shapes = (d0 - 1..=d0 + 1)
            .filter(|d| (1..=1023).contains(d))
            .flat_map(|d| (e0 - 2..=e0 + 2).map(move |e| (d, e)))
            .filter(|(d, e)| (2..=2046).contains(e) && (d + e) % 2 != 1);
        shapes.all(|(d, e)| {
            let prefix = (d as u64) << 37 | (e as u64) << 26;
            if self.lookup == Lookup::Broad {
                let lo = prefix | (s.first as u64) << 19;
                let hi = prefix | (s.last as u64) << 19 | 0x7ffff;
                return self.scan(db, s.frame, lo, hi, Some(&s.q));
            }
            (adaptive && (d, e) == (d0, e0)) || self.scan_ratios(db, s, prefix, s.first..=s.last)
        })
    }

    /// `olaf_alignment_add_traced`: [`Alignment::add`], remembering
    /// `query_fingerprint` with each vote for [`Alignment::evidence`].
    pub fn add_traced(
        &mut self,
        db: &mut dyn RangeIndex,
        key: u64,
        frame: u32,
        query_fingerprint: u32,
    ) -> bool {
        self.query_fingerprint = query_fingerprint;
        self.add(db, key, frame)
    }

    /// `olaf_alignment_add`: look up one key of an anchor, in hop order.
    pub fn add(&mut self, db: &mut dyn RangeIndex, key: u64, frame: u32) -> bool {
        if self.anchors.last().is_some_and(|&a| a > frame) {
            return false;
        }
        if self.anchors.last() != Some(&frame) {
            let aged = self
                .anchors
                .iter()
                .take_while(|&&a| frame - a >= HISTORY)
                .count();
            self.anchors.drain(..aged);
            self.anchors.push(frame);
            while self.size != 0 && frame - self.history[self.start].q >= HISTORY {
                self.start = (self.start + 1) % MAX_HITS;
                self.size -= 1;
            }
        }
        if self.strategy != INVARIANT {
            let mask: u64 = if self.strategy == PAIR { 1023 } else { 63 };
            let dt = key & mask;
            let radius = self.range as u64;
            return self.scan(
                db,
                frame,
                key - dt.min(radius),
                key + (mask - dt).min(radius),
                None,
            );
        }
        let Some(q) = Triplet::decode(key) else {
            return false;
        };
        self.add_triplet(db, key, frame, q)
    }

    fn add_triplet(&mut self, db: &mut dyn RangeIndex, key: u64, frame: u32, q: Triplet) -> bool {
        let r = ((key >> 19) & 127) as i32;
        let adaptive = matches!(self.lookup, Lookup::Adaptive | Lookup::Bounded);
        let selective = self.lookup == Lookup::RatioWindow || adaptive;
        let dr = if selective {
            1
        } else if self.lookup == Lookup::ExactGeometry {
            0
        } else {
            2
        };
        let radius = self.band_radius();
        let s = Search {
            frame,
            first: (r - dr).max(0),
            last: (r + dr).min(64),
            low_band: (q.a - radius).max(0),
            high_band: (q.a + radius).min(MAX_BIN),
            q,
        };
        if selective || self.lookup == Lookup::ExactGeometry {
            let before = self.stats;
            let prefix = (key >> 26) << 26;
            let scanned = if self.lookup == Lookup::Bounded {
                self.scan_bounded(db, &s, prefix, r)
            } else {
                self.scan_ratios(db, &s, prefix, s.first..=s.last)
            };
            if !scanned {
                return false;
            }
            if !adaptive
                || self.stats.hits - before.hits >= SPARSE_LIMIT
                || self.stats.suppressed_ranges != before.suppressed_ranges
            {
                return true;
            }
        }
        self.scan_neighbours(db, &s, key, adaptive)
    }

    /// `fit`: the best model for the sorted votes of one recording.
    fn fit(&self, v: &[Hit]) -> AlignmentResult {
        let n = v.len();
        let nanchors = self.anchors.len();
        let affine = self.strategy == INVARIANT;
        let (mut m, mut best) = best_trial(v, nanchors, affine);
        if affine && needs_offset_votes(n, best.n, nanchors) {
            vote_offsets(v, &mut m, &mut best);
        }
        let mut chosen = Vec::new();
        for _ in 0..3 {
            let s = verify(v, m, Some(&mut chosen));
            if s.n == 0 {
                break;
            }
            let next = refine(v, &chosen, m, affine);
            let updated = verify(v, next, None);
            if updated.n < s.n && (!affine || refit_too_weak(updated, s)) {
                break;
            }
            m = next;
        }
        let best = verify(v, m, Some(&mut chosen));
        if best.n == 0 {
            return AlignmentResult::default();
        }
        let mut errors: Vec<f64> = chosen
            .iter()
            .map(|&c| (f64::from(v[c].r) - (m.a * f64::from(v[c].q) + m.b)).abs())
            .collect();
        let et = median(&mut errors);
        let mut errors: Vec<f64> = chosen.iter().map(|&c| (pitch(&v[c]) - m.k).abs()).collect();
        let ef = median(&mut errors);
        let span = f64::from(self.anchors[nanchors - 1] - self.anchors[0]) + 1.0;
        let coverage = (f64::from(best.last - best.first) + 1.0) / span;
        let score = best.n as f64 / nanchors as f64
            * crate::gbr::m::sqrt(coverage)
            * crate::gbr::m::exp(-et / 4.0 - ef);
        AlignmentResult {
            id: v[0].id,
            count: best.n as u32,
            query_start: best.first,
            query_stop: best.last,
            time_factor: m.a,
            pitch_factor: crate::gbr::m::exp2(m.k / f64::from(self.bands)),
            offset: m.b,
            coverage,
            score: if affine { score } else { best.n as f64 },
            ..AlignmentResult::default()
        }
    }

    /// `check_repeat`: a disjoint refit of the remaining votes, flagging a
    /// comparable alignment elsewhere in the same recording.
    fn check_repeat(&self, v: &mut [Hit], primary: &mut AlignmentResult, step: f64, minimum: u32) {
        // C first skips the refit when too few votes or anchors remain. The
        // refit's own count and score (at most anchors / all anchors) reject
        // those cases too, so only the result's count is checked up front.
        if self.strategy != INVARIANT || primary.count < minimum {
            return;
        }
        let mut kept = 0;
        for i in 0..v.len() {
            let prediction = primary.time_factor * f64::from(v[i].q) + primary.offset;
            if (f64::from(v[i].r) - prediction).abs() <= 4.0 {
                continue;
            }
            v[kept] = v[i];
            kept += 1;
        }
        if kept == 0 {
            return;
        }
        let cutoff = 0.90 * primary.score;
        let other = self.fit(&v[..kept]);
        if other.count < minimum || other.score < cutoff {
            return;
        }
        let start = f64::from(primary.query_start).max(f64::from(other.query_start));
        let stop = f64::from(primary.query_stop).min(f64::from(other.query_stop));
        if start >= stop {
            return;
        }
        let midpoint = (start + stop) * 0.5;
        let delta =
            (primary.time_factor - other.time_factor) * midpoint + primary.offset - other.offset;
        if delta.abs() * step <= 0.128 {
            return;
        }
        primary.ambiguous = true;
        primary.alternative_offset = other.offset;
        primary.alternative_score = other.score;
    }

    fn sorted_history(&self) -> Vec<Hit> {
        let mut v: Vec<Hit> = (0..self.size).map(|i| *self.hit(i)).collect();
        v.sort_unstable_by(order_hits);
        v
    }

    /// `olaf_alignment_results`: with 8 ms hops and six anchors.
    pub fn results(&mut self, out: &mut [AlignmentResult]) -> usize {
        self.results_timed(out, 0.008, 6)
    }

    /// `olaf_alignment_results_timed`: the best alignments, best first,
    /// with repeated passages checked at `step` seconds per hop and
    /// `minimum` anchors. Returns how many were written to `out`.
    pub fn results_timed(&mut self, out: &mut [AlignmentResult], step: f64, minimum: u32) -> usize {
        if !step.is_finite() || step <= 0.0 {
            return 0;
        }
        let minimum = minimum.max(3);
        let cap = out.len();
        // An empty history yields nothing below without C's size check.
        if cap == 0 {
            return 0;
        }
        let mut v = self.sorted_history();
        let mut count = 0;
        for votes in v.chunk_by_mut(|a, b| a.id == b.id) {
            let mut r = self.fit(votes);
            let pos = out[..count]
                .iter()
                .rposition(|o| !better(&r, o))
                .map_or(0, |p| p + 1);
            if r.count == 0 || pos == cap {
                continue;
            }
            self.check_repeat(votes, &mut r, step, minimum);
            count = cap.min(count + 1);
            out.copy_within(pos..count - 1, pos + 1);
            out[pos] = r;
        }
        count
    }

    /// `olaf_alignment_evidence`: replay the votes behind `r`, the primary
    /// fit, as `(query_fingerprint, reference_key, reference_frame)`.
    pub fn evidence(&self, r: &AlignmentResult, emit: &mut dyn FnMut(u32, u64, u32)) {
        if self.size == 0 {
            return;
        }
        let mut hits: Vec<Hit> = (0..self.size)
            .map(|i| *self.hit(i))
            .filter(|h| h.id == r.id)
            .collect();
        hits.sort_unstable_by(order_hits);
        let k =
            crate::gbr::m::round(6.0 * crate::gbr::m::log2(r.pitch_factor) * f64::from(self.bands))
                / 6.0;
        let model = Model {
            a: r.time_factor,
            b: r.offset,
            k,
        };
        let mut chosen = Vec::new();
        verify(&hits, model, Some(&mut chosen));
        for &c in &chosen {
            let h = &hits[c];
            emit(h.query_fingerprint, h.reference_key, h.r);
        }
    }
}

#[cfg(test)]
mod cases;
#[cfg(test)]
mod upstream_tests;

#[cfg(test)]
#[allow(clippy::float_cmp, reason = "exact expected values")]
mod tests {
    use super::*;

    fn vote(q: u32, r: u32, k: i16) -> Hit {
        Hit {
            id: 1,
            q,
            r,
            k: [k; 3],
            qm: 0,
            rm: 0,
            qs: 0,
            rs: 0,
            query_fingerprint: 0,
            reference_key: 0,
        }
    }

    fn aligner(anchors: &[u32]) -> Alignment {
        let mut a = Alignment::new(INVARIANT, 48, 50).unwrap();
        a.anchors = anchors.to_vec();
        a
    }

    #[test]
    fn fit_allows_time_factors_up_to_the_limits() {
        crate::test_util::time_limited(|| {
            // Votes 100 hops apart on r = s q / 100 + 50: every pair has
            // exactly time factor s / 100. Past 0.87..=1.13 only single
            // votes fit.
            let a = aligner(&(0..10).map(|k| 100 * k).collect::<Vec<_>>());
            let line = |s: u32| {
                (0..10)
                    .map(|k| vote(100 * k, s * k + 50, 0))
                    .collect::<Vec<_>>()
            };
            assert_eq!(a.fit(&line(113)).count, 10);
            assert_eq!(a.fit(&line(114)).count, 1);
            assert_eq!(a.fit(&line(87)).count, 10);
            assert_eq!(a.fit(&line(86)).count, 1);
        });
    }

    #[test]
    fn fit_keeps_trying_until_a_trial_is_exact() {
        crate::test_util::time_limited(|| {
            let a = aligner(&(0..10).map(|k| 100 * k).collect::<Vec<_>>());
            let mut v: Vec<Hit> = (0..10).map(|k| vote(100 * k, 100 * k + 50, 0)).collect();
            v[0].r = 52;
            // The first trial (offset 52) covers every vote, but only the
            // exact one (offset 50) ends the search; the refit starts from it.
            let r = a.fit(&v);
            assert_eq!(r.count, 10);
            assert!((r.offset - 50.5206).abs() < 1e-4, "{}", r.offset);
        });
    }

    #[test]
    fn refits_and_pairs_use_cs_limits() {
        crate::test_util::time_limited(|| {
            assert!(too_close(15.9) && too_close(-15.9));
            assert!(!too_close(16.0) && !too_close(-16.0));
            let support = |n: usize, error: f64| Support {
                n,
                error,
                ..Support::default()
            };
            assert!(!refit_too_weak(support(6, 1.0), support(7, 7.0)));
            assert!(refit_too_weak(support(5, 1.0), support(6, 7.0)));
            assert!(refit_too_weak(support(6, 1.0), support(8, 7.0)));
            assert!(refit_too_weak(support(6, 1.5), support(7, 7.0)));
            assert!(needs_offset_votes(33, 4, 9) && !needs_offset_votes(32, 4, 9));
            assert!(!needs_offset_votes(33, 5, 10) && needs_offset_votes(33, 4, 10));
            assert!(similar_pitch(1.0, 2.0 + 1.0 / 3.0) && !similar_pitch(1.0, 2.0 + 2.0 / 3.0));
        });
    }

    #[test]
    fn fit_pairs_need_similar_pitch() {
        crate::test_util::time_limited(|| {
            let a = aligner(&[0, 100]);
            // Time factor 1.1 from votes 3 bands apart: no pair trial.
            assert_eq!(a.fit(&[vote(0, 50, 0), vote(100, 160, 3)]).count, 1);
            assert_eq!(a.fit(&[vote(0, 50, 0), vote(100, 160, 1)]).count, 2);
        });
    }

    #[test]
    fn votes_need_consistent_middle_and_side_points() {
        crate::test_util::time_limited(|| {
            let a = aligner(&[0, 100]);
            let mut far = vote(100, 150, 0);
            far.rm = 6;
            assert_eq!(a.fit(&[vote(0, 50, 0), far]).count, 1);
            far.rm = 5;
            assert_eq!(a.fit(&[vote(0, 50, 0), far]).count, 2);
            far.rm = 0;
            far.rs = 6;
            assert_eq!(a.fit(&[vote(0, 50, 0), far]).count, 1);
            far.rs = 5;
            assert_eq!(a.fit(&[vote(0, 50, 0), far]).count, 2);
        });
    }

    #[test]
    fn triplets_round_trip() {
        crate::test_util::time_limited(|| {
            let t = Triplet {
                a: 100,
                b: 130,
                c: 90,
                middle: 20,
                span: 50,
            };
            let key = t.encode().unwrap();
            let d = Triplet::decode(key).unwrap();
            // A middle ratio past 64/64 doesn't decode, whatever the span.
            assert!(Triplet::decode((key & !(127 << 19)) | 65 << 19).is_none());
            assert_eq!((d.a, d.b, d.c, d.span), (100, 130, 90, 50));
            assert_eq!(d.middle, 20);
            assert_eq!(key >> 47, 0);
            for bad in [
                Triplet { a: -1, ..t },
                Triplet { b: 512, ..t },
                Triplet { c: 600, ..t },
                Triplet { middle: 0, ..t },
                Triplet { middle: 50, ..t },
                Triplet {
                    span: 1024,
                    middle: 5,
                    ..t
                },
            ] {
                assert!(bad.encode().is_none(), "{bad:?}");
            }
            assert!(Triplet::decode(1 << 47).is_none());
            assert!(Triplet::decode(key ^ (1 << 26)).is_none(), "odd d + e");
            assert!(Triplet::decode((key & !(127 << 19)) | (65 << 19)).is_none());
            assert!(Triplet::decode((key & !1023) | 1).is_none());
            // Long spans may round the ratio onto an endpoint.
            let long = Triplet {
                a: 0,
                b: 5,
                c: 9,
                middle: 1,
                span: 1000,
            };
            assert_eq!(Triplet::decode(long.encode().unwrap()).unwrap().middle, 1);
            let high = Triplet {
                a: 0,
                b: 5,
                c: 9,
                middle: 999,
                span: 1000,
            };
            assert_eq!(Triplet::decode(high.encode().unwrap()).unwrap().middle, 999);
        });
    }

    #[test]
    fn offer_keeps_the_best_distinct_keys() {
        crate::test_util::time_limited(|| {
            let mut top = [Candidate::default(); 3];
            let c = |rank, key| Candidate {
                rank,
                key,
                middle: 0,
                end: 0,
            };
            offer(&mut top, c(1.0, 1));
            offer(&mut top, c(3.0, 2));
            offer(&mut top, c(2.0, 3));
            offer(&mut top, c(2.0, 4));
            assert_eq!(top.map(|t| t.key), [2, 3, 4]);
            offer(&mut top, c(5.0, 4));
            assert_eq!(top.map(|t| t.key), [4, 2, 3]);
            offer(&mut top, c(1.0, 2));
            assert_eq!(top.map(|t| t.key), [4, 2, 3]);
            offer(&mut top, c(0.5, 9));
            assert_eq!(top.map(|t| t.key), [4, 2, 3]);
        });
    }

    fn collect(g: &mut Geometry, peaks: &[(i64, i32, f32)]) -> Vec<(u64, u32, Vec<Point>)> {
        let mut out = Vec::new();
        let mut emit = |k: u64, f: u32, p: &[Point]| {
            out.push((k, f, p.to_vec()));
            true
        };
        for &(t, b, p) in peaks {
            assert!(g.peak(t, b, p, &mut emit));
        }
        assert!(g.flush(&mut emit));
        assert!(!g.flush(&mut emit));
        out
    }

    #[test]
    fn pairs_and_triplets_follow_the_layouts() {
        crate::test_util::time_limited(|| {
            let peaks = [
                (0, 10, 1.0),
                (5, 20, 2.0),
                (12, 15, 3.0),
                (12, 15, 9.0),
                (100, 30, 1.0),
            ];
            let pairs = collect(&mut Geometry::new(PAIR, 24).unwrap(), &peaks);
            // Keys printed by the C build for the same peaks.
            assert_eq!(
                pairs.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>(),
                [(11_015_180, 0), (11_020_293, 0), (21_490_695, 5)]
            );
            assert_eq!(
                pairs[0].2,
                vec![Point { frame: 0, bin: 10 }, Point { frame: 12, bin: 15 }]
            );
            let triplets = collect(&mut Geometry::new(TRIPLET, 24).unwrap(), &peaks);
            assert_eq!(triplets.len(), 1);
            assert_eq!((triplets[0].0, triplets[0].1), (276_914_572, 0));
            assert_eq!(triplets[0].2.len(), 3);
            let invariant = collect(&mut Geometry::invariant(24, 2).unwrap(), &peaks);
            assert_eq!(invariant[0].0, 71_125_679_220_748);
            let t = Triplet::decode(invariant[0].0).unwrap();
            assert_eq!((t.a, t.b, t.c, t.middle, t.span), (10, 20, 15, 5, 12));
            assert!(Geometry::invariant(24, 0).is_none());
            assert!(Geometry::invariant(24, 11).is_none());
            assert!(Geometry::new(5, 24).is_none());
            assert!(Geometry::new(PAIR, 0).is_none());
        });
    }

    #[test]
    fn peaks_are_validated() {
        crate::test_util::time_limited(|| {
            let mut g = Geometry::new(PAIR, 24).unwrap();
            let mut emit = |_: u64, _: u32, _: &[Point]| true;
            assert!(!g.peak(-1, 1, 1.0, &mut emit));
            assert!(!g.peak(1 << 33, 1, 1.0, &mut emit));
            assert!(!g.peak(i64::from(u32::MAX) + 1, 1, 1.0, &mut emit));
            let mut last = Geometry::new(PAIR, 24).unwrap();
            assert!(last.peak(i64::from(u32::MAX), 1, 1.0, &mut emit));
            assert!(!g.peak(0, 512, 1.0, &mut emit));
            assert!(!g.peak(0, 1, 0.0, &mut emit));
            assert!(!g.peak(0, 1, f32::NAN, &mut emit));
            assert!(g.peak(5, 1, 1.0, &mut emit));
            assert!(!g.peak(4, 1, 1.0, &mut emit));
            for bin in 0..511 {
                assert!(g.peak(6, bin, 1.0, &mut emit));
            }
            assert!(!g.peak(6, 511, 1.0, &mut emit), "at most 512 pending peaks");
            let mut g = Geometry::new(PAIR, 24).unwrap();
            assert!(g.peak(0, 10, 1.0, &mut emit) && g.peak(12, 15, 1.0, &mut emit));
            let mut stop = |_: u64, _: u32, _: &[Point]| false;
            assert!(!g.peak(200, 1, 1.0, &mut stop));
            assert!(!g.peak(201, 1, 1.0, &mut emit), "closed");
        });
    }

    /// An in-memory index for tests.
    struct Table(Vec<DbHit>);
    impl RangeIndex for Table {
        fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize> {
            let hits = self.0.iter().filter(|h| h.key >= lo && h.key <= hi);
            let hits: Vec<DbHit> = hits.take(out.len() + 1).copied().collect();
            let kept = hits.len().min(out.len());
            out[..kept].copy_from_slice(&hits[..kept]);
            Some(hits.len())
        }
    }

    fn reference(strategy: i32, keys: &[(u64, u32)], id: u32) -> Table {
        let _ = strategy;
        let mut t: Vec<DbHit> = keys
            .iter()
            .map(|&(k, f)| DbHit {
                key: k,
                value: u64::from(f) << 32 | u64::from(id),
            })
            .collect();
        t.sort_by_key(|h| (h.key, h.value));
        Table(t)
    }

    type Keys = Vec<(u64, u32)>;

    fn synthetic(strategy: i32, stretch: f64, shift: i32, offset: u32) -> (Keys, Keys) {
        let mut seed = 12345u32;
        let mut peaks = Vec::new();
        for t in 0..600i64 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if seed >> 28 < 6 {
                peaks.push((
                    t,
                    40 + (seed >> 8) as i32 % 120,
                    1.0 + (seed >> 20) as f32 % 7.0,
                ));
            }
        }
        (
            index(strategy, &peaks, 1.0, 0, offset),
            index(strategy, &peaks, stretch, shift, 0),
        )
    }

    fn index(strategy: i32, peaks: &[(i64, i32, f32)], s: f64, k: i32, off: u32) -> Keys {
        let mut g = if strategy == INVARIANT {
            Geometry::invariant(36, 5).unwrap()
        } else {
            Geometry::new(strategy, 24).unwrap()
        };
        let mut out = Vec::new();
        let mut last = -1i64;
        let mut emit = |key: u64, f: u32, _: &[Point]| {
            out.push((key, f));
            true
        };
        for &(t, b, p) in peaks {
            let tt = (t as f64 * s).round() as i64 + i64::from(off);
            if tt < last {
                continue;
            }
            last = tt;
            assert!(g.peak(tt, b + k, p, &mut emit));
        }
        assert!(g.flush(&mut emit));
        out
    }

    #[test]
    fn aligns_a_stretched_and_shifted_query() {
        crate::test_util::time_limited(|| {
            for (strategy, stretch, shift) in [
                (INVARIANT, 1.05, 2),
                (INVARIANT, 1.0, 0),
                (TRIPLET, 1.0, 0),
                (PAIR, 1.0, 0),
            ] {
                let (refs, query) = synthetic(strategy, stretch, shift, 1000);
                let mut db = reference(strategy, &refs, 7);
                let lookups = LOOKUPS
                    .iter()
                    .take_while(|&&l| l == Lookup::Broad || strategy == INVARIANT);
                lookups.for_each(|&l| aligns(&mut db, &query, (strategy, stretch, shift), l));
            }
        });
    }

    const LOOKUPS: [Lookup; 6] = [
        Lookup::Broad,
        Lookup::Adaptive,
        Lookup::Bounded,
        Lookup::ExactGeometry,
        Lookup::RatioWindow,
        Lookup::AnchorWindow,
    ];

    fn aligns(
        db: &mut Table,
        query: &[(u64, u32)],
        (strategy, stretch, shift): (i32, f64, i32),
        lookup: Lookup,
    ) {
        let mut a =
            Alignment::new(strategy, if strategy == INVARIANT { 36 } else { 24 }, 5).unwrap();
        if strategy == INVARIANT {
            assert!(a.set_lookup(lookup));
        } else {
            assert!(!a.set_lookup(lookup));
        }
        for (i, &(k, f)) in query.iter().enumerate() {
            assert!(a.add_traced(db, k, f, i as u32));
        }
        let mut out = [AlignmentResult::default(); 3];
        let n = a.results(&mut out);
        assert_eq!(n, 1, "{strategy} {lookup:?}");
        let r = out[0];
        assert_eq!(r.id, 7);
        assert!(r.count > 20, "{strategy} {lookup:?} {r:?}");
        assert!(
            (r.offset - 1000.0).abs() < 8.0,
            "{strategy} {lookup:?} {r:?}"
        );
        assert!((r.time_factor - 1.0 / stretch).abs() < 0.01, "{r:?}");
        if strategy == INVARIANT {
            assert!(
                (r.pitch_factor - (f64::from(shift) / 36.0).exp2()).abs() < 1e-9,
                "{r:?}"
            );
        }
        let mut votes = 0;
        a.evidence(&r, &mut |_, _, _| votes += 1);
        assert_eq!(votes, r.count, "{strategy} {lookup:?}");
        assert!(a.stats().scans > 0 && a.stats().hits > 0);
    }

    #[test]
    fn alignment_rejects_bad_input() {
        crate::test_util::time_limited(|| {
            assert!(Alignment::new(1, 24, 5).is_none());
            assert!(Alignment::new(PAIR, 24, -1).is_none());
            let mut db = Table(Vec::new());
            let mut a = Alignment::new(INVARIANT, 36, 5).unwrap();
            assert!(a.add(
                &mut db,
                Triplet {
                    a: 1,
                    b: 2,
                    c: 3,
                    middle: 4,
                    span: 9
                }
                .encode()
                .unwrap(),
                10
            ));
            assert!(!a.set_lookup(Lookup::Adaptive), "after the first key");
            assert!(!a.add(&mut db, 0, 11), "invalid triplet");
            assert!(!a.add(&mut db, 0, 9), "out of order");
            let mut out = [AlignmentResult::default(); 2];
            assert_eq!(a.results(&mut out), 0);
            assert_eq!(a.results_timed(&mut out, 0.0, 6), 0);
            assert_eq!(a.results_timed(&mut out, f64::NAN, 6), 0);
            assert_eq!(a.results_timed(&mut [], 0.008, 6), 0);
        });
    }

    #[test]
    fn medians_and_ordering() {
        crate::test_util::time_limited(|| {
            assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
            assert_eq!(median(&mut [4.0, 1.0, 2.0, 3.0]), 2.5);
            let a = AlignmentResult {
                score: 2.0,
                count: 1,
                id: 5,
                ..AlignmentResult::default()
            };
            let b = AlignmentResult {
                score: 1.0,
                count: 9,
                id: 1,
                ..AlignmentResult::default()
            };
            assert!(better(&a, &b) && !better(&b, &a));
            let c = AlignmentResult {
                score: 2.0,
                count: 2,
                id: 9,
                ..a
            };
            assert!(better(&c, &a));
            let d = AlignmentResult { id: 4, ..a };
            assert!(better(&d, &a));
        });
    }
}
