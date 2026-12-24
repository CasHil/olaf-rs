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

//! The extraction profile marker: which settings an index was built with.

use super::ffi::{mdb_put, MDB_NOOVERWRITE, MDB_NOTFOUND};
use super::lmdb::{bytes_val, table_stat};
use super::Db;
use crate::out;

const KEY: &[u8] = b"extraction";

impl Db {
    /// Checks the extraction profile the index was built with, and marks
    /// an empty writable index with `profile` (`olaf_db_profile`). An index
    /// with entries but no profile is accepted only when `legacy` is set.
    /// A mismatch is reported on standard error.
    pub fn profile(&mut self, profile: &str, legacy: bool) -> bool {
        if profile.is_empty() {
            return false;
        }
        if self.dbi_profile == 0 {
            return legacy && self.readonly;
        }
        match self.row(self.dbi_profile, bytes_val(KEY)) {
            Ok(stored) if stored == profile.as_bytes() => true,
            Ok(stored) => {
                report_mismatch(profile, stored);
                false
            }
            Err(MDB_NOTFOUND) => self.accept_unmarked(profile, legacy),
            Err(_) => false,
        }
    }

    fn accept_unmarked(&mut self, profile: &str, legacy: bool) -> bool {
        let entries = |dbi| table_stat(self.txn, dbi).map(|stat| stat.ms_entries);
        match (entries(self.dbi_fps), entries(self.dbi_resource_map)) {
            (Ok(0), Ok(0)) => self.readonly || self.mark(profile),
            (Ok(_), Ok(_)) => legacy,
            _ => false,
        }
    }

    fn mark(&mut self, profile: &str) -> bool {
        let (mut key, mut value) = (bytes_val(KEY), bytes_val(profile.as_bytes()));
        // SAFETY: key and value point to live buffers for the call.
        let rc = self.writing(|| unsafe {
            mdb_put(
                self.txn,
                self.dbi_profile,
                &raw mut key,
                &raw mut value,
                MDB_NOOVERWRITE,
            )
        });
        rc == 0
    }
}

fn report_mismatch(expected: &str, stored: &[u8]) {
    out::flush();
    let mut line =
        format!("Olaf extraction profile mismatch (expected {expected}, stored ").into_bytes();
    // %.*s stops at a NUL byte.
    line.extend(stored.iter().take(256).take_while(|&&b| b != 0));
    line.extend_from_slice(b")\n");
    out::write_stderr(&line);
}
