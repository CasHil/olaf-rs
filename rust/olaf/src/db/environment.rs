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

//! The LMDB environments of the index folders in use, each opened once per
//! process and shared by its handles (`Olaf_DB_Environment`).

use std::ffi::{c_int, CStr, CString};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use super::ffi::{
    mdb_env_close, mdb_env_create, mdb_env_open, mdb_env_set_mapsize, mdb_env_set_maxdbs,
    mdb_env_set_maxreaders, MDB_dbi, MDB_env, MDB_CREATE, MDB_DUPFIXED, MDB_DUPSORT,
    MDB_INTEGERDUP, MDB_INTEGERKEY, MDB_NOTFOUND, MDB_NOTLS, MDB_RDONLY,
};
use super::lmdb::{in_transaction, ok, open_table};

const FINGERPRINTS: &CStr = c"olaf_fingerprints";
const RESOURCES: &CStr = c"olaf_resource_map";
const PROFILES: &CStr = c"olaf_profile";
const MAP_BYTES: usize = 1 << 40;

/// A binary lock that can be released by a different call than the one that
/// took it: a writer holds it from `mdb_txn_begin` until commit or abort.
pub(super) struct Gate {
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

    pub(super) fn lock(&self) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        while *held {
            held = self.free.wait(held).unwrap_or_else(PoisonError::into_inner);
        }
        *held = true;
    }

    pub(super) fn unlock(&self) {
        *self.held.lock().unwrap_or_else(PoisonError::into_inner) = false;
        self.free.notify_one();
    }
}

/// Which folder an environment belongs to: device and inode where there are
/// such, else the resolved path.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Identity {
    #[cfg(unix)]
    Inode(u64, u64),
    #[cfg(not(unix))]
    Path(std::path::PathBuf),
}

/// The LMDB environment of one database folder, shared by every handle in
/// the process (`Olaf_DB_Environment`). LMDB must not open a file twice in
/// one process: closing one copy drops the locks of the other. So threads
/// that open the same index share this.
pub(super) struct Environment {
    pub(super) identity: Identity,
    pub(super) path: String,
    pub(super) env: *mut MDB_env,
    pub(super) dbi_fps: MDB_dbi,
    pub(super) dbi_resource_map: MDB_dbi,
    /// 0 while the index has no profile table (an older index opened
    /// read-only); set when a writer creates it.
    pub(super) dbi_profile: AtomicU32,
    /// Serializes writers before `mdb_txn_begin`.
    pub(super) writer: Gate,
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
    pub(super) fn snapshots(&self) -> MutexGuard<'_, ()> {
        self.snapshots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Creates the profile table of an index that a read-only open found
    /// without one, in a transaction of its own.
    pub(super) fn ensure_profile_table(&self) -> Result<(), c_int> {
        if self.dbi_profile.load(Ordering::Acquire) != 0 {
            return Ok(());
        }
        let _snapshots = self.snapshots();
        let profile = in_transaction(self.env, 0, |txn| open_table(txn, PROFILES, MDB_CREATE))?;
        self.dbi_profile.store(profile, Ordering::Release);
        Ok(())
    }
}

/// Open environments and how many handles use each.
static ENVIRONMENTS: Mutex<Vec<(Arc<Environment>, usize)>> = Mutex::new(Vec::new());

pub(super) fn environments() -> MutexGuard<'static, Vec<(Arc<Environment>, usize)>> {
    ENVIRONMENTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The resolved path and identity of the database folder
/// (`olaf_db_directory`).
pub(super) fn directory(folder: &str) -> Result<(String, Identity), c_int> {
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

fn os_error(e: &std::io::Error) -> c_int {
    e.raw_os_error().unwrap_or(libc::EIO)
}

struct Tables {
    fps: MDB_dbi,
    resource_map: MDB_dbi,
    profile: MDB_dbi,
}

/// Opens the environment and its tables (`olaf_db_environment_init`). A
/// read-only open needs an existing `data.mdb` and creates nothing.
pub(super) fn open_environment(
    identity: Identity,
    path: String,
    readonly: bool,
) -> Result<Environment, c_int> {
    if readonly {
        std::fs::metadata(format!("{path}/data.mdb")).map_err(|e| os_error(&e))?;
    }
    let cpath = CString::new(path.as_bytes()).map_err(|_| libc::EINVAL)?;
    let mut env = ptr::null_mut();
    // SAFETY: env is a valid out pointer.
    ok(unsafe { mdb_env_create(&raw mut env) })?;
    match configure(env, &cpath).and_then(|()| open_tables(env, readonly)) {
        Ok(tables) => Ok(Environment {
            identity,
            path,
            env,
            dbi_fps: tables.fps,
            dbi_resource_map: tables.resource_map,
            dbi_profile: AtomicU32::new(tables.profile),
            writer: Gate::new(),
            snapshots: Mutex::new(()),
        }),
        Err(code) => {
            // SAFETY: created above; no transaction is left open and nothing else knows it.
            unsafe { mdb_env_close(env) };
            Err(code)
        }
    }
}

fn configure(env: *mut MDB_env, path: &CStr) -> Result<(), c_int> {
    // SAFETY: env was created and not opened yet; path ends in NUL.
    unsafe {
        ok(mdb_env_set_maxreaders(env, 1024))?;
        ok(mdb_env_set_mapsize(env, MAP_BYTES))?;
        ok(mdb_env_set_maxdbs(env, 3))?;
        ok(mdb_env_open(env, path.as_ptr(), MDB_NOTLS, 0o664))
    }
}

fn open_tables(env: *mut MDB_env, readonly: bool) -> Result<Tables, c_int> {
    let (access, create) = if readonly {
        (MDB_RDONLY, 0)
    } else {
        (0, MDB_CREATE)
    };
    let postings = MDB_INTEGERKEY | MDB_DUPSORT | MDB_DUPFIXED | MDB_INTEGERDUP;
    in_transaction(env, access, |txn| {
        Ok(Tables {
            fps: open_table(txn, FINGERPRINTS, postings | create)?,
            resource_map: open_table(txn, RESOURCES, MDB_INTEGERKEY | create)?,
            profile: match open_table(txn, PROFILES, create) {
                Err(MDB_NOTFOUND) if readonly => 0,
                opened => opened?,
            },
        })
    })
}

/// The shared environment of a folder, opened on first use.
pub(super) fn acquire(
    identity: Identity,
    path: String,
    readonly: bool,
) -> Result<Arc<Environment>, c_int> {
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
pub(super) fn release(shared: &Arc<Environment>) {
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
