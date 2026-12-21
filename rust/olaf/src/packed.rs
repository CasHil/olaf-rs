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

//! A compact in-memory index for many recordings (not in upstream Olaf).
//!
//! Upstream's embedded index ([`crate::mem`]) holds one recording of at
//! most 65,535 hops (17.5 minutes with the ESP32 settings) and spends eight
//! bytes per fingerprint. This index holds any number of recordings in about
//! a third of the space, so a microcontroller's flash holds hours of
//! reference audio instead of one track.
//!
//! It is lossless. For a single recording it returns exactly what
//! [`crate::mem::MemDb`] returns, in the same order, so matching gives
//! byte-identical results.
//!
//! # Layout
//!
//! Recordings are laid end to end on one timeline. Each fingerprint becomes
//! one sorted key, `(hash bits << hop_bits) | global hop`, where only the
//! hash bits that differ between fingerprints are kept (the others are the
//! same for every fingerprint and stored once). Keys are coded in blocks of
//! [`BLOCK`]: the first key of each block is stored in full, the gaps to the
//! next keys are Rice coded. A lookup binary searches the block table and
//! decodes one block.
//!
//! All numbers are little endian. The bytes can be compiled into a firmware
//! image as they are (`include_bytes!`) and read in place from flash.
//!
//! | Bytes | Field |
//! |---|---|
//! | 8 | magic `OLAFPK1\0` |
//! | 4 | number of keys `n` |
//! | 4 | number of recordings `r` |
//! | 8 | mask of the kept hash bits |
//! | 8 | value of the dropped hash bits |
//! | 1 | `hop_bits` |
//! | 1 | settings the fingerprints were made with ([`Settings`]) |
//! | 2 | zero |
//! | 4 | length of the path bytes `p` |
//! | `r` x 24 | recordings: first global hop (u32), id (u32), fingerprints (u32), duration (f64), path start (u32) |
//! | `p` | paths, back to back |
//! | `b` x 8 | first key of each block, `b = ceil(n / BLOCK)` |
//! | `b` x 4 | bit offset of each block in the gap stream |
//! | `b` | Rice parameter of each block |
//! | rest | gap stream, least significant bit first |

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::config::Config;
use crate::index::Index;
use crate::meta::Metadata;

/// Keys per block.
pub const BLOCK: usize = 64;

const MAGIC: &[u8; 8] = b"OLAFPK1\0";
/// An index made with [`Lossy`] settings (experimental, olaf-next).
const MAGIC_LOSSY: &[u8; 8] = b"OLAFPK2\0";

/// Lossy packing (experimental, olaf-next): fewer bits per fingerprint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lossy {
    /// Low bits of the compressed hash dropped. For triplets these are the
    /// low bits of the time span, which lookups search with a range anyway.
    pub hash_drop: u8,
    /// Hops stored in units of `2^hop_shift`, read back at the middle of
    /// the unit.
    pub hop_shift: u8,
    /// Leave out every fingerprint whose hash is stored more than this
    /// many times in the whole index (0 keeps all). Common hashes match
    /// many recordings at once, so they cost the matcher RAM and say little.
    /// The format is the same.
    pub max_repeats: u32,
}
const HEADER: usize = 40;
const RECORDING: usize = 24;

/// Why bytes are not a packed index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The bytes do not start with the magic number.
    Magic,
    /// The bytes end before the tables do.
    Truncated,
    /// A field is out of range.
    Invalid,
}

/// The settings an index's fingerprints were made with. Queries must use
/// the same, so the index records them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settings {
    /// [`Config::esp_32`]: upstream's pairs.
    Esp32 = 0,
    /// [`Config::esp_32_library`]: triplets, for indexes of many recordings.
    Esp32Library = 1,
    /// The library settings for an index that keeps each hash at most once
    /// (olaf-next, `olaf_pack store --compact`): with no look-alikes left,
    /// three matching fingerprints are enough evidence.
    Esp32Compact = 2,
}

impl Settings {
    /// The settings for matching.
    #[must_use]
    pub fn config(self) -> Config {
        match self {
            Settings::Esp32 => Config::esp_32(),
            Settings::Esp32Library => Config::esp_32_library(),
            Settings::Esp32Compact => {
                let mut c = Config::esp_32_library();
                c.min_match_count = 3;
                c
            }
        }
    }

    /// The settings for making the index. For triplets the index keeps at
    /// most 40 fingerprints per frame where queries make 60, and picks peaks
    /// with upstream's wider time filter where queries use a narrower one:
    /// queries then find more of the index's peaks, and the index stays
    /// small (`rust/bench/embedded`: 12 hours in 2.9 MB).
    #[must_use]
    pub fn store_config(self) -> Config {
        let mut c = self.config();
        if self != Settings::Esp32 {
            c.max_fingerprints = 40;
            c.filter_size_time = 12;
            c.half_filter_size_time = 6;
        }
        c
    }

    /// The lossy packing `olaf_pack` uses by default (olaf-next): library
    /// indexes keep hops in units of two and leave out hashes stored more
    /// than 3 times; compact indexes keep each hash once. Pairs stay exact.
    #[must_use]
    pub fn lossy(self) -> Lossy {
        match self {
            Settings::Esp32 => Lossy::default(),
            Settings::Esp32Library => Lossy {
                hash_drop: 0,
                hop_shift: 1,
                max_repeats: 3,
            },
            Settings::Esp32Compact => Lossy {
                hash_drop: 0,
                hop_shift: 1,
                max_repeats: 1,
            },
        }
    }
}

/// Keeps the bits of `value` selected by `mask`, packed to the low end
/// (the `pext` instruction).
#[must_use]
pub fn extract_bits(value: u64, mask: u64) -> u64 {
    let (mut out, mut bit, mut m) = (0u64, 0u32, mask);
    while m != 0 {
        let low = m & m.wrapping_neg();
        if value & low != 0 {
            out |= 1 << bit;
        }
        bit += 1;
        m &= m - 1;
    }
    out
}

/// The inverse of [`extract_bits`]: spreads the low bits of `value` over
/// the bits of `mask` (the `pdep` instruction).
#[must_use]
pub fn deposit_bits(value: u64, mask: u64) -> u64 {
    let (mut out, mut bit, mut m) = (0u64, 0u32, mask);
    while m != 0 {
        let low = m & m.wrapping_neg();
        if (value >> bit) & 1 != 0 {
            out |= low;
        }
        bit += 1;
        m &= m - 1;
    }
    out
}

fn bits_for(max: u64) -> u32 {
    u64::BITS - max.leading_zeros()
}

/// One recording to pack.
pub struct Recording<'a> {
    /// The identifier results report (`olaf_db_mem_audio_id`).
    pub id: u32,
    /// The path results report.
    pub path: &'a [u8],
    /// Duration in seconds.
    pub duration: f64,
    /// Fingerprints as `(hash, anchor hop)`, in any order.
    pub fingerprints: &'a [(u64, u32)],
}

/// Packs recordings into the bytes of a packed index. Returns `None` when
/// the hashes and the total length do not fit 64-bit keys, or a table
/// does not fit its field.
#[must_use]
pub fn pack(recordings: &[Recording<'_>], settings: Settings) -> Option<Vec<u8>> {
    pack_lossy(recordings, settings, Lossy::default())
}

/// [`pack`], dropping bits as `lossy` says. With [`Lossy::default`] the
/// bytes are [`pack`]'s.
#[must_use]
pub fn pack_lossy(
    recordings: &[Recording<'_>],
    settings: Settings,
    lossy: Lossy,
) -> Option<Vec<u8>> {
    let (drop, shift) = (u32::from(lossy.hash_drop), u32::from(lossy.hop_shift));
    if drop >= 64 || shift >= 32 {
        return None;
    }
    let mut repeats: BTreeMap<u64, u32> = BTreeMap::new();
    for r in recordings {
        for &(h, _) in r.fingerprints {
            *repeats.entry(h).or_default() += 1;
        }
    }
    let kept = |f: &&(u64, u32)| lossy.max_repeats == 0 || repeats[&f.0] <= lossy.max_repeats;
    // The timeline and which hash bits vary.
    let mut starts = Vec::with_capacity(recordings.len());
    let mut next_start = 0u64;
    let (mut ones, mut zeros) = (0u64, 0u64);
    for r in recordings {
        starts.push(u32::try_from(next_start).ok()?);
        let mut len = 0u64;
        for &(h, t) in r.fingerprints {
            ones |= h;
            zeros |= !h;
            len = len.max(u64::from(t) + 1);
        }
        // Each recording starts on a whole unit of hops.
        next_start = (next_start + len).next_multiple_of(1 << shift);
    }
    let mask = ones & zeros;
    let fixed = ones & !mask;
    let hop_bits = bits_for(next_start.saturating_sub(1) >> shift);
    if mask.count_ones().saturating_sub(drop) + hop_bits > 64 {
        return None;
    }
    let mut keys = Vec::new();
    for (r, &start) in recordings.iter().zip(&starts) {
        for &(h, t) in r.fingerprints.iter().filter(kept) {
            // Disjoint bit fields.
            keys.push(
                ((extract_bits(h, mask) >> drop) << hop_bits)
                    + ((u64::from(start) + u64::from(t)) >> shift),
            );
        }
    }
    keys.sort_unstable();

    let mut out = Vec::new();
    out.extend_from_slice(if lossy.hash_drop + lossy.hop_shift > 0 {
        MAGIC_LOSSY
    } else {
        MAGIC
    });
    out.extend_from_slice(&u32::try_from(keys.len()).ok()?.to_le_bytes());
    out.extend_from_slice(&u32::try_from(recordings.len()).ok()?.to_le_bytes());
    out.extend_from_slice(&mask.to_le_bytes());
    out.extend_from_slice(&fixed.to_le_bytes());
    out.extend_from_slice(&[
        u8::try_from(hop_bits).ok()?,
        settings as u8,
        lossy.hash_drop,
        lossy.hop_shift,
    ]);
    let paths: usize = recordings.iter().map(|r| r.path.len()).sum();
    out.extend_from_slice(&u32::try_from(paths).ok()?.to_le_bytes());
    let mut path_start = 0usize;
    for (r, &start) in recordings.iter().zip(&starts) {
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&r.id.to_le_bytes());
        let count = r.fingerprints.iter().filter(kept).count();
        out.extend_from_slice(&u32::try_from(count).ok()?.to_le_bytes());
        out.extend_from_slice(&r.duration.to_le_bytes());
        out.extend_from_slice(&u32::try_from(path_start).ok()?.to_le_bytes());
        path_start += r.path.len();
    }
    for r in recordings {
        out.extend_from_slice(r.path);
    }

    // Blocks: first keys, then the gap stream.
    let mut stream = BitWriter::default();
    let (mut offsets, mut params) = (Vec::new(), Vec::new());
    for block in keys.chunks(BLOCK) {
        out.extend_from_slice(&block[0].to_le_bytes());
        let k = best_rice_parameter(block);
        offsets.push(u32::try_from(stream.len()).ok()?);
        params.push(u8::try_from(k).ok()?);
        for pair in block.windows(2) {
            stream.rice(pair[1] - pair[0], k);
        }
    }
    for o in offsets {
        out.extend_from_slice(&o.to_le_bytes());
    }
    out.extend_from_slice(&params);
    out.extend_from_slice(&stream.finish());
    Some(out)
}

/// The Rice parameter that codes the gaps of `block` in the fewest bits.
/// (Each gap also takes a stop bit, whatever the parameter.)
fn best_rice_parameter(block: &[u64]) -> u32 {
    let cost = |k: u32| -> u64 {
        block
            .windows(2)
            .map(|p| ((p[1] - p[0]) >> k) + u64::from(k))
            .fold(0u64, u64::saturating_add)
    };
    (0..64).min_by_key(|&k| cost(k)).unwrap_or(0)
}

#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    used: u32,
}

impl BitWriter {
    fn len(&self) -> usize {
        self.bytes.len() * 8 + self.used as usize
    }

    fn push_bits(&mut self, value: u64, count: u32) {
        for i in 0..count {
            self.acc |= ((value >> i) & 1) << self.used;
            self.used += 1;
            if self.used == 64 {
                self.bytes.extend_from_slice(&self.acc.to_le_bytes());
                self.acc = 0;
                self.used = 0;
            }
        }
    }

    /// Writes `value >> k` zeros, a one, then the low `k` bits of `value`.
    fn rice(&mut self, value: u64, k: u32) {
        for _ in 0..value >> k {
            self.push_bits(0, 1);
        }
        self.push_bits(1, 1);
        self.push_bits(value, k);
    }

    fn finish(mut self) -> Vec<u8> {
        self.bytes.extend_from_slice(&self.acc.to_le_bytes());
        // Room for the reader's eight-byte loads past the last gap.
        self.bytes.extend_from_slice(&[0; 8]);
        self.bytes
    }
}

/// Reads bits least significant first from `bytes`, starting at bit `pos`.
struct BitReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl BitReader<'_> {
    fn load(&self) -> u64 {
        let i = self.pos / 8;
        let mut word = [0u8; 8];
        let end = self.bytes.len().min(i + 8);
        if let Some(bytes) = self.bytes.get(i..end) {
            word[..bytes.len()].copy_from_slice(bytes);
        }
        u64::from_le_bytes(word) >> (self.pos % 8)
    }

    fn rice(&mut self, k: u32) -> u64 {
        let mut q = 0u64;
        loop {
            // At least 57 valid bits after the shift.
            let w = self.load() & ((1 << 57) - 1);
            if w != 0 {
                let z = w.trailing_zeros();
                q += u64::from(z);
                self.pos += z as usize + 1;
                break;
            }
            q += 57;
            self.pos += 57;
        }
        // k is below 64: the remainder in two reads of at most 32 bits.
        let low = self.bits(k.min(32));
        let high = self.bits(k - k.min(32));
        (q << k) + (high << 32) + low
    }

    /// The next `n` bits, `n` at most 32.
    fn bits(&mut self, n: u32) -> u64 {
        let v = self.load() & ((1u64 << n) - 1);
        self.pos += n as usize;
        v
    }
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    let mut w = [0u8; 4];
    w.copy_from_slice(&b[at..at + 4]);
    u32::from_le_bytes(w)
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut w = [0u8; 8];
    w.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(w)
}

/// A packed index, read in place from its bytes.
#[derive(Clone, Copy)]
pub struct PackedDb<'a> {
    bytes: &'a [u8],
    n: usize,
    recordings: usize,
    mask: u64,
    fixed: u64,
    hop_bits: u32,
    /// [`Lossy::hash_drop`] and [`Lossy::hop_shift`].
    drop: u32,
    shift: u32,
    settings: Settings,
    paths: usize,
    firsts: usize,
    offsets: usize,
    params: usize,
    stream: usize,
}

/// One recording of a packed index.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry<'a> {
    /// First hop of the recording on the index's timeline.
    pub start: u32,
    /// Identifier.
    pub id: u32,
    /// Number of fingerprints.
    pub fingerprints: u32,
    /// Duration in seconds.
    pub duration: f64,
    /// Path.
    pub path: &'a [u8],
}

impl<'a> PackedDb<'a> {
    /// Opens packed index bytes made by [`pack`].
    ///
    /// # Errors
    ///
    /// When the bytes are not a packed index.
    pub fn new(bytes: &'a [u8]) -> Result<PackedDb<'a>, Error> {
        if bytes.len() < HEADER {
            return Err(Error::Truncated);
        }
        let lossy = &bytes[..8] == MAGIC_LOSSY;
        if &bytes[..8] != MAGIC && !lossy {
            return Err(Error::Magic);
        }
        let n = u32_at(bytes, 8) as usize;
        let recordings = u32_at(bytes, 12) as usize;
        let mask = u64_at(bytes, 16);
        let fixed = u64_at(bytes, 24);
        let hop_bits = u32::from(bytes[32]);
        let (drop, shift) = if lossy {
            (u32::from(bytes[34]), u32::from(bytes[35]))
        } else {
            (0, 0)
        };
        let path_bytes = u32_at(bytes, 36) as usize;
        let settings = match bytes[33] {
            0 => Settings::Esp32,
            1 => Settings::Esp32Library,
            2 => Settings::Esp32Compact,
            _ => return Err(Error::Invalid),
        };
        if drop >= 64
            || shift >= 32
            || hop_bits + mask.count_ones().saturating_sub(drop) > 64
            || fixed & mask != 0
        {
            return Err(Error::Invalid);
        }
        let blocks = n.div_ceil(BLOCK);
        let paths = HEADER + recordings * RECORDING;
        let firsts = paths + path_bytes;
        let offsets = firsts + blocks * 8;
        let params = offsets + blocks * 4;
        let stream = params + blocks;
        if bytes.len() < stream {
            return Err(Error::Truncated);
        }
        let db = PackedDb {
            bytes,
            n,
            recordings,
            mask,
            fixed,
            hop_bits,
            drop,
            shift,
            settings,
            paths,
            firsts,
            offsets,
            params,
            stream,
        };
        for i in 0..recordings {
            let at = HEADER + i * RECORDING;
            let start = u32_at(bytes, at + 20) as usize;
            let end = if i + 1 < recordings {
                u32_at(bytes, at + RECORDING + 20) as usize
            } else {
                path_bytes
            };
            if start > end || end > path_bytes {
                return Err(Error::Invalid);
            }
        }
        for b in 0..blocks {
            let bit = u32_at(bytes, offsets + b * 4) as usize;
            if bit / 8 > bytes.len() - stream || bytes[params + b] > 63 {
                return Err(Error::Invalid);
            }
        }
        Ok(db)
    }

    /// The settings the fingerprints were made with.
    #[must_use]
    pub fn settings(&self) -> Settings {
        self.settings
    }

    /// Number of fingerprints.
    #[must_use]
    pub fn len(&self) -> usize {
        self.n
    }

    /// Whether the index has no fingerprints.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// Number of recordings.
    #[must_use]
    pub fn recordings(&self) -> usize {
        self.recordings
    }

    /// Recording `i`, in the order they were packed.
    ///
    /// # Panics
    ///
    /// When `i` is not below [`Self::recordings`].
    #[must_use]
    pub fn recording(&self, i: usize) -> Entry<'a> {
        assert!(i < self.recordings, "recording {i} out of range");
        let b = self.bytes;
        let at = HEADER + i * RECORDING;
        let path_start = u32_at(b, at + 20) as usize;
        let path_end = if i + 1 < self.recordings {
            u32_at(b, at + RECORDING + 20) as usize
        } else {
            self.firsts - self.paths
        };
        let mut d = [0u8; 8];
        d.copy_from_slice(&b[at + 12..at + 20]);
        Entry {
            start: u32_at(b, at),
            id: u32_at(b, at + 4),
            fingerprints: u32_at(b, at + 8),
            duration: f64::from_le_bytes(d),
            path: &b[self.paths + path_start..self.paths + path_end],
        }
    }

    /// The recording that holds global hop `hop`.
    fn recording_at(&self, hop: u64) -> Entry<'a> {
        let (mut lo, mut hi) = (0usize, self.recordings);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if u64::from(u32_at(self.bytes, HEADER + mid * RECORDING)) <= hop {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        self.recording(lo)
    }

    /// Bytes of the index.
    #[must_use]
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    fn blocks(&self) -> usize {
        self.n.div_ceil(BLOCK)
    }

    fn first(&self, block: usize) -> u64 {
        u64_at(self.bytes, self.firsts + block * 8)
    }

    /// Decodes block `block` into `out`, returning how many keys it holds.
    fn decode(&self, block: usize, out: &mut [u64; BLOCK]) -> usize {
        let len = (self.n - block * BLOCK).min(BLOCK);
        let k = u32::from(self.bytes[self.params + block]);
        let mut r = BitReader {
            bytes: &self.bytes[self.stream..],
            pos: u32_at(self.bytes, self.offsets + block * 4) as usize,
        };
        let mut key = self.first(block);
        out[0] = key;
        for slot in &mut out[1..len] {
            key = key.wrapping_add(r.rice(k));
            *slot = key;
        }
        len
    }

    /// The position of the first key that is at least `key`.
    fn lower_bound(&self, key: u64, buf: &mut [u64; BLOCK]) -> usize {
        // The last block whose first key is below `key`.
        let (mut lo, mut hi) = (0usize, self.blocks());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.first(mid) < key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == 0 {
            return 0;
        }
        let block = lo - 1;
        let len = self.decode(block, buf);
        block * BLOCK + buf[..len].iter().take_while(|&&k| k < key).count()
    }

    /// The compressed form of hash `h`, if a stored hash can equal it.
    fn compress(&self, h: u64) -> Option<u64> {
        (h & !self.mask == self.fixed).then(|| extract_bits(h, self.mask) >> self.drop)
    }

    /// The compressed hashes of the stored-looking hashes in `start..=stop`,
    /// as an inclusive range, or `None` when there are none.
    fn compressed_range(&self, start: u64, stop: u64) -> Option<(u64, u64)> {
        let count = self.mask.count_ones();
        let top = if count == 64 {
            u64::MAX
        } else {
            (1u64 << count) - 1
        };
        // Disjoint bits.
        let hash = |c: u64| deposit_bits(c, self.mask) + self.fixed;
        // Smallest c with hash(c) >= start, largest with hash(c) <= stop.
        let (mut lo, mut hi) = (0u64, top);
        if hash(top) < start {
            return None;
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if hash(mid) < start {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let first = lo;
        if hash(0) > stop {
            return None;
        }
        let (mut lo, mut hi) = (0u64, top);
        while lo < hi {
            let mid = hi - (hi - lo) / 2;
            if hash(mid) > stop {
                hi = mid - 1;
            } else {
                lo = mid;
            }
        }
        (first <= lo).then_some((first >> self.drop, lo >> self.drop))
    }

    /// Whether any fingerprint hash lies in `start..=stop`.
    #[must_use]
    pub fn find_single(&self, start: u64, stop: u64) -> bool {
        let Some((first, last)) = self.compressed_range(start, stop) else {
            return false;
        };
        let mut buf = [0u64; BLOCK];
        let at = self.lower_bound(first << self.hop_bits, &mut buf);
        at < self.n && (self.key_at(at, &mut buf) >> self.hop_bits) <= last
    }

    fn key_at(&self, i: usize, buf: &mut [u64; BLOCK]) -> u64 {
        self.decode(i / BLOCK, buf);
        buf[i % BLOCK]
    }

    fn value(&self, key: u64) -> u64 {
        let unit = key & ((1u64 << self.hop_bits) - 1);
        // The middle of the unit of hops.
        let hop = (unit << self.shift) + ((1u64 << self.shift) >> 1);
        let r = self.recording_at(hop);
        ((hop - u64::from(r.start)) << 32) + u64::from(r.id)
    }
}

/// The probe glibc's `bsearch` ends on when the elements equal to the key
/// are at `lo..hi` of `len` (see [`crate::mem`]).
fn glibc_probe(len: usize, lo: usize, hi: usize) -> usize {
    let (mut l, mut u) = (0usize, len);
    loop {
        #[allow(clippy::manual_midpoint, reason = "glibc's arithmetic")]
        let idx = (l + u) / 2;
        if idx < lo {
            l = idx + 1;
        } else if idx >= hi {
            u = idx;
        } else {
            return idx;
        }
    }
}

impl Index for PackedDb<'_> {
    fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        let mut buf = [0u64; BLOCK];
        // As MemDb: the first hash in range that is stored, probed as glibc
        // would. MemDb packs keys into 48 bits and stops past them.
        let limit = u64::MAX >> 16;
        let mut found = None;
        let mut key = start;
        while key <= stop && key <= limit {
            if let Some(c) = self.compress(key) {
                let lo = self.lower_bound(c << self.hop_bits, &mut buf);
                let hi = self.lower_bound((c + 1) << self.hop_bits, &mut buf);
                if lo < hi {
                    found = Some((key, glibc_probe(self.n, lo, hi)));
                    break;
                }
            }
            key += 1;
        }
        let Some((key, hit)) = found else { return 0 };
        // The largest stored-looking hash not above `stop`.
        let Some((_, top)) = self.compressed_range(key, stop) else {
            return 0;
        };

        let mut n = 0usize;
        let mut take = |k: u64, n: &mut usize| {
            if *n < results.len() {
                results[*n] = self.value(k);
                *n += 1;
            } else {
                crate::ceprintln!(
                    "Ignored result, max number of results {} reached",
                    results.len()
                );
            }
        };
        // On and before the hit (all the hit's hash), then after it.
        let first_hash = self.compress(key).unwrap_or(0);
        let mut block = hit / BLOCK;
        self.decode(block, &mut buf);
        let mut i = hit % BLOCK;
        loop {
            if buf[i] >> self.hop_bits != first_hash {
                break;
            }
            take(buf[i], &mut n);
            if i == 0 {
                if block == 0 {
                    break;
                }
                // Blocks before the last are full.
                block -= 1;
                self.decode(block, &mut buf);
                i = BLOCK;
            }
            i -= 1;
        }
        let mut pos = hit + 1;
        if pos < self.n {
            self.decode(pos / BLOCK, &mut buf);
        }
        while pos < self.n {
            if pos % BLOCK == 0 {
                self.decode(pos / BLOCK, &mut buf);
            }
            let k = buf[pos % BLOCK];
            if k >> self.hop_bits > top {
                break;
            }
            take(k, &mut n);
            pos += 1;
        }
        n
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "C stores the duration as float"
    )]
    fn find_meta_data(&mut self, id: u32) -> Option<Metadata> {
        (0..self.recordings)
            .map(|i| self.recording(i))
            .find(|r| r.id == id)
            .map(|r| Metadata::new(r.duration as f32, i64::from(r.fingerprints), r.path))
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, reason = "small test data")]
mod tests {
    use super::*;
    use crate::mem::{MemDb, Reference};

    /// A deterministic generator for test data.
    fn lcg(seed: &mut u64) -> u64 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        *seed >> 33
    }

    fn fingerprints(seed: u64, n: usize, hops: u32, crowded: bool) -> Vec<(u64, u32)> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                // Hashes shaped like pair hashes: some bits never vary.
                let h = if crowded {
                    100 + lcg(&mut s) % 40
                } else {
                    ((lcg(&mut s) % 17 + 1)
                        | ((lcg(&mut s) & 255) << 14)
                        | ((lcg(&mut s) & 63) << 22))
                        | (1 << 12)
                };
                (h, (lcg(&mut s) % u64::from(hops)) as u32)
            })
            .collect()
    }

    #[test]
    fn extracts_bits() {
        crate::test_util::time_limited(extracts_bits_body);
    }

    fn extracts_bits_body() {
        assert_eq!(extract_bits(0b1011_0110, 0b1111_0000), 0b1011);
        assert_eq!(extract_bits(0b1011_0110, 0b0101_0101), 0b0110);
        assert_eq!(extract_bits(u64::MAX, 0), 0);
        assert_eq!(extract_bits(u64::MAX, u64::MAX), u64::MAX);
    }

    #[test]
    fn rice_round_trips() {
        crate::test_util::time_limited(rice_round_trip);
    }

    fn rice_round_trip() {
        let mut w = BitWriter::default();
        let values = [0u64, 1, 2, 3, 100, 1 << 40, 7, (1 << 20) + 5, 0, 300];
        for (i, &v) in values.iter().enumerate() {
            w.rice(v, (i as u32 * 7) % 41);
        }
        let bytes = w.finish();
        let mut r = BitReader {
            bytes: &bytes,
            pos: 0,
        };
        for (i, &v) in values.iter().enumerate() {
            assert_eq!(r.rice((i as u32 * 7) % 41), v);
        }
    }

    fn same_as_mem(fps: &[(u64, u32)], max: usize) {
        let bytes = pack(
            &[Recording {
                id: 77,
                path: b"ref.wav",
                duration: 12.5,
                fingerprints: fps,
            }],
            Settings::Esp32,
        )
        .expect("fits");
        let mut packed = PackedDb::new(&bytes).expect("valid");
        let mut sorted: Vec<u64> = fps.iter().map(|&(h, t)| (h << 16) | u64::from(t)).collect();
        sorted.sort_unstable();
        let mut mem = MemDb::new(Reference {
            fps: &sorted,
            audio_id: 77,
            audio_path: b"ref.wav",
            audio_duration: 12.5,
        });
        // Every stored hash and its neighbours, and keys between them.
        let mut keys: Vec<u64> = fps
            .iter()
            .flat_map(|f| f.0.saturating_sub(8)..=f.0 + 8)
            .chain((0..64).map(|i| i * 4_194_301))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        let (mut a, mut b) = (vec![0u64; max], vec![0u64; max]);
        for (i, key) in keys.into_iter().enumerate() {
            // Wide ranges walk many keys in MemDb: check every 50th.
            let wide = if i % 50 == 0 { 40_000 } else { 5 };
            for range in [0u64, 1, 5, wide] {
                let (lo, hi) = (key.saturating_sub(range), key + range);
                let n = packed.find(lo, hi, &mut a);
                let m = mem.find(lo, hi, &mut b);
                assert_eq!(a[..n], b[..m], "find({lo}, {hi})");
                assert_eq!(packed.find_single(lo, hi), mem.find_single(lo, hi));
            }
        }
        assert_eq!(
            packed.find_meta_data(77),
            mem.find_meta_data(77),
            "metadata"
        );
        assert_eq!(packed.find_meta_data(78), None);
    }

    #[test]
    fn single_recording_finds_what_mem_finds() {
        crate::test_util::time_limited(|| {
            same_as_mem(&fingerprints(1, 3000, 4000, true), 50);
            same_as_mem(&fingerprints(2, 2000, 60000, true), 8);
            same_as_mem(&fingerprints(3, 1, 10, true), 50);
            // Sparse hashes: most keys in a range are not stored.
            same_as_mem(&fingerprints(4, 500, 3000, false), 50);
            // Runs of equal keys longer than two blocks.
            let runs: Vec<(u64, u32)> = (0..1500u32)
                .map(|i| (100 + u64::from(i % 5), i % 2))
                .collect();
            same_as_mem(&runs, 400);
        });
    }

    #[test]
    fn many_recordings_report_their_own_hops() {
        crate::test_util::time_limited(|| {
            let a = fingerprints(5, 700, 900, false);
            let b = fingerprints(6, 900, 70000, false);
            let c = fingerprints(7, 300, 500, false);
            let recordings = [
                Recording {
                    id: 10,
                    path: b"a",
                    duration: 1.0,
                    fingerprints: &a,
                },
                Recording {
                    id: 20,
                    path: b"bb",
                    duration: 2.0,
                    fingerprints: &b,
                },
                Recording {
                    id: 30,
                    path: b"",
                    duration: 3.0,
                    fingerprints: &c,
                },
            ];
            let bytes = pack(&recordings, Settings::Esp32Library).expect("fits");
            let mut db = PackedDb::new(&bytes).expect("valid");
            assert_eq!(db.settings(), Settings::Esp32Library);
            assert_eq!(db.len(), 1900);
            assert_eq!(db.recordings(), 3);
            assert_eq!(db.recording(0).path, b"a");
            assert_eq!(db.recording(1).path, b"bb");
            assert_eq!(db.recording(2).path, b"");
            assert!(bytes.len() < 1900 * 8 / 2, "{} bytes", bytes.len());
            let mut out = vec![0u64; 4096];
            for r in &recordings {
                for &(h, t) in r.fingerprints {
                    let n = db.find(h, h, &mut out);
                    let want = (u64::from(t) << 32) | u64::from(r.id);
                    assert!(out[..n].contains(&want), "{h} {t} {}", r.id);
                    // Every result has this hash.
                    let all: Vec<u64> = recordings
                        .iter()
                        .flat_map(|q| {
                            q.fingerprints
                                .iter()
                                .filter(|f| f.0 == h)
                                .map(move |f| (u64::from(f.1) << 32) | u64::from(q.id))
                        })
                        .collect();
                    let mut got = out[..n].to_vec();
                    let mut all = all;
                    got.sort_unstable();
                    all.sort_unstable();
                    assert_eq!(got, all);
                }
            }
            let meta = db.find_meta_data(20).expect("stored");
            assert_eq!((meta.duration, meta.fingerprints), (2.0, 900));
        });
    }

    #[test]
    fn default_lossy_packing_per_setting() {
        assert_eq!(Settings::Esp32.lossy(), Lossy::default());
        let library = Lossy {
            hash_drop: 0,
            hop_shift: 1,
            max_repeats: 3,
        };
        assert_eq!(Settings::Esp32Library.lossy(), library);
        let compact = Lossy {
            max_repeats: 1,
            ..library
        };
        assert_eq!(Settings::Esp32Compact.lossy(), compact);
    }

    #[test]
    fn compact_indexes_match_on_less_evidence() {
        let (compact, library) = (Settings::Esp32Compact, Settings::Esp32Library);
        assert_eq!(compact.config().min_match_count, 3);
        let mut c = compact.config();
        c.min_match_count = library.config().min_match_count;
        assert_eq!(format!("{c:?}"), format!("{:?}", library.config()));
        let mut c = compact.store_config();
        c.min_match_count = library.config().min_match_count;
        assert_eq!(format!("{c:?}"), format!("{:?}", library.store_config()));
        let bytes = pack(
            &[Recording {
                id: 1,
                path: b"x",
                duration: 1.0,
                fingerprints: &[(5, 1)],
            }],
            compact,
        )
        .expect("fits");
        assert_eq!(PackedDb::new(&bytes).expect("valid").settings(), compact);
    }

    #[test]
    fn library_indexes_keep_fewer_fingerprints() {
        let library = Settings::Esp32Library;
        assert_eq!(library.store_config().max_fingerprints, 40);
        assert_eq!(library.store_config().filter_size_time, 12);
        assert_eq!(library.store_config().half_filter_size_time, 6);
        assert_eq!(library.config().filter_size_time, 10);
        assert_eq!(library.config().max_fingerprints, 90);
        assert_eq!(
            Settings::Esp32.store_config().max_fingerprints,
            Config::esp_32().max_fingerprints
        );
    }

    #[test]
    fn picks_the_cheapest_rice_parameter() {
        crate::test_util::time_limited(picks_the_cheapest_rice_parameter_body);
    }

    fn picks_the_cheapest_rice_parameter_body() {
        // Gaps of about 1000: 10 bits of remainder, a short unary part.
        let block: Vec<u64> = (0..64).map(|i| i * 1000 + (i * 37) % 11).collect();
        assert_eq!(best_rice_parameter(&block), 9);
        assert_eq!(best_rice_parameter(&[5, 5, 5, 6]), 0);
    }

    #[test]
    fn keys_use_all_64_bits_and_no_more() {
        crate::test_util::time_limited(keys_use_all_64_bits_and_no_more_body);
    }

    fn keys_use_all_64_bits_and_no_more_body() {
        let full = |hop: u32| {
            // 48 hash bits vary, the 16 above them are always set.
            let fps = [(0xFFFF_0000_0000_0000, 0), (u64::MAX, hop)];
            pack(
                &[Recording {
                    id: 1,
                    path: b"",
                    duration: 1.0,
                    fingerprints: &fps,
                }],
                Settings::Esp32,
            )
        };
        let bytes = full(65_535).expect("48 + 16 bits fit");
        let mut db = PackedDb::new(&bytes).expect("valid");
        let mut out = [0u64; 4];
        assert_eq!(
            db.find(0xFFFF_0000_0000_0000, 0xFFFF_0000_0000_0000, &mut out),
            0
        );
        assert!(db.find_single(u64::MAX, u64::MAX));
        assert!(full(65_536).is_none(), "48 + 17 bits do not");
    }

    #[test]
    fn stops_at_48_bit_hashes_like_mem() {
        crate::test_util::time_limited(stops_at_48_bit_hashes_like_mem_body);
    }

    fn stops_at_48_bit_hashes_like_mem_body() {
        let fps = [(3u64, 1u32), ((1 << 48) + 2, 2)];
        let bytes = pack(
            &[Recording {
                id: 1,
                path: b"",
                duration: 1.0,
                fingerprints: &fps,
            }],
            Settings::Esp32,
        )
        .expect("fits");
        let mut db = PackedDb::new(&bytes).expect("valid");
        let mut out = [0u64; 4];
        // MemDb packs keys in 48 bits and never looks past them.
        assert_eq!(db.find((1 << 48) - 1, (1 << 48) + 5, &mut out), 0);
        assert_eq!(db.find(3, 3, &mut out), 1);
        assert_eq!(out[0], (1 << 32) + 1);
    }

    #[test]
    fn finds_the_last_key_of_a_full_block() {
        crate::test_util::time_limited(|| {
            let fps: Vec<(u64, u32)> = (0..128u32).map(|i| (u64::from(i) * 3, i)).collect();
            same_as_mem(&fps, 8);
        });
    }

    #[test]
    fn empty_index() {
        crate::test_util::time_limited(empty_index_body);
    }

    fn empty_index_body() {
        let bytes = pack(
            &[Recording {
                id: 1,
                path: b"x",
                duration: 0.0,
                fingerprints: &[],
            }],
            Settings::Esp32,
        )
        .expect("fits");
        let mut db = PackedDb::new(&bytes).expect("valid");
        assert!(db.is_empty());
        let mut out = [0u64; 4];
        assert_eq!(db.find(0, 100, &mut out), 0);
        assert!(!db.find_single(0, u64::MAX));
    }

    #[test]
    fn lossy_indexes_keep_hops_near_and_hashes_coarse() {
        crate::test_util::time_limited(|| {
            let a = fingerprints(5, 700, 901, false);
            let b = fingerprints(6, 900, 70001, false);
            let recordings = [
                Recording {
                    id: 10,
                    path: b"a",
                    duration: 1.0,
                    fingerprints: &a,
                },
                Recording {
                    id: 20,
                    path: b"b",
                    duration: 2.0,
                    fingerprints: &b,
                },
            ];
            let exact = pack(&recordings, Settings::Esp32Library).expect("fits");
            assert_eq!(
                pack_lossy(&recordings, Settings::Esp32Library, Lossy::default()),
                Some(exact.clone())
            );
            let lossy = Lossy {
                hash_drop: 2,
                hop_shift: 1,
                ..Lossy::default()
            };
            let bytes = pack_lossy(&recordings, Settings::Esp32Library, lossy).expect("fits");
            assert_eq!(&bytes[..8], MAGIC_LOSSY);
            assert_eq!((bytes[34], bytes[35]), (2, 1));
            assert!(
                bytes.len() + 400 < exact.len(),
                "{} {}",
                bytes.len(),
                exact.len()
            );
            let mut db = PackedDb::new(&bytes).expect("valid");
            assert_eq!(db.len(), 1600);
            // The second recording starts on a whole unit of two hops.
            assert_eq!(db.recording(1).start % 2, 0);
            let mut out = vec![0u64; 4096];
            for r in &recordings {
                for &(h, t) in r.fingerprints {
                    assert!(db.find_single(h, h));
                    let n = db.find(h, h, &mut out);
                    // The middle of the unit of two hops holding t.
                    let want = (u64::from((t & !1) + 1) << 32) + u64::from(r.id);
                    assert!(out[..n].contains(&want), "{h} {t} {}", r.id);
                    // Every result's hash differs only in the dropped bits.
                    for &v in &out[..n] {
                        let (id, hop) = (v as u32, (v >> 32) as u32);
                        let src = if id == 10 { &a } else { &b };
                        assert!(
                            src.iter().any(|&(g, u)| (u | 1) == hop
                                && extract_bits(g, db.mask) >> 2 == extract_bits(h, db.mask) >> 2),
                            "{v}"
                        );
                    }
                }
            }
            // An exact index ignores the bytes a lossy one uses.
            let mut v1 = exact.clone();
            (v1[34], v1[35]) = (2, 1);
            assert_eq!(PackedDb::new(&v1).expect("valid").shift, 0);
            assert_eq!(PackedDb::new(&v1).expect("valid").drop, 0);
            let too_much = |hash_drop, hop_shift| Lossy {
                hash_drop,
                hop_shift,
                ..Lossy::default()
            };
            assert_eq!(
                pack_lossy(&recordings, Settings::Esp32, too_much(64, 0)),
                None
            );
            assert_eq!(
                pack_lossy(&recordings, Settings::Esp32, too_much(0, 32)),
                None
            );
            assert!(pack_lossy(&recordings, Settings::Esp32, too_much(63, 31)).is_some());
            let mut bad = bytes.clone();
            bad[34] = 64;
            assert_eq!(PackedDb::new(&bad).err(), Some(Error::Invalid));
            bad[34] = 0;
            bad[35] = 32;
            assert_eq!(PackedDb::new(&bad).err(), Some(Error::Invalid));
        });
    }

    #[test]
    fn leaves_out_hashes_stored_too_often() {
        crate::test_util::time_limited(|| {
            // Hash 7 three times, hash 8 twice, hash 9 once.
            let a = [(7u64, 1u32), (8, 2), (9, 3), (7, 4)];
            let b = [(7u64, 5u32), (8, 6)];
            let recordings = [
                Recording {
                    id: 1,
                    path: b"a",
                    duration: 1.0,
                    fingerprints: &a,
                },
                Recording {
                    id: 2,
                    path: b"b",
                    duration: 1.0,
                    fingerprints: &b,
                },
            ];
            let at_most = |max_repeats| {
                let lossy = Lossy {
                    max_repeats,
                    ..Lossy::default()
                };
                pack_lossy(&recordings, Settings::Esp32Library, lossy).expect("fits")
            };
            assert_eq!(
                at_most(0),
                pack(&recordings, Settings::Esp32Library).expect("fits")
            );
            assert_eq!(at_most(3), at_most(0));
            let bytes = at_most(2);
            // Same format: only hash 7 is gone.
            assert_eq!(&bytes[..8], MAGIC);
            let mut db = PackedDb::new(&bytes).expect("valid");
            assert_eq!(
                (
                    db.len(),
                    db.recording(0).fingerprints,
                    db.recording(1).fingerprints
                ),
                (3, 2, 1)
            );
            let mut out = [0u64; 8];
            assert_eq!(db.find(7, 7, &mut out), 0);
            assert_eq!(db.find(8, 8, &mut out), 2);
            assert_eq!(db.find(9, 9, &mut out), 1);
            let one = at_most(1);
            assert_eq!(PackedDb::new(&one).expect("valid").len(), 1);
        });
    }

    #[test]
    fn rejects_other_bytes() {
        crate::test_util::time_limited(rejects_other_bytes_body);
    }

    fn rejects_other_bytes_body() {
        assert_eq!(PackedDb::new(b"short").err(), Some(Error::Truncated));
        assert_eq!(PackedDb::new(&[0u8; 64]).err(), Some(Error::Magic));
        let bytes = pack(
            &[Recording {
                id: 1,
                path: b"x",
                duration: 1.0,
                fingerprints: &[(5, 1)],
            }],
            Settings::Esp32,
        )
        .expect("fits");
        assert_eq!(
            PackedDb::new(&bytes[..bytes.len() - 20]).err(),
            Some(Error::Truncated)
        );
        let db = PackedDb::new(&bytes).expect("valid");
        assert_eq!(
            (db.len(), db.is_empty(), db.size()),
            (1, false, bytes.len())
        );
        let mut bad = bytes.clone();
        bad[33] = 3;
        assert_eq!(PackedDb::new(&bad).err(), Some(Error::Invalid));
    }
}
