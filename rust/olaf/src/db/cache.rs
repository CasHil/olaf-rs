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

//! Reading the fingerprint cache files that cache mode writes
//! (`olaf_db_import`).

use super::Db;

impl Db {
    /// Stores the fingerprints of a cache file written in cache mode for
    /// recording `id` (`olaf_db_import`). The file must hold the header and
    /// exactly `expected_count` complete rows. On false the transaction may
    /// hold part of the file: abort it.
    pub fn import(&mut self, path: &str, id: u32, expected_count: u64) -> bool {
        if self.readonly {
            return false;
        }
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        let mut lines = CacheLines { rest: &bytes };
        let Some(header) = lines.next() else {
            return false;
        };
        let full = header == b"fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3";
        if !full && header != b"fp_hash, t1" {
            return false;
        }
        for _ in 0..expected_count {
            let Some((key, time)) = lines.next().and_then(|line| cache_row(line, full)) else {
                return false;
            };
            let value = (time << 32) | u64::from(id);
            if self.writing(|| self.put_posting(key, value)) != 0 {
                return false;
            }
        }
        lines.rest.is_empty()
    }
}

/// Splits a cache file into lines the way `fgets` with a 512-byte buffer
/// and the C checks see them: a line must end in a newline (a partial last
/// row is a truncated cache) and fit in 511 bytes; a trailing CR is dropped.
pub(super) struct CacheLines<'a> {
    pub(super) rest: &'a [u8],
}

impl<'a> CacheLines<'a> {
    pub(super) fn next(&mut self) -> Option<&'a [u8]> {
        let window = &self.rest[..self.rest.len().min(511)];
        let end = window.iter().position(|&b| b == b'\n')?;
        let mut line = &self.rest[..end];
        self.rest = &self.rest[end + 1..];
        // fgets stops at NUL for strlen: such a line no longer ends in '\n'.
        if line.contains(&0) {
            return None;
        }
        if let [head @ .., b'\r'] = line {
            line = head;
        }
        Some(line)
    }
}

/// Parses one cache row (`cache_row`): ten columns (hash, then t, f, m for
/// three event points) or two (hash, t1), separated by commas with optional
/// blanks. Returns the hash and t1.
pub(super) fn cache_row(line: &[u8], full: bool) -> Option<(u64, u64)> {
    let columns = if full { 10 } else { 2 };
    let (key, mut rest) = whole_number(skip_blanks(line))?;
    let mut time = 0;
    for column in 1..columns {
        rest = skip_blanks(skip_blanks(rest).strip_prefix(b",")?);
        if column % 3 == 0 {
            rest = magnitude(rest)?;
        } else {
            let (value, after) = whole_number(rest)?;
            let value = u32::try_from(value).ok()?;
            if column == 1 {
                time = u64::from(value);
            }
            rest = after;
        }
    }
    skip_blanks(rest).is_empty().then_some((key, time))
}

fn skip_blanks(text: &[u8]) -> &[u8] {
    let blanks = text
        .iter()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    &text[blanks..]
}

fn whole_number(text: &[u8]) -> Option<(u64, &[u8])> {
    let digits = text.iter().take_while(|b| b.is_ascii_digit()).count();
    let (number, rest) = text.split_at(digits);
    Some((std::str::from_utf8(number).ok()?.parse().ok()?, rest))
}

fn magnitude(text: &[u8]) -> Option<&[u8]> {
    if !text.first()?.is_ascii_digit() {
        return None;
    }
    let (value, used) = crate::cfmt::strtod(text);
    value.is_finite().then(|| &text[used..])
}
