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

//! Fingerprint sinks: the buffered index writer (`olaf_fp_db_writer.c`), the
//! CSV printer (`olaf_fp_file_writer.c`) and the CSV cache importer
//! (`olaf_fp_db_writer_cache.c`).

use std::fs::File;
use std::io::{BufRead, BufReader};

use crate::cast::ToF32;
use crate::cfmt::fx;
use crate::config::Config;
use crate::cprint;
#[cfg(feature = "lmdb")]
use crate::db::Db;
use crate::fp_extractor::{hash, Fingerprint};
use crate::index::Store;
use crate::meta::Metadata;

#[cfg(feature = "lmdb")]
const CAPACITY: usize = 1 << 12;

/// Index value of a fingerprint of recording `id`: first time index in the
/// upper half, recording id in the lower half.
fn posting(id: u32, f: &Fingerprint) -> u64 {
    let t1 = i64::from(f.time_index1).cast_unsigned();
    (t1 << 32).wrapping_add(u64::from(id))
}

/// Appends the index keys and values of `fingerprints` of recording `id`.
pub fn postings(id: u32, fingerprints: &[Fingerprint], keys: &mut Vec<u64>, values: &mut Vec<u64>) {
    for f in fingerprints {
        keys.push(hash(f));
        values.push(posting(id, f));
    }
}

/// Buffers postings for one recording and writes them in blocks of 4096.
#[cfg(feature = "lmdb")]
pub struct DbWriter {
    keys: Vec<u64>,
    values: Vec<u64>,
    id: u32,
}

#[cfg(feature = "lmdb")]
impl DbWriter {
    /// A writer for recording `id`.
    #[must_use]
    pub fn new(id: u32) -> DbWriter {
        DbWriter {
            keys: Vec::with_capacity(CAPACITY),
            values: Vec::with_capacity(CAPACITY),
            id,
        }
    }

    fn flush(&mut self, db: &mut Db, store: bool) {
        if self.keys.is_empty() {
            return;
        }
        if store {
            db.store(&self.keys, &self.values);
        } else {
            db.delete(&self.keys, &self.values);
        }
        self.keys.clear();
        self.values.clear();
    }

    /// Adds a batch, storing or deleting full blocks as they fill.
    pub fn append(&mut self, db: &mut Db, fingerprints: &[Fingerprint], store: bool) {
        for f in fingerprints {
            if self.keys.len() == CAPACITY {
                self.flush(db, store);
            }
            self.keys.push(hash(f));
            self.values.push(posting(self.id, f));
        }
    }

    /// Writes what is left.
    pub fn finish(mut self, db: &mut Db, store: bool) {
        self.flush(db, store);
    }
}

/// Prints the CSV header of `print` mode.
pub fn write_header() {
    cprint!("fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3\n");
}

/// Prints one CSV line per fingerprint.
pub fn write_fingerprints(fingerprints: &[Fingerprint]) {
    for f in fingerprints {
        cprint!(
            "{}, {}, {}, {}, {}, {}, {}, {}, {}, {}\n",
            hash(f),
            f.time_index1,
            f.frequency_bin1,
            fx(f.magnitude1, 6),
            f.time_index2,
            f.frequency_bin2,
            fx(f.magnitude2, 6),
            f.time_index3,
            f.frequency_bin3,
            fx(f.magnitude3, 6)
        );
    }
}

/// Writes the CSV header of print and cache mode to `w`
/// (`olaf_fp_file_writer_write_header`).
///
/// # Errors
/// When writing to `w` fails.
pub fn write_header_to(w: &mut dyn std::io::Write) -> std::io::Result<()> {
    w.write_all(b"fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3\n")
}

/// Writes one CSV line per fingerprint to `w` (`olaf_fp_file_writer_write`).
///
/// # Errors
/// When writing to `w` fails.
pub fn write_fingerprints_to(
    w: &mut dyn std::io::Write,
    fingerprints: &[Fingerprint],
) -> std::io::Result<()> {
    for f in fingerprints {
        writeln!(
            w,
            "{}, {}, {}, {}, {}, {}, {}, {}, {}, {}",
            hash(f),
            f.time_index1,
            f.frequency_bin1,
            fx(f.magnitude1, 6),
            f.time_index2,
            f.frequency_bin2,
            fx(f.magnitude2, 6),
            f.time_index3,
            f.frequency_bin3,
            fx(f.magnitude3, 6)
        )?;
    }
    Ok(())
}

/// Writes the metadata lines of a cache entry (`olaf_fp_file_writer_destroy`).
///
/// # Errors
/// When writing to `w` fails.
pub fn write_meta_to(w: &mut dyn std::io::Write, meta: &Metadata) -> std::io::Result<()> {
    w.write_all(b"path=")?;
    w.write_all(&meta.path)?;
    write!(
        w,
        "\nduration={}\nfingerprints={}\n",
        fx(meta.duration, 3),
        meta.fingerprints
    )
}

/// `strtoull(text, NULL, 10)`: leading white space, an optional sign and
/// decimal digits; saturates at `u64::MAX` and wraps a negative value.
fn strtoull(text: &[u8]) -> u64 {
    let mut i = 0;
    while i < text.len() && matches!(text[i], b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r') {
        i += 1;
    }
    let mut negative = false;
    if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
        negative = text[i] == b'-';
        i += 1;
    }
    let mut value: u64 = 0;
    let mut overflow = false;
    while i < text.len() && text[i].is_ascii_digit() {
        match value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u64::from(text[i] - b'0')))
        {
            Some(v) => value = v,
            None => overflow = true,
        }
        i += 1;
    }
    if overflow {
        return u64::MAX;
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

const FP_ARRAY_SIZE: usize = 10000;
const MAX_LINE_LEN: usize = 2048;

/// Reads one `fgets` chunk: up to `MAX_LINE_LEN - 1` bytes, ending after a
/// newline when there is one.
fn fgets(reader: &mut impl BufRead, line: &mut Vec<u8>) -> bool {
    line.clear();
    while line.len() < MAX_LINE_LEN - 1 {
        let Ok(buf) = reader.fill_buf() else {
            break;
        };
        if buf.is_empty() {
            break;
        }
        let room = MAX_LINE_LEN - 1 - line.len();
        let take = buf
            .iter()
            .take(room)
            .position(|&b| b == b'\n')
            .map_or(buf.len().min(room), |p| p + 1);
        line.extend_from_slice(&buf[..take]);
        reader.consume(take);
        if line.last() == Some(&b'\n') {
            break;
        }
    }
    !line.is_empty()
}

/// Stores the fingerprints of a CSV cache under recording id 0 with the path
/// `(null)`, as `olaf_c store_cached` does: the C command never sets the
/// recording, so every cache lands under that one id. Every line, the header
/// included, counts as a fingerprint.
pub fn store_cached(db: &mut impl Store, config: &Config, csv_filename: &str) {
    let id: u32 = 0;
    let mut hashes = Vec::with_capacity(FP_ARRAY_SIZE);
    let mut values = Vec::with_capacity(FP_ARRAY_SIZE);
    let mut counter: i64 = 0;
    let mut last_t1: u64 = 0;
    let mut previous_value: u64 = 0;
    match File::open(csv_filename) {
        Err(_) => eprintln!("Failed to open file: {csv_filename}"),
        Ok(file) => {
            let mut reader = BufReader::new(file);
            let mut line = Vec::new();
            while fgets(&mut reader, &mut line) {
                let mut hash_value = 0;
                let mut value = previous_value;
                let mut tokens = line.split(|&b| b == b',').filter(|t| !t.is_empty());
                if let Some(hash) = tokens.next() {
                    hash_value = strtoull(hash);
                }
                if let Some(time) = tokens.next() {
                    last_t1 = strtoull(time);
                    value = (last_t1 << 32).wrapping_add(u64::from(id));
                }
                previous_value = value;
                hashes.push(hash_value);
                values.push(value);
                counter += 1;
                if hashes.len() == FP_ARRAY_SIZE {
                    db.store(&hashes, &values);
                    hashes.clear();
                    values.clear();
                }
            }
            db.store(&hashes, &values);
        }
    }
    let seconds_per_block = config.audio_step_size.to_f32() / config.audio_sample_rate.to_f32();
    let duration = last_t1.to_f32() * seconds_per_block;
    db.store_meta_data(id, &Metadata::new(duration, counter, b"(null)"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(t1: i32) -> Fingerprint {
        Fingerprint {
            frequency_bin1: 10,
            time_index1: t1,
            magnitude1: 1.5,
            frequency_bin2: 20,
            time_index2: t1 + 3,
            magnitude2: 2.0,
            frequency_bin3: 15,
            time_index3: t1 + 5,
            magnitude3: 0.25,
        }
    }

    #[derive(Default)]
    struct Recorder {
        stores: Vec<(Vec<u64>, Vec<u64>)>,
        meta: Vec<(u32, Metadata)>,
    }

    impl Store for Recorder {
        fn store(&mut self, keys: &[u64], values: &[u64]) {
            self.stores.push((keys.to_vec(), values.to_vec()));
        }
        fn store_meta_data(&mut self, id: u32, meta: &Metadata) {
            self.meta.push((id, meta.clone()));
        }
    }

    #[test]
    fn strtoull_follows_c() {
        assert_eq!(strtoull(b"  \t42, rest"), 42);
        assert_eq!(strtoull(b"+7"), 7);
        assert_eq!(strtoull(b"-1"), u64::MAX);
        assert_eq!(strtoull(b"18446744073709551615"), u64::MAX);
        assert_eq!(strtoull(b"18446744073709551616"), u64::MAX);
        assert_eq!(strtoull(b"abc"), 0);
        assert_eq!(strtoull(b""), 0);
    }

    #[test]
    fn fgets_splits_lines_and_long_chunks() {
        crate::test_util::time_limited(|| {
            let mut data = b"one\ntwo\n".to_vec();
            data.extend(std::iter::repeat_n(b'x', MAX_LINE_LEN + 10));
            let mut reader = std::io::Cursor::new(data);
            let mut line = Vec::new();
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line, b"one\n");
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line, b"two\n");
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line.len(), MAX_LINE_LEN - 1);
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line.len(), 11);
            assert!(!fgets(&mut reader, &mut line));
        });
    }

    #[test]
    fn fgets_joins_chunks_across_small_buffers() {
        crate::test_util::time_limited(|| {
            let mut data = vec![b'a'; MAX_LINE_LEN - 2];
            data.extend(b"\nrest\n");
            data.extend(vec![b'b'; MAX_LINE_LEN - 1]);
            data.extend(b"\nend");
            let mut reader = std::io::BufReader::with_capacity(7, std::io::Cursor::new(data));
            let mut line = Vec::new();
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line.len(), MAX_LINE_LEN - 1);
            assert_eq!(line.last(), Some(&b'\n'));
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line, b"rest\n");
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line, vec![b'b'; MAX_LINE_LEN - 1]);
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line, b"\n");
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line, b"end");
            assert!(!fgets(&mut reader, &mut line));
        });
    }

    struct StrictReader {
        data: Vec<u8>,
        pos: usize,
    }

    impl std::io::Read for StrictReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.data.len() - self.pos);
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    impl BufRead for StrictReader {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            Ok(&self.data[self.pos..])
        }

        fn consume(&mut self, amt: usize) {
            assert!(amt > 0);
            self.pos += amt;
        }
    }

    #[test]
    fn fgets_stops_at_limit_without_zero_reads_and_reads_leading_newline() {
        crate::test_util::time_limited(|| {
            let mut reader = StrictReader {
                data: b"\n"
                    .iter()
                    .copied()
                    .chain(std::iter::repeat_n(b'x', MAX_LINE_LEN))
                    .collect(),
                pos: 0,
            };
            let mut line = Vec::new();
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line, b"\n");
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line.len(), MAX_LINE_LEN - 1);
            assert!(fgets(&mut reader, &mut line));
            assert_eq!(line, b"x");
            assert!(!fgets(&mut reader, &mut line));
        });
    }

    #[test]
    fn postings_pack_time_and_id() {
        let (mut keys, mut values) = (Vec::new(), Vec::new());
        let prints = [fp(7), fp(9)];
        postings(3, &prints, &mut keys, &mut values);
        assert_eq!(keys, vec![hash(&prints[0]), hash(&prints[1])]);
        assert_eq!(values, vec![(7u64 << 32) + 3, (9u64 << 32) + 3]);
    }

    #[test]
    fn csv_output_has_header_and_one_line_per_print() {
        let mut out = Vec::new();
        write_header_to(&mut out).unwrap();
        write_fingerprints_to(&mut out, &[fp(7)]).unwrap();
        let text = String::from_utf8(out).unwrap();
        let mut lines = text.lines();
        assert_eq!(
            lines.next(),
            Some("fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3")
        );
        let expected = format!(
            "{}, 7, 10, 1.500000, 10, 20, 2.000000, 12, 15, 0.250000",
            hash(&fp(7))
        );
        assert_eq!(lines.next(), Some(expected.as_str()));
        assert_eq!(lines.next(), None);
    }

    #[test]
    fn meta_lines_hold_path_duration_and_count() {
        let mut out = Vec::new();
        write_meta_to(&mut out, &Metadata::new(12.3456, 99, b"/a/b.wav")).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "path=/a/b.wav\nduration=12.346\nfingerprints=99\n"
        );
    }

    #[test]
    fn store_cached_reads_a_csv_cache() {
        crate::test_util::time_limited(|| {
            let dir =
                std::env::temp_dir().join(format!("olaf_store_cached_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("cache.csv");
            let mut csv = Vec::new();
            write_header_to(&mut csv).unwrap();
            write_fingerprints_to(&mut csv, &[fp(7), fp(125)]).unwrap();
            std::fs::write(&path, &csv).unwrap();

            let config = Config::default_desktop();
            let mut db = Recorder::default();
            store_cached(&mut db, &config, path.to_str().unwrap());
            std::fs::remove_dir_all(&dir).unwrap();

            assert_eq!(db.stores.len(), 1);
            let (keys, values) = &db.stores[0];
            assert_eq!(keys, &vec![0, hash(&fp(7)), hash(&fp(125))]);
            assert_eq!(values, &vec![0, 7u64 << 32, 125u64 << 32]);

            assert_eq!(db.meta.len(), 1);
            let (id, meta) = &db.meta[0];
            assert_eq!(*id, 0);
            assert_eq!(meta.fingerprints, 3);
            assert_eq!(meta.path, b"(null)");
            assert!((meta.duration - 1.0).abs() < 1e-6);
        });
    }

    #[test]
    fn store_cached_missing_file_still_records_metadata() {
        let mut db = Recorder::default();
        store_cached(&mut db, &Config::default_desktop(), "/nonexistent/olaf.csv");
        assert_eq!(db.meta.len(), 1);
        assert_eq!(db.meta[0].1.fingerprints, 0);
        assert!(db.meta[0].1.duration.abs() < 1e-6);
    }
}
