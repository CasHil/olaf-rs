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

//! `olaf_db_range`: index entries with their keys, for the Gabor matcher.

use super::ffi::{MDB_NEXT, MDB_NOTFOUND};
use super::lmdb::Cursor;
use super::Db;
use crate::geometry::{DbHit, RangeIndex};

impl Db {
    /// Writes the entries with keys in `lo..=hi`, in key order and with
    /// every duplicate, to `out`. Returns how many, `out.len() + 1` when
    /// there were more, or `None` on an error (`olaf_db_range`).
    pub fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize> {
        if lo > hi {
            return Some(0);
        }
        let mut cursor = Cursor::open(self.txn, self.dbi_fps).ok()?;
        let mut found = 0;
        let mut rc = cursor.seek(&lo);
        while rc == 0 {
            let (key, value) = cursor.posting()?;
            if key > hi {
                break;
            }
            if found == out.len() {
                return Some(found + 1);
            }
            out[found] = DbHit { key, value };
            found += 1;
            rc = cursor.step(MDB_NEXT);
        }
        (rc == 0 || rc == MDB_NOTFOUND).then_some(found)
    }
}

impl RangeIndex for Db {
    fn range(&mut self, lo: u64, hi: u64, out: &mut [DbHit]) -> Option<usize> {
        Db::range(self, lo, hi, out)
    }
}
