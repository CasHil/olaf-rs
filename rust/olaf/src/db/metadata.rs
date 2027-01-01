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

use std::ffi::c_int;
use std::ptr;

use super::ffi::{mdb_del, mdb_put, MDB_CORRUPTED, MDB_FIRST, MDB_NEXT, MDB_NOTFOUND};
use super::lmdb::{bytes_val, ok, val, Cursor};
use super::{check, Db};
use crate::cprint;
use crate::meta::{Metadata, PATH_BYTES};

/// Size of the stored metadata row: `float duration`, padding, `long
/// fingerprints` and `char path[512]`, as laid out by a 64-bit C compiler.
pub const METADATA_BYTES: usize = 528;

impl Metadata {
    fn to_bytes(&self) -> [u8; METADATA_BYTES] {
        let mut b = [0u8; METADATA_BYTES];
        b[0..4].copy_from_slice(&self.duration.to_ne_bytes());
        b[8..16].copy_from_slice(&self.fingerprints.to_ne_bytes());
        let n = self.path.len().min(PATH_BYTES - 1);
        b[16..16 + n].copy_from_slice(&self.path[..n]);
        b
    }

    fn from_bytes(b: &[u8]) -> Metadata {
        let duration = f32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
        let mut fp = [0u8; 8];
        fp.copy_from_slice(&b[8..16]);
        let path = &b[16..16 + PATH_BYTES - 1];
        let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        Metadata {
            duration,
            fingerprints: i64::from_ne_bytes(fp),
            path: path[..end].to_vec(),
        }
    }
}

impl Db {
    /// Stores or replaces the metadata row of recording `id`.
    pub fn store_meta_data(&mut self, id: u32, meta: &Metadata) {
        let bytes = meta.to_bytes();
        let (mut key, mut value) = (val(&id), bytes_val(&bytes));
        // SAFETY: key and value point to live buffers for the call.
        let rc = unsafe {
            mdb_put(
                self.txn,
                self.dbi_resource_map,
                &raw mut key,
                &raw mut value,
                0,
            )
        };
        check(ok(rc));
    }

    /// Removes the metadata row of recording `id`; a missing row is fatal.
    pub fn delete_meta_data(&mut self, id: u32) {
        let mut key = val(&id);
        // SAFETY: key points to a live u32; the data is ignored for this table.
        let rc = unsafe {
            mdb_del(
                self.txn,
                self.dbi_resource_map,
                &raw mut key,
                ptr::null_mut(),
            )
        };
        check(ok(rc));
    }

    /// The metadata row of recording `id`. A missing row prints a notice to
    /// standard output and yields `None`.
    pub fn find_meta_data(&mut self, id: u32) -> Option<Metadata> {
        match self.row(self.dbi_resource_map, val(&id)) {
            Ok(row) if row.len() >= METADATA_BYTES => Some(Metadata::from_bytes(row)),
            Err(MDB_NOTFOUND) => {
                cprint!("No meta data with key {} \n", id);
                None
            }
            _ => None,
        }
    }

    /// Whether recording `id` has a metadata row.
    pub fn has_meta_data(&mut self, id: u32) -> bool {
        self.row(self.dbi_resource_map, val(&id)).is_ok()
    }

    pub(super) fn walk_metadata(
        &mut self,
        mut visit: impl FnMut(u32, &Metadata),
    ) -> Result<(), c_int> {
        let mut cursor = Cursor::open(self.txn, self.dbi_resource_map)?;
        let mut rc = cursor.step(MDB_FIRST);
        while rc == 0 {
            let (key, row) = cursor.entry();
            let Ok(id) = key.try_into().map(u32::from_ne_bytes) else {
                return Err(MDB_CORRUPTED);
            };
            if row.len() != METADATA_BYTES {
                return Err(MDB_CORRUPTED);
            }
            visit(id, &Metadata::from_bytes(row));
            rc = cursor.step(MDB_NEXT);
        }
        if rc == MDB_NOTFOUND {
            Ok(())
        } else {
            Err(rc)
        }
    }

    /// Calls `visit` for every metadata row, in database order, until it
    /// returns false (`olaf_db_visit_metadata`). True when every row was
    /// visited.
    pub fn visit_metadata(&mut self, mut visit: impl FnMut(u32, &Metadata) -> bool) -> bool {
        let mut stopped = false;
        let walked = self.walk_metadata(|id, row| {
            if !stopped && !visit(id, row) {
                stopped = true;
            }
        });
        walked.is_ok() && !stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_bytes_truncates_oversized_path_and_keeps_nul_terminator() {
        let meta = Metadata {
            duration: 1.5,
            fingerprints: 7,
            path: vec![b'x'; PATH_BYTES + 5],
        };
        let bytes = meta.to_bytes();
        assert_eq!(bytes[METADATA_BYTES - 1], 0);
        let decoded = Metadata::from_bytes(&bytes);
        assert_eq!(decoded.duration.to_bits(), 1.5f32.to_bits());
        assert_eq!(decoded.fingerprints, 7);
        assert_eq!(decoded.path, vec![b'x'; PATH_BYTES - 1]);
    }

    #[test]
    fn from_bytes_never_reads_the_last_byte_as_path() {
        let row = [b'y'; METADATA_BYTES];
        let decoded = Metadata::from_bytes(&row);
        assert_eq!(decoded.path, vec![b'y'; PATH_BYTES - 1]);
    }

    #[test]
    fn to_bytes_keeps_a_path_of_the_longest_allowed_length_whole() {
        let meta = Metadata {
            duration: 0.0,
            fingerprints: 0,
            path: vec![b'z'; PATH_BYTES - 1],
        };
        let bytes = meta.to_bytes();
        assert_eq!(bytes[16 + PATH_BYTES - 2], b'z');
        assert_eq!(bytes[METADATA_BYTES - 1], 0);
        assert_eq!(Metadata::from_bytes(&bytes).path, meta.path);
    }
}
