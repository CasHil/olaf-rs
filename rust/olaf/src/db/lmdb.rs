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

//! LMDB calls as the index uses them: errors as `Result`s, transactions that
//! always end and cursors that always close.

use std::ffi::{c_int, c_uint, CStr};
use std::marker::PhantomData;
use std::ptr;

use super::ffi::{
    mdb_cursor_close, mdb_cursor_get, mdb_cursor_open, mdb_dbi_open, mdb_stat, mdb_strerror,
    mdb_txn_abort, mdb_txn_begin, mdb_txn_commit, MDB_cursor, MDB_dbi, MDB_env, MDB_stat, MDB_txn,
    MDB_val, MDB_NEXT, MDB_NEXT_DUP, MDB_NOTFOUND, MDB_SET_RANGE,
};

pub(super) fn ok(code: c_int) -> Result<(), c_int> {
    if code == 0 {
        Ok(())
    } else {
        Err(code)
    }
}

pub(super) fn strerror(code: c_int) -> String {
    // SAFETY: mdb_strerror returns a static or thread-local NUL-terminated string.
    unsafe { CStr::from_ptr(mdb_strerror(code)) }
        .to_string_lossy()
        .into_owned()
}

pub(super) fn val<T>(v: &T) -> MDB_val {
    MDB_val {
        mv_size: size_of::<T>(),
        mv_data: ptr::from_ref(v).cast_mut().cast(),
    }
}

pub(super) fn bytes_val(bytes: &[u8]) -> MDB_val {
    MDB_val {
        mv_size: bytes.len(),
        mv_data: bytes.as_ptr().cast_mut().cast(),
    }
}

pub(super) fn empty_val() -> MDB_val {
    MDB_val {
        mv_size: 0,
        mv_data: ptr::null_mut(),
    }
}

pub(super) fn in_transaction<T>(
    env: *mut MDB_env,
    flags: c_uint,
    work: impl FnOnce(*mut MDB_txn) -> Result<T, c_int>,
) -> Result<T, c_int> {
    let mut txn = ptr::null_mut();
    // SAFETY: callers pass an open environment; txn is a valid out pointer.
    ok(unsafe { mdb_txn_begin(env, ptr::null_mut(), flags, &raw mut txn) })?;
    let done = work(txn);
    // SAFETY: the transaction began above and ends here, once.
    unsafe {
        if done.is_ok() {
            ok(mdb_txn_commit(txn))?;
        } else {
            mdb_txn_abort(txn);
        }
    }
    done
}

pub(super) fn open_table(txn: *mut MDB_txn, name: &CStr, flags: c_uint) -> Result<MDB_dbi, c_int> {
    let mut dbi = 0;
    // SAFETY: callers pass a live transaction; dbi is a valid out pointer.
    ok(unsafe { mdb_dbi_open(txn, name.as_ptr(), flags, &raw mut dbi) })?;
    Ok(dbi)
}

pub(super) fn table_stat(txn: *mut MDB_txn, dbi: MDB_dbi) -> Result<MDB_stat, c_int> {
    let mut stat = MDB_stat::default();
    // SAFETY: callers pass a live transaction; stat is a valid out pointer.
    ok(unsafe { mdb_stat(txn, dbi, &raw mut stat) })?;
    Ok(stat)
}

static NO_VALUE: u64 = 0;

pub(super) struct Cursor<'a> {
    raw: *mut MDB_cursor,
    key: MDB_val,
    value: MDB_val,
    borrows: PhantomData<&'a u64>,
}

impl<'a> Cursor<'a> {
    pub(super) fn open(txn: *mut MDB_txn, dbi: MDB_dbi) -> Result<Cursor<'a>, c_int> {
        let mut raw = ptr::null_mut();
        // SAFETY: callers pass a live transaction; raw is a valid out pointer.
        ok(unsafe { mdb_cursor_open(txn, dbi, &raw mut raw) })?;
        Ok(Cursor {
            raw,
            key: empty_val(),
            value: empty_val(),
            borrows: PhantomData,
        })
    }

    pub(super) fn step(&mut self, op: c_int) -> c_int {
        // SAFETY: the cursor is open; key and value are the caller's start
        // key or what LMDB filled in before.
        unsafe { mdb_cursor_get(self.raw, &raw mut self.key, &raw mut self.value, op) }
    }

    pub(super) fn seek(&mut self, key: &'a u64) -> c_int {
        self.key = val(key);
        self.value = val(&NO_VALUE);
        self.step(MDB_SET_RANGE)
    }

    pub(super) fn next_posting(&mut self) -> c_int {
        match self.step(MDB_NEXT_DUP) {
            MDB_NOTFOUND => self.step(MDB_NEXT),
            code => code,
        }
    }

    pub(super) fn entry(&self) -> (&[u8], &[u8]) {
        // SAFETY: both hold the start key and `NO_VALUE`, or bytes LMDB
        // returned, which stay valid until the cursor moves.
        unsafe { (bytes_of(&self.key), bytes_of(&self.value)) }
    }

    pub(super) fn posting(&self) -> Option<(u64, u64)> {
        let (key, value) = self.entry();
        Some((
            u64::from_ne_bytes(key.try_into().ok()?),
            u64::from_ne_bytes(value.try_into().ok()?),
        ))
    }
}

impl Drop for Cursor<'_> {
    fn drop(&mut self) {
        // SAFETY: the cursor was opened by `open` and is closed once.
        unsafe { mdb_cursor_close(self.raw) };
    }
}

/// # Safety
///
/// `v` must hold `mv_size` readable bytes that live as long as the result.
pub(super) unsafe fn bytes_of<'a>(v: &MDB_val) -> &'a [u8] {
    if v.mv_size == 0 {
        return &[];
    }
    // SAFETY: the caller vouches for the bytes.
    unsafe { std::slice::from_raw_parts(v.mv_data.cast(), v.mv_size) }
}
