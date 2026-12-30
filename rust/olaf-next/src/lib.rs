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

//! The Olaf port that is optimized as far as it goes. It recognises one
//! recording in live audio as early as the evidence allows, and may differ
//! from Olaf wherever that helps; `rust/olaf` is the port that doesn't.
//!
//! [`olaf::listener::Listener`] follows the C code: it collects 30 peaks,
//! combines them into at most 30 fingerprints and reports once a second.
//! [`Matcher`] hashes pairs the same way ([`olaf::fp_extractor::hash`]) but
//! looks every pair of peaks up as soon as its second peak is found, leaves
//! no pair out and reports at the first audio block with enough evidence.
//! Each hit counts for how unlikely it is by chance: hits on a hash the
//! recording has often say little.
//!
//! The recording is stored as its peaks ([`pack_peaks`]), and
//! [`Matcher::new`] builds the index of pairs from them. `examples/bench.rs`
//! chose the settings and measures them.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::{collections::VecDeque, vec, vec::Vec};

use olaf::block_spectrum::{BlockSpectrum, Front, BLOCK};
use olaf::config::Config;
use olaf::ep_extractor::{EventPoint, BINS};
use olaf::features::Extractor;
use olaf::fp_extractor::{hash, Fingerprint};
use olaf::listener::Block;
use olaf::matcher::Match;
use olaf::mem::{try_pack, unpack};

trait ToF32 {
    fn to_f32(self) -> f32;
}

impl ToF32 for i32 {
    #[expect(clippy::cast_precision_loss, reason = "counts and hops below 2^24")]
    fn to_f32(self) -> f32 {
        self as f32
    }
}

impl ToF32 for usize {
    #[expect(clippy::cast_precision_loss, reason = "counts below 2^24")]
    fn to_f32(self) -> f32 {
        self as f32
    }
}

#[expect(clippy::cast_possible_truncation, reason = "saturates")]
fn to_i32(value: f32) -> i32 {
    value as i32
}

const HOP: usize = 256;
const PEAK_FILTER_HOPS: i32 = 4;
const MAX_PAIR_HOPS: i32 = 17;
const MAX_PAIR_BINS: i32 = 128;
const MAX_HITS_PER_PAIR: usize = 50;
const WINDOW_HOPS: i32 = 190;
const REPORT_HOPS: i32 = 62;
const SECONDS_PER_HOP: f32 = 256.0 / 16000.0;

const NAT: f32 = 1024.0;
const EVIDENCE_TO_MATCH: f32 = 60.0 * NAT;
const EVIDENCE_TO_FOLLOW: f32 = 15.0 * NAT;
const PAIR_SURVIVES_NOISE: f32 = 0.4;
const TIMES_CHANCE: f32 = 8.0;
const TIMES_RUNNER_UP: f32 = 1.5;
const SAME_OFFSET_HOPS: usize = 8;
const MIN_PEAKS: usize = 6;

fn settings() -> Config {
    let mut c = Config::esp_32();
    c.filter_size_time = PEAK_FILTER_HOPS;
    c.half_filter_size_time = PEAK_FILTER_HOPS / 2;
    c
}

struct PeakStream {
    front: Front,
    extractor: Extractor,
    hops: i32,
}

impl PeakStream {
    fn new() -> PeakStream {
        PeakStream {
            front: Front::new(HOP).expect("a 1024-point FFT exists"),
            extractor: Extractor::new(&settings()),
            hops: 0,
        }
    }

    fn push(&mut self, samples: &[f32], mut on_block: impl FnMut(i32, &Block<'_>)) {
        let mut rest = samples;
        while !rest.is_empty() {
            let taken = self.front.fill(rest, ());
            rest = &rest[taken..];
            if !self.front.is_full() {
                return;
            }
            self.front.power(self.extractor.spectrum_mut());
            self.front.advance();
            self.extractor.event_points.clear();
            self.extractor.extract(self.hops);
            on_block(
                self.hops,
                &Block {
                    index: self.hops.cast_unsigned() as usize,
                    magnitudes: self.extractor.magnitudes(),
                    peaks: &self.extractor.event_points,
                },
            );
            self.hops += 1;
        }
    }
}

const BIN_BITS: u32 = BINS.trailing_zeros();

fn pack_peak(p: &EventPoint) -> u32 {
    (p.time_index.cast_unsigned() << BIN_BITS) | p.frequency_bin.cast_unsigned()
}

fn unpack_peak(packed: u32) -> EventPoint {
    EventPoint {
        frequency_bin: (packed & ((1 << BIN_BITS) - 1)).cast_signed(),
        time_index: (packed >> BIN_BITS).cast_signed(),
        ..EventPoint::default()
    }
}

/// The peaks of a recording (mono, 16 kHz) as [`Matcher::new`] takes
/// them: four bytes per peak, little endian, the hop above nine bits of
/// frequency bin.
#[must_use]
pub fn pack_peaks(samples: &[f32]) -> Vec<u8> {
    let mut packed = Vec::new();
    PeakStream::new().push(samples, |_, block| {
        packed.extend(block.peaks.iter().flat_map(|p| pack_peak(p).to_le_bytes()));
    });
    packed
}

#[derive(Default)]
struct RecentPeaks(VecDeque<EventPoint>);

impl RecentPeaks {
    fn pair_with(&mut self, to: EventPoint, mut on_pair: impl FnMut(&EventPoint, u64)) {
        let too_old = |from: &EventPoint| to.time_index - from.time_index > MAX_PAIR_HOPS;
        while self.0.front().is_some_and(too_old) {
            self.0.pop_front();
        }
        for from in &self.0 {
            let bins = (from.frequency_bin - to.frequency_bin).abs();
            if from.time_index < to.time_index && (1..=MAX_PAIR_BINS).contains(&bins) {
                on_pair(from, hash(&Fingerprint::from_points(from, &to, &to)));
            }
        }
        self.0.push_back(to);
    }
}

/// What the matcher needs to know about its recording.
#[derive(Clone, Copy, Debug)]
pub struct Recording<'a> {
    /// The recording's peaks, from [`pack_peaks`].
    pub peaks: &'a [u8],
    /// Reported as [`Match::match_identifier`].
    pub audio_id: u32,
    /// Reported as [`Match::path`].
    pub audio_path: &'a [u8],
}

fn for_each_pair(peaks: &[u8], mut on_pair: impl FnMut(u64)) -> i32 {
    let mut recent = RecentPeaks::default();
    let mut hops = 0;
    for bytes in peaks.as_chunks::<4>().0 {
        let peak = unpack_peak(u32::from_le_bytes(*bytes));
        hops = hops.max(peak.time_index + 1);
        recent.pair_with(peak, |from, key| {
            if let Some(pair) = try_pack(key, from.time_index.cast_unsigned()) {
                on_pair(pair);
            }
        });
    }
    hops
}

struct PairIndex {
    sorted: Vec<u64>,
    hops: i32,
}

impl PairIndex {
    fn new(peaks: &[u8]) -> Option<PairIndex> {
        let mut pairs = 0;
        let hops = for_each_pair(peaks, |_| pairs += 1);
        let mut sorted = Vec::with_capacity(pairs);
        for_each_pair(peaks, |pair| sorted.push(pair));
        sorted.sort_unstable();
        (!sorted.is_empty()).then_some(PairIndex { sorted, hops })
    }

    fn hits(&self, key: u64) -> &[u64] {
        let start = self.sorted.partition_point(|&e| unpack(e).0 < key);
        let len = self.sorted[start..].partition_point(|&e| unpack(e).0 == key);
        &self.sorted[start..start + len]
    }

    fn evidence(&self, hits: usize) -> i32 {
        let near_one_offset_by_chance = 3.0 * hits.to_f32() / self.hops.to_f32();
        let likelier = PAIR_SURVIVES_NOISE / near_one_offset_by_chance;
        to_i32(NAT * libm::logf(likelier))
    }
}

#[derive(Clone, Copy)]
struct Vote {
    hop: i32,
    offset: i32,
    evidence: i32,
    from: PeakId,
    to: PeakId,
}

type PeakId = (i32, i32);

fn id(p: &EventPoint) -> PeakId {
    (p.time_index, p.frequency_bin)
}

struct Votes {
    recent: VecDeque<Vote>,
    by_offset: Vec<i32>,
    total: i32,
}

impl Votes {
    fn new(reference_hops: i32) -> Votes {
        let offsets = (reference_hops + WINDOW_HOPS + MAX_PAIR_HOPS).cast_unsigned() as usize;
        Votes {
            recent: VecDeque::new(),
            by_offset: vec![0; offsets.next_power_of_two()],
            total: 0,
        }
    }

    fn slot(&self, offset: i32) -> usize {
        offset.cast_unsigned() as usize & (self.by_offset.len() - 1)
    }

    fn add(&mut self, vote: Vote) {
        let slot = self.slot(vote.offset);
        self.by_offset[slot] += vote.evidence;
        self.total += vote.evidence;
        self.recent.push_back(vote);
    }

    fn forget_before(&mut self, hop: i32) {
        while let Some(old) = self.recent.front().copied().filter(|v| v.hop < hop) {
            let slot = self.slot(old.offset);
            self.by_offset[slot] -= old.evidence;
            self.total -= old.evidence;
            self.recent.pop_front();
        }
    }

    fn around(&self, slot: usize) -> i32 {
        let mask = self.by_offset.len() - 1;
        self.by_offset[slot.wrapping_sub(1) & mask]
            + self.by_offset[slot]
            + self.by_offset[(slot + 1) & mask]
    }

    fn at(&self, offset: i32) -> impl Iterator<Item = &Vote> {
        self.recent
            .iter()
            .filter(move |v| (v.offset - offset).abs() <= 1)
    }

    fn peaks_at(&self, offset: i32) -> usize {
        let mut peaks: Vec<PeakId> = self.at(offset).flat_map(|v| [v.from, v.to]).collect();
        peaks.sort_unstable();
        peaks.dedup();
        peaks.len()
    }

    fn offset_of(&self, slot: usize) -> Option<i32> {
        let near = |v: &Vote| v.offset - 1..=v.offset + 1;
        self.recent
            .iter()
            .flat_map(near)
            .find(|&offset| self.slot(offset) == slot)
    }

    fn winner(&self, by_chance: f32) -> Option<i32> {
        let slots = self.by_offset.len();
        let best = (0..slots).max_by_key(|&slot| self.around(slot))?;
        let evidence = self.around(best).to_f32();
        if evidence < EVIDENCE_TO_MATCH + TIMES_CHANCE * by_chance {
            return None;
        }
        let elsewhere = SAME_OFFSET_HOPS + 1..slots - SAME_OFFSET_HOPS;
        let runner_up = elsewhere
            .map(|away| self.around((best + away) & (slots - 1)))
            .max()?;
        let offset = self.offset_of(best)?;
        (evidence >= TIMES_RUNNER_UP * runner_up.to_f32() && self.peaks_at(offset) >= MIN_PEAKS)
            .then_some(offset)
    }
}

/// Matches live audio against one recording and reports to `on_result` as
/// soon as it is recognised, then once a second: the match while it lasts,
/// an empty one (`match_count` 0) otherwise.
pub struct Matcher<'a, F: FnMut(&Match<'_>)> {
    reference: Recording<'a>,
    stream: PeakStream,
    tracker: OffsetTracker,
    on_result: F,
}

struct OffsetTracker {
    index: PairIndex,
    recent: RecentPeaks,
    votes: Votes,
    followed: Option<i32>,
    last_report: i32,
}

enum Report {
    Nothing,
    NoMatch,
    MatchAt(i32),
}

impl OffsetTracker {
    fn vote(&mut self, hop: i32, peak: EventPoint) {
        let (index, votes) = (&self.index, &mut self.votes);
        self.recent.pair_with(peak, |from, key| {
            let hits = index.hits(key);
            if hits.is_empty() || hits.len() > MAX_HITS_PER_PAIR {
                return;
            }
            let evidence = index.evidence(hits.len());
            if evidence <= 0 {
                return;
            }
            for &hit in hits {
                votes.add(Vote {
                    hop,
                    offset: unpack(hit).1.cast_signed() - from.time_index,
                    evidence,
                    from: id(from),
                    to: id(&peak),
                });
            }
        });
    }

    fn step(&mut self, hop: i32, peaks: &[EventPoint]) -> Report {
        self.votes.forget_before(hop - WINDOW_HOPS);
        for &peak in peaks {
            self.vote(hop, peak);
        }
        let by_chance = self.votes.total.to_f32() * 3.0 / self.index.hops.to_f32();
        let winner = if peaks.is_empty() {
            None
        } else {
            self.votes.winner(by_chance)
        };
        let moved = winner.filter(|&offset| {
            self.followed
                .is_none_or(|followed| (offset - followed).abs() > 1)
        });
        if moved.is_some() {
            self.followed = moved;
        } else if hop - self.last_report < REPORT_HOPS {
            return Report::Nothing;
        }
        self.last_report = hop;
        self.followed = self.followed.filter(|&offset| {
            self.votes.around(self.votes.slot(offset)).to_f32() >= EVIDENCE_TO_FOLLOW
        });
        self.followed.map_or(Report::NoMatch, Report::MatchAt)
    }
}

impl<'a, F: FnMut(&Match<'_>)> Matcher<'a, F> {
    /// A matcher for this recording, or `None` when it has no pair of peaks.
    pub fn new(reference: Recording<'a>, on_result: F) -> Option<Self> {
        let index = PairIndex::new(reference.peaks)?;
        Some(Matcher {
            reference,
            stream: PeakStream::new(),
            tracker: OffsetTracker {
                votes: Votes::new(index.hops),
                index,
                recent: RecentPeaks::default(),
                followed: None,
                last_report: 0,
            },
            on_result,
        })
    }

    /// Audio blocks processed so far.
    #[must_use]
    pub fn blocks(&self) -> usize {
        self.stream.hops.cast_unsigned() as usize
    }

    /// Adds samples (mono, 16 kHz, in `[-1, 1)`).
    pub fn push(&mut self, samples: &[f32]) {
        self.push_observed(samples, |_| {});
    }

    /// Adds samples like [`Self::push`] and shows every processed block to
    /// `on_block` before it is matched.
    pub fn push_observed(&mut self, samples: &[f32], mut on_block: impl FnMut(&Block<'_>)) {
        let Matcher {
            reference,
            stream,
            tracker,
            on_result,
        } = self;
        stream.push(samples, |hop, block| {
            on_block(block);
            match tracker.step(hop, block.peaks) {
                Report::Nothing => {}
                Report::NoMatch => on_result(&no_match()),
                Report::MatchAt(offset) => on_result(&matched(reference, &tracker.votes, offset)),
            }
        });
    }
}

fn no_match() -> Match<'static> {
    Match {
        match_count: 0,
        query_start: 0.0,
        query_stop: 0.0,
        path: b"",
        match_identifier: 0,
        reference_start: 0.0,
        reference_stop: 0.0,
    }
}

fn matched<'a>(reference: &Recording<'a>, votes: &Votes, offset: i32) -> Match<'a> {
    let hops = || votes.at(offset).map(|v| v.from.0);
    let (start, stop) = (hops().min().unwrap_or(0), hops().max().unwrap_or(0));
    let seconds = |hop: i32| hop.to_f32() * SECONDS_PER_HOP;
    Match {
        match_count: i32::try_from(votes.at(offset).count()).unwrap_or(i32::MAX),
        query_start: seconds(start),
        query_stop: seconds(stop),
        path: reference.audio_path,
        match_identifier: reference.audio_id,
        reference_start: seconds(start + offset),
        reference_stop: seconds(stop + offset),
    }
}

const _: () = assert!(HOP * 4 == BLOCK && BINS.is_power_of_two());

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: usize = 16_000;

    struct Random(u32);

    impl Random {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 16).cast_signed().to_f32() / 32_768.0 - 1.0
        }
    }

    fn add_tone(note: &mut [f32], pitch: f32) {
        for (i, sample) in note.iter_mut().enumerate() {
            let seconds = i.to_f32() / 16_000.0;
            let angle = core::f32::consts::TAU * pitch * seconds;
            *sample += 0.15 * angle.sin() * (-12.0 * seconds).exp();
        }
    }

    fn melody(seed: u32, seconds: usize) -> Vec<f32> {
        let mut random = Random(seed);
        let mut song = vec![0.0; seconds * RATE];
        for note in song.chunks_mut(RATE / 10) {
            for _ in 0..5 {
                let pitch = 300.0 + 1_200.0 * (random.next() + 1.0);
                add_tone(note, pitch);
            }
        }
        song
    }

    struct Heard {
        blocks: usize,
        count: i32,
        offset: f32,
    }

    fn listen(peaks: &[u8], samples: &[f32]) -> Vec<Heard> {
        let blocks = core::cell::Cell::new(0);
        let mut heard = Vec::new();
        let reference = Recording {
            peaks,
            audio_id: 7,
            audio_path: b"melody",
        };
        let mut matcher = Matcher::new(reference, |m: &Match<'_>| {
            heard.push(Heard {
                blocks: blocks.get(),
                count: m.match_count,
                offset: m.reference_start - m.query_start,
            });
        })
        .expect("a recording with peaks");
        for hop in samples.chunks(HOP) {
            blocks.set(blocks.get() + 1);
            matcher.push(hop);
        }
        drop(matcher);
        heard
    }

    #[test]
    fn peaks_survive_packing() {
        for (time_index, frequency_bin) in [(0, 0), (1, 511), (100_000, 256)] {
            let peak = EventPoint {
                frequency_bin,
                time_index,
                ..EventPoint::default()
            };
            assert_eq!(id(&unpack_peak(pack_peak(&peak))), id(&peak));
        }
    }

    #[test]
    fn recognises_a_recording_within_a_second_and_a_half_from_anywhere() {
        let song = melody(3, 20);
        let peaks = pack_peaks(&song);
        for start in [0, 4, 9, 14] {
            let heard = listen(&peaks, &song[start * RATE..][..5 * RATE]);
            let first = heard.iter().find(|h| h.count > 0).expect("a match");
            assert!(first.blocks < 94, "from {start} s: block {}", first.blocks);
            assert!((first.offset - start.to_f32()).abs() < 0.05);
        }
    }

    #[test]
    fn never_recognises_another_recording_or_noise() {
        let peaks = pack_peaks(&melody(3, 20));
        let mut random = Random(5);
        let noise: Vec<f32> = (0..20 * RATE).map(|_| 0.3 * random.next()).collect();
        for samples in [melody(4, 20), noise] {
            assert!(listen(&peaks, &samples).iter().all(|h| h.count == 0));
        }
    }

    #[test]
    fn follows_a_jump_and_lets_go_when_the_music_stops() {
        let song = melody(3, 20);
        let jump = [
            &song[..5 * RATE],
            &song[12 * RATE..17 * RATE],
            &vec![0.0; 80_000],
        ]
        .concat();
        let heard = listen(&pack_peaks(&song), &jump);
        let at = |seconds: usize| {
            let before = |h: &&Heard| h.blocks * HOP <= seconds * RATE;
            heard.iter().take_while(before).last().expect("a report")
        };
        assert!(at(4).count > 0 && at(4).offset.abs() < 0.05);
        assert!(at(9).count > 0 && (at(9).offset - 7.0).abs() < 0.05);
        assert_eq!(at(15).count, 0);
    }

    #[test]
    fn needs_a_recording_with_peaks() {
        let reference = Recording {
            peaks: &pack_peaks(&vec![0.0; 16_000]),
            audio_id: 1,
            audio_path: b"",
        };
        assert!(Matcher::new(reference, |_| {}).is_none());
    }
}
