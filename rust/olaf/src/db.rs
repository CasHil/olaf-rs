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
//!
//! Only open index files you trust.

use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use crate::cfmt::fx;
use crate::cprint;
use crate::out;

mod range;

#[allow(non_camel_case_types)]
mod ffi {
    use std::ffi::{c_char, c_int, c_uint, c_void};

    pub type MDB_dbi = c_uint;
    #[repr(C)]
    pub struct MDB_env {
        _p: [u8; 0],
    }
    #[repr(C)]
    pub struct MDB_txn {
        _p: [u8; 0],
    }
    #[repr(C)]
    pub struct MDB_cursor {
        _p: [u8; 0],
    }
    #[repr(C)]
    pub struct MDB_val {
        pub mv_size: usize,
        pub mv_data: *mut c_void,
    }
    #[repr(C)]
    #[derive(Default)]
    pub struct MDB_stat {
        pub ms_psize: c_uint,
        pub ms_depth: c_uint,
        pub ms_branch_pages: usize,
        pub ms_leaf_pages: usize,
        pub ms_overflow_pages: usize,
        pub ms_entries: usize,
    }

    pub const MDB_RDONLY: c_uint = 0x20000;
    pub const MDB_NOTLS: c_uint = 0x200000;
    pub const MDB_DUPSORT: c_uint = 0x04;
    pub const MDB_INTEGERKEY: c_uint = 0x08;
    pub const MDB_DUPFIXED: c_uint = 0x10;
    pub const MDB_INTEGERDUP: c_uint = 0x20;
    pub const MDB_CREATE: c_uint = 0x40000;
    pub const MDB_NOOVERWRITE: c_uint = 0x10;
    pub const MDB_NOTFOUND: c_int = -30798;
    pub const MDB_CORRUPTED: c_int = -30796;
    pub const MDB_VERSION_MISMATCH: c_int = -30794;
    pub const MDB_INVALID: c_int = -30793;

    pub const MDB_FIRST: c_int = 0;
    pub const MDB_NEXT: c_int = 8;
    pub const MDB_NEXT_DUP: c_int = 9;
    pub const MDB_SET_RANGE: c_int = 17;

    extern "C" {
        pub fn mdb_strerror(err: c_int) -> *const c_char;
        pub fn mdb_env_create(env: *mut *mut MDB_env) -> c_int;
        pub fn mdb_env_set_maxreaders(env: *mut MDB_env, readers: c_uint) -> c_int;
        pub fn mdb_env_set_mapsize(env: *mut MDB_env, size: usize) -> c_int;
        pub fn mdb_env_set_maxdbs(env: *mut MDB_env, dbs: MDB_dbi) -> c_int;
        pub fn mdb_env_open(
            env: *mut MDB_env,
            path: *const c_char,
            flags: c_uint,
            mode: u32,
        ) -> c_int;
        pub fn mdb_env_close(env: *mut MDB_env);
        pub fn mdb_txn_begin(
            env: *mut MDB_env,
            parent: *mut MDB_txn,
            flags: c_uint,
            txn: *mut *mut MDB_txn,
        ) -> c_int;
        pub fn mdb_txn_commit(txn: *mut MDB_txn) -> c_int;
        pub fn mdb_txn_abort(txn: *mut MDB_txn);
        pub fn mdb_dbi_open(
            txn: *mut MDB_txn,
            name: *const c_char,
            flags: c_uint,
            dbi: *mut MDB_dbi,
        ) -> c_int;
        pub fn mdb_stat(txn: *mut MDB_txn, dbi: MDB_dbi, stat: *mut MDB_stat) -> c_int;
        pub fn mdb_get(
            txn: *mut MDB_txn,
            dbi: MDB_dbi,
            key: *mut MDB_val,
            data: *mut MDB_val,
        ) -> c_int;
        pub fn mdb_put(
            txn: *mut MDB_txn,
            dbi: MDB_dbi,
            key: *mut MDB_val,
            data: *mut MDB_val,
            flags: c_uint,
        ) -> c_int;
        pub fn mdb_del(
            txn: *mut MDB_txn,
            dbi: MDB_dbi,
            key: *mut MDB_val,
            data: *mut MDB_val,
        ) -> c_int;
        pub fn mdb_cursor_open(
            txn: *mut MDB_txn,
            dbi: MDB_dbi,
            cursor: *mut *mut MDB_cursor,
        ) -> c_int;
        pub fn mdb_cursor_close(cursor: *mut MDB_cursor);
        pub fn mdb_cursor_get(
            cursor: *mut MDB_cursor,
            key: *mut MDB_val,
            data: *mut MDB_val,
            op: c_int,
        ) -> c_int;
    }
}

use ffi::*;

/// Size of the stored metadata row: `float duration`, padding, `long
/// fingerprints` and `char path[512]`, as laid out by a 64-bit C compiler.
pub const METADATA_BYTES: usize = 528;

pub use crate::meta::Metadata;
use crate::meta::PATH_BYTES;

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

fn strerror(code: c_int) -> String {
    // SAFETY: mdb_strerror returns a static or thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(mdb_strerror(code)) }
        .to_string_lossy()
        .into_owned()
}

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

fn check(code: c_int) {
    if code != 0 {
        fail(code, "database operation", None);
    }
}

fn val<T>(v: &T) -> MDB_val {
    MDB_val {
        mv_size: std::mem::size_of::<T>(),
        mv_data: v as *const T as *mut c_void,
    }
}

fn read_u64(v: &MDB_val) -> u64 {
    // SAFETY: callers pass values LMDB returned for 8-byte keys or data items.
    unsafe { ptr::read_unaligned(v.mv_data as *const u64) }
}

/// A binary lock that can be released by a different call than the one that
/// took it: a writer holds it from `mdb_txn_begin` until commit or abort.
struct Gate {
    held: Mutex<bool>,
    free: Condvar,
}

impl Gate {
    fn new() -> Gate {
        Gate {
            held: Mutex::new(false),
            free: Condvar::new(),
        }
    }

    fn lock(&self) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        while *held {
            held = self.free.wait(held).unwrap_or_else(PoisonError::into_inner);
        }
        *held = true;
    }

    fn unlock(&self) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.free.notify_one();
    }
}

/// Which folder an environment belongs to: device and inode where there are
/// such, else the resolved path.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Identity {
    #[cfg(unix)]
    Inode(u64, u64),
    #[cfg(not(unix))]
    Path(std::path::PathBuf),
}

/// The LMDB environment of one database folder, shared by every handle in
/// the process (`Olaf_DB_Environment`). LMDB must not open a file twice in
/// one process: closing one copy drops the locks of the other. So threads
/// that open the same index share this.
struct Environment {
    identity: Identity,
    path: String,
    env: *mut MDB_env,
    dbi_fps: MDB_dbi,
    dbi_resource_map: MDB_dbi,
    /// 0 while the index has no profile table (an older index opened
    /// read-only); set when a writer creates it.
    dbi_profile: AtomicU32,
    /// Serializes writers before `mdb_txn_begin`.
    writer: Gate,
    /// Orders snapshot begins and ends with writes, as `olaf_db.c` does.
    snapshots: Mutex<()>,
}

// SAFETY: an LMDB environment may be used from any thread; it is opened with
// MDB_NOTLS so each thread can hold its own read transaction. Everything else
// here is synchronized.
unsafe impl Send for Environment {}
// SAFETY: as for Send.
unsafe impl Sync for Environment {}

impl Environment {
    fn snapshots(&self) -> MutexGuard<'_, ()> {
        self.snapshots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Open environments and how many handles use each.
static ENVIRONMENTS: Mutex<Vec<(Arc<Environment>, usize)>> = Mutex::new(Vec::new());

fn environments() -> MutexGuard<'static, Vec<(Arc<Environment>, usize)>> {
    ENVIRONMENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The resolved path and identity of the database folder
/// (`olaf_db_directory`).
fn directory(folder: &str) -> Result<(String, Identity), c_int> {
    let path = std::fs::canonicalize(folder).map_err(|e| os_error(&e))?;
    let meta = std::fs::metadata(&path).map_err(|e| os_error(&e))?;
    if !meta.is_dir() {
        return Err(libc::ENOTDIR);
    }
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        Identity::Inode(meta.dev(), meta.ino())
    };
    #[cfg(not(unix))]
    let identity = Identity::Path(path.clone());
    Ok((path.to_string_lossy().into_owned(), identity))
}

/// Opens the environment and its tables (`olaf_db_environment_init`). A
/// read-only open needs an existing `data.mdb` and creates nothing.
fn open_environment(
    identity: Identity,
    path: String,
    readonly: bool,
) -> Result<Environment, c_int> {
    if readonly {
        if let Err(e) = std::fs::metadata(format!("{path}/data.mdb")) {
            return Err(os_error(&e));
        }
    }
    let cpath = CString::new(path.as_bytes()).map_err(|_| libc::EINVAL)?;
    let mut shared = Environment {
        identity,
        path,
        env: ptr::null_mut(),
        dbi_fps: 0,
        dbi_resource_map: 0,
        dbi_profile: AtomicU32::new(0),
        writer: Gate::new(),
        snapshots: Mutex::new(()),
    };
    // SAFETY: plain LMDB calls with valid pointers; errors are returned and
    // a partly opened environment is closed.
    let status = unsafe {
        let mut status = mdb_env_create(&raw mut shared.env);
        if status == 0 {
            status = mdb_env_set_maxreaders(shared.env, 1024);
        }
        if status == 0 {
            status = mdb_env_set_mapsize(shared.env, 1024 * 1024 * 1024 * 1024);
        }
        if status == 0 {
            status = mdb_env_set_maxdbs(shared.env, 3);
        }
        if status == 0 {
            status = mdb_env_open(shared.env, cpath.as_ptr(), MDB_NOTLS, 0o664);
        }
        let mut txn = ptr::null_mut();
        if status == 0 {
            status = mdb_txn_begin(
                shared.env,
                ptr::null_mut(),
                if readonly { MDB_RDONLY } else { 0 },
                &mut txn,
            );
        }
        let create = if readonly { 0 } else { MDB_CREATE };
        if status == 0 {
            status = mdb_dbi_open(
                txn,
                c"olaf_fingerprints".as_ptr(),
                MDB_INTEGERKEY | MDB_DUPSORT | MDB_DUPFIXED | MDB_INTEGERDUP | create,
                &raw mut shared.dbi_fps,
            );
        }
        if status == 0 {
            status = mdb_dbi_open(
                txn,
                c"olaf_resource_map".as_ptr(),
                MDB_INTEGERKEY | create,
                &raw mut shared.dbi_resource_map,
            );
        }
        if status == 0 {
            let mut profile: MDB_dbi = 0;
            status = mdb_dbi_open(txn, c"olaf_profile".as_ptr(), create, &raw mut profile);
            if readonly && status == MDB_NOTFOUND {
                profile = 0;
                status = 0;
            }
            *shared.dbi_profile.get_mut() = profile;
        }
        // Commit even the initial read transaction: this publishes DBI handles.
        if status == 0 {
            status = mdb_txn_commit(txn);
        } else if !txn.is_null() {
            mdb_txn_abort(txn);
        }
        if status != 0 && !shared.env.is_null() {
            mdb_env_close(shared.env);
            shared.env = ptr::null_mut();
        }
        status
    };
    if status == 0 {
        Ok(shared)
    } else {
        Err(status)
    }
}

/// The shared environment of a folder, opened on first use.
fn acquire(identity: Identity, path: String, readonly: bool) -> Result<Arc<Environment>, c_int> {
    let mut list = environments();
    if let Some((shared, references)) = list.iter_mut().find(|(s, _)| s.identity == identity) {
        *references += 1;
        return Ok(Arc::clone(shared));
    }
    let shared = Arc::new(open_environment(identity, path, readonly)?);
    list.push((Arc::clone(&shared), 1));
    Ok(shared)
}

/// Drops one use of `shared`, closing the environment after the last.
fn release(shared: &Arc<Environment>) {
    let mut list = environments();
    let Some(at) = list.iter().position(|(s, _)| Arc::ptr_eq(s, shared)) else {
        return;
    };
    list[at].1 -= 1;
    if list[at].1 == 0 {
        let (shared, _) = list.swap_remove(at);
        // SAFETY: no handle uses the environment any more; the registry lock
        // keeps new handles out until it is closed.
        unsafe { mdb_env_close(shared.env) };
    }
}

/// Sizes of the fingerprint table and its file (`Olaf_DB_Storage`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Storage {
    /// Size of `data.mdb`, including reusable pages.
    pub file_bytes: u64,
    /// Entries in the fingerprint tree.
    pub entries: u64,
    /// Bytes per page.
    pub page_size: u32,
    /// Fingerprint tree depth.
    pub depth: u32,
}

/// Totals over the metadata table (`Olaf_DB_Stats`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub song_count: u32,
    pub total_duration: f32,
    pub total_fingerprints: i64,
}

/// An open index with one transaction, read-only for queries.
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
    pub fn read_view(&self) -> Db {
        let mut txn = ptr::null_mut();
        // SAFETY: env is open for the lifetime of the owning Db.
        let status = unsafe { mdb_txn_begin(self.env, ptr::null_mut(), MDB_RDONLY, &mut txn) };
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

fn os_error(e: &std::io::Error) -> c_int {
    e.raw_os_error().unwrap_or(libc::EIO)
}

impl Db {
    /// Opens the index in `folder`. A read-only open requires an existing
    /// `data.mdb`; any failure prints the C diagnostics and exits. Handles
    /// on one folder share its environment; a writable handle waits until
    /// other writers in this process have finished.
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
            if shared.dbi_profile.load(Ordering::Acquire) == 0 {
                // A read-only open came first on an index without a profile
                // table: publish it in a transaction of its own.
                let _snapshots = shared.snapshots();
                let mut setup = ptr::null_mut();
                // SAFETY: plain LMDB calls on the shared environment.
                let status = unsafe {
                    let mut status = mdb_txn_begin(shared.env, ptr::null_mut(), 0, &raw mut setup);
                    if status == 0 {
                        let mut profile: MDB_dbi = 0;
                        status = mdb_dbi_open(
                            setup,
                            c"olaf_profile".as_ptr(),
                            MDB_CREATE,
                            &raw mut profile,
                        );
                        if status == 0 {
                            status = mdb_txn_commit(setup);
                        } else {
                            mdb_txn_abort(setup);
                        }
                        if status == 0 {
                            shared.dbi_profile.store(profile, Ordering::Release);
                        }
                    }
                    status
                };
                if status != 0 {
                    return status;
                }
            }
        }
        let snapshots = self.readonly.then(|| shared.snapshots());
        // SAFETY: the environment is open while this handle holds a reference.
        let status = unsafe {
            mdb_txn_begin(
                shared.env,
                ptr::null_mut(),
                if self.readonly { MDB_RDONLY } else { 0 },
                &mut self.txn,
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
    /// Adds fingerprint postings. Errors are ignored, as in C.
    pub fn store(&mut self, keys: &[u64], values: &[u64]) {
        self.writing(|| {
            for (k, v) in keys.iter().zip(values) {
                let (mut key, mut value) = (val(k), val(v));
                // SAFETY: key and value point to live u64s for the call.
                unsafe { mdb_put(self.txn, self.dbi_fps, &raw mut key, &raw mut value, 0) };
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

    /// Stores or replaces the metadata row of recording `id`.
    pub fn store_meta_data(&mut self, id: u32, meta: &Metadata) {
        let bytes = meta.to_bytes();
        let mut key = val(&id);
        let mut value = MDB_val {
            mv_size: METADATA_BYTES,
            mv_data: bytes.as_ptr() as *mut c_void,
        };
        // SAFETY: key and value point to live buffers for the call.
        check(unsafe { mdb_put(self.txn, self.dbi_resource_map, &mut key, &mut value, 0) });
    }

    /// Removes the metadata row of recording `id`; a missing row is fatal.
    pub fn delete_meta_data(&mut self, id: u32) {
        let mut key = val(&id);
        // SAFETY: key points to a live u32; the data is ignored for this table.
        check(unsafe { mdb_del(self.txn, self.dbi_resource_map, &mut key, ptr::null_mut()) });
    }

    /// The metadata row of recording `id`. A missing row prints a notice to
    /// standard output and yields `None`.
    pub fn find_meta_data(&mut self, id: u32) -> Option<Metadata> {
        let mut key = val(&id);
        let mut value = MDB_val {
            mv_size: 0,
            mv_data: ptr::null_mut(),
        };
        // SAFETY: LMDB fills value with a pointer into the map.
        let rc = unsafe { mdb_get(self.txn, self.dbi_resource_map, &mut key, &mut value) };
        if rc == 0 && value.mv_size >= METADATA_BYTES {
            // SAFETY: the row has METADATA_BYTES bytes.
            let bytes =
                unsafe { std::slice::from_raw_parts(value.mv_data as *const u8, METADATA_BYTES) };
            return Some(Metadata::from_bytes(bytes));
        }
        if rc == MDB_NOTFOUND {
            cprint!("No meta data with key {} \n", id);
        }
        None
    }

    /// Whether recording `id` has a metadata row.
    pub fn has_meta_data(&mut self, id: u32) -> bool {
        let mut key = val(&id);
        let mut value = MDB_val {
            mv_size: 0,
            mv_data: ptr::null_mut(),
        };
        // SAFETY: LMDB fills value with a pointer into the map.
        unsafe { mdb_get(self.txn, self.dbi_resource_map, &mut key, &mut value) == 0 }
    }

    /// Collects the posting values for keys in `start..=stop`, skipping zero
    /// values, into `results`. Returns how many were written.
    pub fn find(&mut self, start: u64, stop: u64, results: &mut [u64]) -> usize {
        let mut cursor = ptr::null_mut();
        // SAFETY: plain LMDB cursor calls on this handle's transaction.
        unsafe {
            check(mdb_cursor_open(self.txn, self.dbi_fps, &mut cursor));
            let start_key = start;
            let zero = 0u64;
            let mut key = val(&start_key);
            let mut value = val(&zero);
            let mut index = 0;
            let mut rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_SET_RANGE);
            loop {
                let k = read_u64(&key);
                let v = read_u64(&value);
                if k > stop {
                    break;
                }
                if index >= results.len() {
                    if !self.warning_given {
                        self.warning_given = true;
                        crate::ceprintln!("Warning: Results full, expected less than {} hash collisions, configure config->maxDBCollisions to a higher number for larger indexex ", results.len());
                    }
                    break;
                }
                if v != 0 {
                    results[index] = v;
                    index += 1;
                }
                rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT_DUP);
                if rc == MDB_NOTFOUND {
                    rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT);
                }
                if rc != 0 {
                    break;
                }
            }
            let _ = rc;
            mdb_cursor_close(cursor);
            index
        }
    }

    fn walk_metadata(&mut self, mut visit: impl FnMut(u32, &Metadata)) -> c_int {
        let mut cursor = ptr::null_mut();
        // SAFETY: plain LMDB cursor calls on this handle's transaction.
        unsafe {
            let mut rc = mdb_cursor_open(self.txn, self.dbi_resource_map, &mut cursor);
            if rc != 0 {
                return rc;
            }
            let mut key = MDB_val {
                mv_size: 0,
                mv_data: ptr::null_mut(),
            };
            let mut value = MDB_val {
                mv_size: 0,
                mv_data: ptr::null_mut(),
            };
            rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_FIRST);
            while rc == 0 {
                if key.mv_size != 4 || value.mv_size != METADATA_BYTES {
                    rc = MDB_CORRUPTED;
                    break;
                }
                let id = ptr::read_unaligned(key.mv_data as *const u32);
                let bytes = std::slice::from_raw_parts(value.mv_data as *const u8, METADATA_BYTES);
                visit(id, &Metadata::from_bytes(bytes));
                rc = mdb_cursor_get(cursor, &mut key, &mut value, MDB_NEXT);
            }
            mdb_cursor_close(cursor);
            if rc == MDB_NOTFOUND {
                0
            } else {
                rc
            }
        }
    }

    fn file_bytes(&self) -> Option<u64> {
        std::fs::metadata(format!("{}/data.mdb", self.path))
            .ok()
            .map(|m| m.len())
    }

    fn print_meta_data_stats(&mut self, verbose: bool) {
        let (mut songs, mut duration, mut fingerprints) = (0u32, 0f32, 0i64);
        let rc = self.walk_metadata(|id, row| {
            if verbose {
                if songs == 0 {
                    cprint!("  key  \tduration(s)\tPrints(#)\tPrints(#/s)\tpath\n");
                }
                let rate = if row.duration > 0.0 {
                    row.fingerprints as f32 / row.duration
                } else {
                    0.0
                };
                cprint!(
                    "{:>12}\t{}s\t{:>6}fps\t{}fps/s\t'",
                    id,
                    fx(row.duration, 3),
                    row.fingerprints,
                    fx(rate, 3)
                );
                out::write_bytes(&row.path);
                cprint!("'\n");
            }
            duration += row.duration;
            fingerprints += row.fingerprints;
            songs += 1;
        });
        check(rc);
        if songs == 0 {
            cprint!("Number of songs (#):\t{}\n", 0);
            cprint!("Total duration (s):\t{}\n", fx(0.0, 3));
            cprint!("Avg prints/s (fp/s):\t{}\n", fx(0.0, 3));
            return;
        }
        let per_second = fingerprints as f32 / duration;
        cprint!("Number of songs (#):\t{}\n", songs);
        cprint!("Total duration (s):\t{}\n", fx(duration, 3));
        cprint!("Avg prints/s (fp/s):\t{}\n", fx(per_second, 3));
        cprint!("\n");
    }

    /// Prints LMDB statistics and the indexed recordings (`olaf_db_stats`).
    pub fn stats(&mut self) {
        let mut stats = MDB_stat::default();
        // SAFETY: stat is a valid out pointer.
        let err = unsafe { mdb_stat(self.txn, self.dbi_fps, &mut stats) };
        if err != 0 {
            eprintln!("Can't retrieve the database statistics: {}", strerror(err));
            return;
        }
        cprint!("[MDB database statistics]\n");
        cprint!("=========================\n");
        cprint!("> Size of database page:        {}\n", stats.ms_psize);
        cprint!("> Depth of the B-tree:          {}\n", stats.ms_depth);
        cprint!(
            "> Number of items in databases: {}\n",
            stats.ms_entries as c_int
        );
        let bytes = self.file_bytes().unwrap_or(0);
        cprint!(
            "> File size of the databases:   {}MB\n",
            bytes / (1024 * 1024)
        );
        cprint!("=========================\n\n");
        self.print_meta_data_stats(true);
    }

    /// Totals over the metadata table (`olaf_db_stats_struct`). A damaged
    /// table is fatal, as in C.
    pub fn stats_struct(&mut self) -> Stats {
        let mut stats = Stats::default();
        let rc = self.walk_metadata(|_, row| {
            stats.total_duration += row.duration;
            stats.total_fingerprints += row.fingerprints;
            stats.song_count += 1;
        });
        check(rc);
        stats
    }

    /// Calls `visit` for every metadata row, in database order, until it
    /// returns false (`olaf_db_visit_metadata`). True when every row was
    /// visited.
    pub fn visit_metadata(&mut self, mut visit: impl FnMut(u32, &Metadata) -> bool) -> bool {
        let mut stopped = false;
        let rc = self.walk_metadata(|id, row| {
            if !stopped && !visit(id, row) {
                stopped = true;
            }
        });
        rc == 0 && !stopped
    }

    /// File and tree sizes of the fingerprint table (`olaf_db_storage`).
    pub fn storage(&mut self) -> Option<Storage> {
        let mut stats = MDB_stat::default();
        // SAFETY: stat is a valid out pointer.
        if unsafe { mdb_stat(self.txn, self.dbi_fps, &raw mut stats) } != 0 {
            return None;
        }
        Some(Storage {
            file_bytes: self.file_bytes()?,
            entries: stats.ms_entries as u64,
            page_size: stats.ms_psize,
            depth: stats.ms_depth,
        })
    }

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
        let name = b"extraction";
        let mut key = MDB_val {
            mv_size: name.len(),
            mv_data: name.as_ptr() as *mut c_void,
        };
        let mut actual = MDB_val {
            mv_size: 0,
            mv_data: ptr::null_mut(),
        };
        // SAFETY: LMDB fills actual with a pointer into the map.
        let rc = unsafe { mdb_get(self.txn, self.dbi_profile, &raw mut key, &raw mut actual) };
        if rc == 0 {
            // SAFETY: LMDB returned mv_size readable bytes.
            let stored =
                unsafe { std::slice::from_raw_parts(actual.mv_data as *const u8, actual.mv_size) };
            if stored == profile.as_bytes() {
                return true;
            }
            let shown = &stored[..stored.len().min(256)];
            out::flush();
            let mut line = format!("Olaf extraction profile mismatch (expected {profile}, stored ")
                .into_bytes();
            // %.*s stops at a NUL byte.
            line.extend(shown.iter().take_while(|&&b| b != 0));
            line.extend_from_slice(b")\n");
            crate::out::write_stderr(&line);
            return false;
        }
        if rc != MDB_NOTFOUND {
            return false;
        }
        let (mut fps, mut resources) = (MDB_stat::default(), MDB_stat::default());
        // SAFETY: the out pointers are valid.
        if unsafe {
            mdb_stat(self.txn, self.dbi_fps, &raw mut fps) != 0
                || mdb_stat(self.txn, self.dbi_resource_map, &raw mut resources) != 0
        } {
            return false;
        }
        if fps.ms_entries != 0 || resources.ms_entries != 0 {
            return legacy;
        }
        if self.readonly {
            return true; // Empty, unmarked database.
        }
        let mut expected = MDB_val {
            mv_size: profile.len(),
            mv_data: profile.as_ptr() as *mut c_void,
        };
        let dbi = self.dbi_profile;
        // SAFETY: key and value point to live buffers for the call.
        let rc = self.writing(|| unsafe {
            mdb_put(
                self.txn,
                dbi,
                &raw mut key,
                &raw mut expected,
                MDB_NOOVERWRITE,
            )
        });
        rc == 0
    }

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
            let (mut k, mut v) = (val(&key), val(&value));
            // SAFETY: key and value point to live u64s for the call.
            let rc = self
                .writing(|| unsafe { mdb_put(self.txn, self.dbi_fps, &raw mut k, &raw mut v, 0) });
            if rc != 0 {
                return false;
            }
        }
        lines.rest.is_empty()
    }

    /// The environment, for read views on other threads (see
    /// [`SharedEnv::read_view`]). Only for read-only handles.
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
/// Splits a cache file into lines the way `fgets` with a 512-byte buffer
/// and the C checks see them: a line must end in a newline (a partial last
/// row is a truncated cache) and fit in 511 bytes; a trailing CR is dropped.
struct CacheLines<'a> {
    rest: &'a [u8],
}

impl<'a> CacheLines<'a> {
    fn next(&mut self) -> Option<&'a [u8]> {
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
fn cache_row(line: &[u8], full: bool) -> Option<(u64, u64)> {
    let columns = if full { 10 } else { 2 };
    let mut at = 0;
    let (mut key, mut time) = (0, 0);
    let skip_blanks = |at: &mut usize| {
        while matches!(line.get(*at), Some(b' ' | b'\t')) {
            *at += 1;
        }
    };
    for i in 0..columns {
        skip_blanks(&mut at);
        if !line.get(at).is_some_and(u8::is_ascii_digit) {
            return None;
        }
        if i != 0 && i % 3 == 0 {
            let (value, used) = crate::cfmt::strtod(&line[at..]);
            if !value.is_finite() {
                return None;
            }
            at += used;
        } else {
            let start = at;
            while line.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            // strtoull: digits only here (the sign was excluded above);
            // overflow sets errno.
            let value: u64 = std::str::from_utf8(&line[start..at]).ok()?.parse().ok()?;
            if i != 0 && value > u64::from(u32::MAX) {
                return None;
            }
            if i == 0 {
                key = value;
            } else if i == 1 {
                time = value;
            }
        }
        skip_blanks(&mut at);
        if i + 1 == columns {
            return (at == line.len()).then_some((key, time));
        }
        if line.get(at) != Some(&b',') {
            return None;
        }
        at += 1;
    }
    None
}

pub use crate::meta::{identifier_id, string_hash};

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

#[allow(dead_code)]
fn _assert_types(_: c_char, _: c_uint) {}

#[cfg(test)]
#[path = "db_tests.rs"]
mod tests;
