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

//! LMDB-backed fingerprint index (`olaf_db.c`, `olaf_db_id.c`).
//!
//! The index uses the LMDB 1.0.4 sources vendored in `src/vendored/lmdb`,
//! compiled by `build.rs`, so the Rust and C versions share database files.
//! Three named databases live in one environment:
//!
//! * `olaf_fingerprints`: fingerprint hash -> `(t1 << 32) | recording id`,
//!   integer keys with sorted fixed-size duplicates;
//! * `olaf_resource_map`: recording id -> [`Metadata`] (528 bytes, C layout);
//! * `olaf_profile`: the extraction profile marker.

use std::ffi::c_int;
use std::ptr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::out;

mod cache;
mod environment;
#[allow(non_camel_case_types)]
mod ffi;
mod lmdb;
mod metadata;
mod profile;
mod range;
mod report;

pub use crate::meta::{identifier_id, string_hash, Metadata};
pub use metadata::METADATA_BYTES;
pub use report::{Stats, Storage};

use environment::{acquire, directory, release, Environment};
use ffi::{
    mdb_del, mdb_get, mdb_put, mdb_txn_abort, mdb_txn_begin, mdb_txn_commit, MDB_dbi, MDB_env,
    MDB_txn, MDB_val, MDB_INVALID, MDB_RDONLY, MDB_VERSION_MISMATCH,
};
use lmdb::{bytes_of, empty_val, ok, strerror, val, Cursor};

/// Prints a database error and exits with status -42, like `e_ctx`.
fn fail(code: c_int, operation: &str, folder: Option<&str>) -> ! {
    eprintln!("Database Error in '{operation}': {}", strerror(code));
    if let Some(folder) = folder {
        eprintln!("  Database folder: '{folder}'");
        if code == MDB_VERSION_MISMATCH || code == MDB_INVALID {
            eprintln!("  Olaf 3.4 requires LMDB 1.0. Back up older databases and reindex in a new folder or migrate with mdb_dump and mdb_load.");
        } else {
            eprintln!("  Hint: Ensure the folder exists and is writable (mkdir -p {folder})");
        }
    }
    out::exit(-42)
}

fn check<T>(result: Result<T, c_int>) -> T {
    result.unwrap_or_else(|code| fail(code, "database operation", None))
}

/// An open index with one transaction, read-only for queries. Only open index
/// files you trust.
pub struct Db {
    env: *mut MDB_env,
    txn: *mut MDB_txn,
    dbi_fps: MDB_dbi,
    dbi_resource_map: MDB_dbi,
    dbi_profile: MDB_dbi,
    readonly: bool,
    warning_given: bool,
    path: String,
    /// The shared environment; `None` for read views, which borrow another
    /// handle's.
    shared: Option<Arc<Environment>>,
    holds_writer: bool,
}

/// An index environment that worker threads can open read views on.
#[derive(Clone, Copy)]
pub struct SharedEnv {
    env: *mut MDB_env,
    dbi_fps: MDB_dbi,
    dbi_resource_map: MDB_dbi,
}

// SAFETY: an LMDB environment handle may be used from any thread, and the
// environment is opened with MDB_NOTLS, so each thread can hold its own read
// transaction. The owning `Db` outlives every view (scoped threads).
unsafe impl Send for SharedEnv {}
// SAFETY: as for Send: the handle is only read, and every thread opens its own
// read transaction on it.
unsafe impl Sync for SharedEnv {}

impl SharedEnv {
    /// A read-only handle with its own read transaction on the shared
    /// environment. Dropping it ends the transaction but keeps the
    /// environment open.
    #[must_use]
    pub fn read_view(&self) -> Db {
        let mut txn = ptr::null_mut();
        // SAFETY: env is open for the lifetime of the owning Db.
        let status = unsafe { mdb_txn_begin(self.env, ptr::null_mut(), MDB_RDONLY, &raw mut txn) };
        if status != 0 {
            fail(status, "mdb_txn_begin", None);
        }
        Db {
            env: self.env,
            txn,
            dbi_fps: self.dbi_fps,
            dbi_resource_map: self.dbi_resource_map,
            dbi_profile: 0,
            readonly: true,
            warning_given: false,
            path: String::new(),
            shared: None,
            holds_writer: false,
        }
    }
}

impl Db {
    /// Opens the index in `folder`. A read-only open requires an existing
    /// `data.mdb`; any failure prints the C diagnostics and exits. Handles
    /// on one folder share its environment; a writable handle waits until
    /// other writers in this process have finished.
    #[must_use]
    pub fn new(folder: &str, readonly: bool) -> Db {
        let (path, identity) = match directory(folder) {
            Ok(found) => found,
            Err(code) => fail(code, "database directory", Some(folder)),
        };
        let shared = match acquire(identity, path, readonly) {
            Ok(shared) => shared,
            Err(code) => fail(code, "environment/transaction open", Some(folder)),
        };
        let mut db = Db {
            env: shared.env,
            txn: ptr::null_mut(),
            dbi_fps: shared.dbi_fps,
            dbi_resource_map: shared.dbi_resource_map,
            dbi_profile: 0,
            readonly,
            warning_given: false,
            path: shared.path.clone(),
            shared: Some(shared),
            holds_writer: false,
        };
        let status = db.begin();
        if status != 0 {
            drop(db);
            fail(status, "environment/transaction open", Some(folder));
        }
        db
    }

    fn begin(&mut self) -> c_int {
        let Some(shared) = self.shared.clone() else {
            return libc::EINVAL;
        };
        if !self.readonly {
            shared.writer.lock();
            self.holds_writer = true;
            if let Err(code) = shared.ensure_profile_table() {
                return code;
            }
        }
        let snapshots = self.readonly.then(|| shared.snapshots());
        // SAFETY: the environment is open while this handle holds a reference.
        let status = unsafe {
            mdb_txn_begin(
                shared.env,
                ptr::null_mut(),
                if self.readonly { MDB_RDONLY } else { 0 },
                &raw mut self.txn,
            )
        };
        drop(snapshots);
        self.dbi_profile = shared.dbi_profile.load(Ordering::Acquire);
        status
    }

    /// Runs `f` holding the snapshot lock of the shared environment.
    fn writing<T>(&self, f: impl FnOnce() -> T) -> T {
        let guard = self.shared.as_ref().map(|s| s.snapshots());
        let result = f();
        drop(guard);
        result
    }

    fn row(&self, dbi: MDB_dbi, mut key: MDB_val) -> Result<&[u8], c_int> {
        let mut value = empty_val();
        // SAFETY: key points to a live buffer; LMDB fills value with bytes in
        // the map, which stay put until this handle writes or ends.
        unsafe {
            ok(mdb_get(self.txn, dbi, &raw mut key, &raw mut value))?;
            Ok(bytes_of(&value))
        }
    }

    fn put_posting(&self, key: u64, value: u64) -> c_int {
        let (mut key, mut value) = (val(&key), val(&value));
        // SAFETY: key and value point to live u64s for the call.
        unsafe { mdb_put(self.txn, self.dbi_fps, &raw mut key, &raw mut value, 0) }
    }

    /// Adds fingerprint postings. Errors are ignored, as in C.
    pub fn store(&mut self, keys: &[u64], values: &[u64]) {
        self.writing(|| {
            for (k, v) in keys.iter().zip(values) {
                self.put_posting(*k, *v);
            }
        });
    }

    /// Removes fingerprint postings. Missing postings are ignored.
    pub fn delete(&mut self, keys: &[u64], values: &[u64]) {
        self.writing(|| {
            for (k, v) in keys.iter().zip(values) {
                let (mut key, mut value) = (val(k), val(v));
                // SAFETY: key and value point to live u64s for the call.
                unsafe { mdb_del(self.txn, self.dbi_fps, &raw mut key, &raw mut value) };
            }
        });
    }

    /// Collects the posting values for keys in `start..=stop`, skipping zero
    /// values, into `results`. Returns how many were written.
    pub fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        let mut cursor = check(Cursor::open(self.txn, self.dbi_fps));
        let mut found = 0;
        cursor.seek(&start);
        while let Some((key, value)) = cursor.posting() {
            if key > stop {
                break;
            }
            if found >= results.len() {
                self.warn_results_full(results.len());
                break;
            }
            if value != 0 {
                results[found] = value;
                found += 1;
            }
            if cursor.next_posting() != 0 {
                break;
            }
        }
        found
    }

    fn warn_results_full(&mut self, room: usize) {
        if !self.warning_given {
            self.warning_given = true;
            crate::ceprintln!("Warning: Results full, expected less than {} hash collisions, configure config->maxDBCollisions to a higher number for larger indexex ", room);
        }
    }

    /// The environment, for read views on other threads (see
    /// [`SharedEnv::read_view`]).
    ///
    /// # Panics
    ///
    /// When the handle is writable.
    #[must_use]
    pub fn share(&self) -> SharedEnv {
        assert!(self.readonly && self.shared.is_some());
        SharedEnv {
            env: self.env,
            dbi_fps: self.dbi_fps,
            dbi_resource_map: self.dbi_resource_map,
        }
    }

    /// Commits (or, read-only, ends) the transaction and closes the index.
    pub fn destroy(self) {
        self.finish(true);
    }

    /// Discards changes and closes the index.
    pub fn abort(self) {
        self.finish(false);
    }

    fn finish(mut self, commit: bool) {
        let mut status = 0;
        self.writing(|| {
            // SAFETY: the transaction is owned by this handle.
            unsafe {
                if !commit || self.readonly {
                    mdb_txn_abort(self.txn);
                } else {
                    status = mdb_txn_commit(self.txn);
                }
            }
        });
        self.txn = ptr::null_mut();
        // Commit consumes the transaction even on failure; never abort it again.
        if status != 0 {
            crate::ceprintln!("Database commit failed for '{}'", self.path);
        }
        self.close();
        if status != 0 {
            fail(status, "mdb_txn_commit", None);
        }
    }

    /// Releases the writer lock and this handle's use of the environment.
    fn close(&mut self) {
        if let Some(shared) = self.shared.take() {
            if self.holds_writer {
                self.holds_writer = false;
                shared.writer.unlock();
            }
            release(&shared);
        }
        self.env = ptr::null_mut();
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        if !self.txn.is_null() {
            self.writing(|| {
                // SAFETY: only reached for handles that were not finished explicitly.
                unsafe { mdb_txn_abort(self.txn) };
            });
            self.txn = ptr::null_mut();
        }
        self.close();
    }
}

impl crate::index::Index for Db {
    fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        Db::find(self, start, stop, results)
    }

    fn find_meta_data(&mut self, id: u32) -> Option<Metadata> {
        Db::find_meta_data(self, id)
    }
}

impl crate::index::Store for Db {
    fn store(&mut self, keys: &[u64], values: &[u64]) {
        Db::store(self, keys, values);
    }

    fn store_meta_data(&mut self, id: u32, meta: &Metadata) {
        Db::store_meta_data(self, id, meta);
    }
}

#[cfg(test)]
#[path = "db_tests.rs"]
mod tests;
