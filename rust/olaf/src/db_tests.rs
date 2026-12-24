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

//! Tests of the shared environments, the profile check, cache imports and
//! the metadata and storage reports.

use super::cache::{cache_row, CacheLines};
use super::environment::{environments, open_environment};
use super::ffi::*;
use super::*;
use crate::test_util::{temp_dir, time_limited};
use std::ffi::{c_uint, c_void, CString};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[repr(C)]
#[allow(clippy::struct_field_names, reason = "LMDB's names")]
struct MDB_envinfo {
    me_mapaddr: *mut c_void,
    me_mapsize: usize,
    me_last_pgno: usize,
    me_last_txnid: usize,
    me_maxreaders: c_uint,
    me_numreaders: c_uint,
}

extern "C" {
    fn mdb_env_info(env: *mut MDB_env, stat: *mut MDB_envinfo) -> c_int;
}

fn references(folder: &str) -> Option<usize> {
    let (_, identity) = directory(folder).ok()?;
    environments()
        .iter()
        .find(|(s, _)| s.identity == identity)
        .map(|(_, n)| *n)
}

fn meta(duration: f32, fingerprints: i64, path: &str) -> Metadata {
    Metadata::new(duration, fingerprints, path.as_bytes())
}

/// An index made by an older Olaf: the two tables, no profile table.
fn legacy_index(folder: &str, with_fingerprint: bool) {
    let path = CString::new(folder).unwrap();
    // SAFETY: plain LMDB calls with valid pointers.
    unsafe {
        let mut env = ptr::null_mut();
        assert_eq!(mdb_env_create(&raw mut env), 0);
        assert_eq!(mdb_env_set_maxdbs(env, 3), 0);
        assert_eq!(mdb_env_open(env, path.as_ptr(), 0, 0o664), 0);
        let mut txn = ptr::null_mut();
        assert_eq!(mdb_txn_begin(env, ptr::null_mut(), 0, &raw mut txn), 0);
        let (mut fps, mut resources) = (0, 0);
        let flags = MDB_INTEGERKEY | MDB_DUPSORT | MDB_DUPFIXED | MDB_INTEGERDUP | MDB_CREATE;
        assert_eq!(
            mdb_dbi_open(txn, c"olaf_fingerprints".as_ptr(), flags, &raw mut fps),
            0
        );
        assert_eq!(
            mdb_dbi_open(
                txn,
                c"olaf_resource_map".as_ptr(),
                MDB_INTEGERKEY | MDB_CREATE,
                &raw mut resources
            ),
            0
        );
        if with_fingerprint {
            let (k, v) = (7u64, 9u64);
            let (mut key, mut value) = (val(&k), val(&v));
            assert_eq!(mdb_put(txn, fps, &raw mut key, &raw mut value, 0), 0);
        }
        assert_eq!(mdb_txn_commit(txn), 0);
        mdb_env_close(env);
    }
}

fn write_file(dir: &str, name: &str, text: &str) -> String {
    let path = format!("{dir}/{name}");
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn environment_settings_and_sharing() {
    time_limited(|| {
        let dir = temp_dir("env");
        let writer = Db::new(&dir, false);
        let mut info = MDB_envinfo {
            me_mapaddr: ptr::null_mut(),
            me_mapsize: 0,
            me_last_pgno: 0,
            me_last_txnid: 0,
            me_maxreaders: 0,
            me_numreaders: 0,
        };
        // SAFETY: the environment is open; info is a valid out pointer.
        assert_eq!(unsafe { mdb_env_info(writer.env, &raw mut info) }, 0);
        assert_eq!(info.me_mapsize, 1 << 40);
        assert_eq!(info.me_maxreaders, 1024);
        writer.destroy();
        assert_eq!(references(&dir), None);

        let a = Db::new(&dir, true);
        let b = Db::new(&dir, true);
        assert_eq!(a.env, b.env);
        assert_eq!(references(&dir), Some(2));
        a.destroy();
        assert_eq!(references(&dir), Some(1));
        b.destroy();
        assert_eq!(references(&dir), None);
    });
}

#[test]
fn directories() {
    let dir = temp_dir("dirs");
    let file = write_file(&dir, "plain", "x");
    assert_eq!(directory(&file).err(), Some(libc::ENOTDIR));
    assert_eq!(
        directory(&format!("{dir}/missing")).err(),
        Some(libc::ENOENT)
    );
    let (path, _) = directory(&format!("{dir}/.")).unwrap();
    assert_eq!(path, std::fs::canonicalize(&dir).unwrap().to_string_lossy());
    let (_, identity) = directory(&dir).unwrap();
    // A read-only open needs data.mdb.
    assert_eq!(
        open_environment(identity, path, true).err(),
        Some(libc::ENOENT)
    );
    // The tables of an index made elsewhere must be there.
    std::fs::write(format!("{dir}/data.mdb"), b"").unwrap();
    std::fs::remove_file(format!("{dir}/data.mdb")).unwrap();
    legacy_index(&dir, false);
    let (path, identity) = directory(&dir).unwrap();
    let env = open_environment(identity, path, true).unwrap();
    assert_eq!(env.dbi_profile.load(Ordering::Acquire), 0);
    // SAFETY: nothing else uses this environment.
    unsafe { mdb_env_close(env.env) };
}

#[test]
fn writers_wait_for_each_other_and_readers_do_not() {
    time_limited(|| {
        let dir = temp_dir("gate");
        let first = Db::new(&dir, false);
        // Readers are not held up by a writer.
        let reader = std::thread::spawn({
            let dir = dir.clone();
            move || Db::new(&dir, true).destroy()
        });
        reader.join().unwrap();
        let reader_a = Db::new(&dir, true);
        let reader_b = Db::new(&dir, true);
        let started = Arc::new(AtomicBool::new(false));
        let second = std::thread::spawn({
            let (dir, started) = (dir.clone(), Arc::clone(&started));
            move || {
                let db = Db::new(&dir, false);
                started.store(true, Ordering::SeqCst);
                db.destroy();
            }
        });
        std::thread::sleep(Duration::from_millis(200));
        assert!(!started.load(Ordering::SeqCst));
        first.destroy();
        second.join().unwrap();
        assert!(started.load(Ordering::SeqCst));
        reader_a.destroy();
        reader_b.destroy();
        // A handle dropped without finishing gives the writer up too.
        let mut dropped = Db::new(&dir, false);
        dropped.store(&[1], &[2]);
        drop(dropped);
        let mut next = Db::new(&dir, false);
        let mut hits = [0u64; 4];
        assert_eq!(next.find(1, 1, &mut hits), 0);
        next.store(&[1], &[2]);
        next.destroy();
        let mut check = Db::new(&dir, true);
        assert_eq!(check.find(1, 1, &mut hits), 1);
        check.destroy();
    });
}

#[test]
fn abort_discards_and_destroy_commits() {
    time_limited(|| {
        let dir = temp_dir("abort");
        let mut db = Db::new(&dir, false);
        db.store(&[5, 5], &[10, 11]);
        db.abort();
        let mut db = Db::new(&dir, false);
        let mut hits = [0u64; 4];
        assert_eq!(db.find(5, 5, &mut hits), 0);
        db.store(&[5, 5], &[10, 11]);
        let ((), out) = crate::out::capture(|| db.destroy());
        assert_eq!(out.stderr, "");
        let mut db = Db::new(&dir, true);
        assert_eq!(db.find(5, 5, &mut hits), 2);
        assert_eq!(&hits[..2], &[10, 11]);
        db.destroy();
    });
}

/// Dropping a writer without finishing it discards its changes and lets
/// the next writer in.
#[test]
fn dropping_a_writer_aborts() {
    time_limited(|| {
        let dir = temp_dir("drop");
        Db::new(&dir, false).destroy();
        // A reader keeps the environment open, so LMDB's lock table is not
        // set up afresh when the writer below goes away.
        let reader = Db::new(&dir, true);
        let mut db = Db::new(&dir, false);
        db.store(&[7], &[70]);
        drop(db);
        // A writer on another thread: it would wait forever for LMDB's
        // writer lock if the dropped handle had kept its transaction.
        let other = dir.clone();
        std::thread::spawn(move || {
            let mut db = Db::new(&other, false);
            db.store(&[8], &[80]);
            db.destroy();
        })
        .join()
        .unwrap();
        reader.destroy();
        let mut db = Db::new(&dir, true);
        let mut hits = [0u64; 4];
        assert_eq!(db.find(7, 7, &mut hits), 0);
        assert_eq!(db.find(8, 8, &mut hits), 1);
        db.destroy();
    });
}

#[test]
fn profiles() {
    time_limited(|| {
        let dir = temp_dir("profile");
        let mut db = Db::new(&dir, false);
        assert!(!db.profile("", false));
        assert!(db.profile("abc", false));
        assert!(db.profile("abc", false));
        db.destroy();

        let mut db = Db::new(&dir, true);
        assert!(db.profile("abc", false));
        let (ok, out) = crate::out::capture(|| db.profile("xyz", true));
        assert!(!ok);
        assert_eq!(
            out.stderr,
            "Olaf extraction profile mismatch (expected xyz, stored abc)\n"
        );
        db.destroy();

        // A stored profile is shown up to a NUL byte.
        let dir = temp_dir("profile-nul");
        let mut db = Db::new(&dir, false);
        assert!(db.profile("ab\0cd", false));
        let (ok, out) = crate::out::capture(|| db.profile("q", false));
        assert!(!ok);
        assert_eq!(
            out.stderr,
            "Olaf extraction profile mismatch (expected q, stored ab)\n"
        );
        db.destroy();

        // An empty read-only index without a mark is accepted and stays unmarked.
        let dir = temp_dir("profile-empty");
        Db::new(&dir, false).destroy();
        let mut db = Db::new(&dir, true);
        assert!(db.profile("abc", false));
        db.destroy();
        let mut db = Db::new(&dir, false);
        assert!(db.profile("other", false));
        db.destroy();

        // Entries without a mark: only a legacy check accepts them.
        for fingerprints in [true, false] {
            let dir = temp_dir("profile-entries");
            let mut db = Db::new(&dir, false);
            if fingerprints {
                db.store(&[1], &[2]);
            } else {
                db.store_meta_data(3, &meta(1.0, 1, "x"));
            }
            assert!(!db.profile("abc", false));
            assert!(db.profile("abc", true));
            db.destroy();
        }
    });
}

#[test]
fn an_older_index_gets_its_profile_table_from_the_first_writer() {
    time_limited(|| {
        let dir = temp_dir("legacy");
        legacy_index(&dir, true);
        let mut reader = Db::new(&dir, true);
        assert!(reader.profile("abc", true));
        assert!(!reader.profile("abc", false));
        // The writer comes while the reader keeps the environment open.
        let mut writer = Db::new(&dir, false);
        assert_ne!(writer.dbi_profile, 0);
        assert!(writer.profile("abc", true));
        writer.store_meta_data(1, &meta(1.0, 1, "x"));
        writer.destroy();
        reader.destroy();
        let mut db = Db::new(&dir, true);
        assert!(!db.profile("abc", false));
        db.destroy();
    });
}

#[test]
fn imports() {
    time_limited(|| {
        let dir = temp_dir("import");
        let header = "fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3\n";
        let rows =
            "100, 7, 1, 0.5, 8, 2, 1.25, 9, 3, 2e1\n200, 9, 1, 0x1p-1, 10, 2, 1, 11, 3, 1\r\n";
        let good = write_file(&dir, "good.tdb", &format!("{header}{rows}"));
        let short = write_file(&dir, "short.tdb", "fp_hash, t1\n300,5\n301 , 6\n");
        let db_dir = temp_dir("import-db");

        let mut db = Db::new(&db_dir, false);
        assert!(db.import(&good, 42, 2));
        assert!(db.import(&short, 43, 2));
        db.destroy();
        let mut db = Db::new(&db_dir, true);
        let mut hits = [0u64; 4];
        assert_eq!(db.find(100, 100, &mut hits), 1);
        assert_eq!(hits[0], (7 << 32) + 42);
        assert_eq!(db.find(200, 200, &mut hits), 1);
        assert_eq!(hits[0], (9 << 32) + 42);
        assert_eq!(db.find(301, 301, &mut hits), 1);
        assert_eq!(hits[0], (6 << 32) + 43);
        assert!(!db.import(&good, 44, 2), "read-only");
        db.destroy();

        let bad = [
            format!("{header}{rows}"),                       // wrong count, below
            format!("fp_hash\n{rows}"),                      // unknown header
            format!("{header}100, 7, 1, 0.5, 8, 2, 1.25, 9, 3, 2e1\n200, 9"), // truncated row
            format!("{header}{rows}extra\n"),                // more than announced
            format!("{header}100, 7, 1, inf, 8, 2, 1, 9, 3, 1\n200, 9, 1, 1, 10, 2, 1, 11, 3, 1\n"),
            format!("{header}100, 4294967296, 1, 1, 8, 2, 1, 9, 3, 1\n200, 9, 1, 1, 10, 2, 1, 11, 3, 1\n"),
        ];
        let counts = [1, 2, 2, 2, 2, 2];
        for (i, (text, count)) in bad.iter().zip(counts).enumerate() {
            let path = write_file(&dir, &format!("bad{i}.tdb"), text);
            let mut db = Db::new(&db_dir, false);
            assert!(!db.import(&path, 50, count), "case {i}");
            db.abort();
        }
        let mut db = Db::new(&db_dir, false);
        assert!(!db.import(&format!("{dir}/missing.tdb"), 50, 0));
        db.abort();
    });
}

#[test]
fn cache_lines() {
    let mut lines = CacheLines {
        rest: b"a\nbc\r\n\nd",
    };
    assert_eq!(lines.next(), Some(&b"a"[..]));
    assert_eq!(lines.next(), Some(&b"bc"[..]));
    assert_eq!(lines.next(), Some(&b""[..]));
    assert_eq!(lines.next(), None, "a last line without newline");
    let long = [b'1'; 511];
    let mut text = long.to_vec();
    text.push(b'\n');
    assert_eq!(
        CacheLines { rest: &text }.next(),
        None,
        "longer than fgets reads"
    );
    let mut text = long[..510].to_vec();
    text.push(b'\n');
    assert_eq!(
        CacheLines { rest: &text }.next().map(<[u8]>::len),
        Some(510)
    );
    assert_eq!(CacheLines { rest: b"a\0b\n" }.next(), None);
}

#[test]
fn cache_rows() {
    assert_eq!(
        cache_row(b"1, 2, 3, 4.5, 5, 6, 7, 8, 9, 10", true),
        Some((1, 2))
    );
    assert_eq!(cache_row(b"\t1 ,2,3,4,5,6,7,8,9,10 ", true), Some((1, 2)));
    assert_eq!(cache_row(b"11, 22", false), Some((11, 22)));
    assert_eq!(cache_row(b"11, 22, 3", false), None);
    assert_eq!(cache_row(b"11, 22", true), None);
    assert_eq!(cache_row(b"11; 22", false), None);
    assert_eq!(cache_row(b"-11, 22", false), None);
    assert_eq!(cache_row(b"11, x22", false), None);
    assert_eq!(
        cache_row(b"18446744073709551615, 4294967295", false),
        Some((u64::MAX, u64::from(u32::MAX)))
    );
    assert_eq!(cache_row(b"18446744073709551616, 1", false), None);
    assert_eq!(cache_row(b"1, 4294967296", false), None);
    assert_eq!(
        cache_row(b"1, 2, 4294967296, 4, 5, 6, 7, 8, 9, 10", true),
        None
    );
    assert_eq!(cache_row(b"1, 2, 3, nan, 5, 6, 7, 8, 9, 10", true), None);
    assert_eq!(cache_row(b"1, 2, 3, 4, 5, 6, 1e999, 8, 9, 10", true), None);
    assert_eq!(
        cache_row(b"1, 2, 3, 4, 5, 6, 7, 8, 9, 1.5e2", true),
        Some((1, 2))
    );
    assert_eq!(cache_row(b"1, 2, 3, 4x, 5, 6, 7, 8, 9, 10", true), None);
}

#[test]
fn metadata_reports() {
    time_limited(|| {
        let dir = temp_dir("meta");
        let mut db = Db::new(&dir, false);
        assert_eq!(db.stats_struct(), Stats::default());
        db.store_meta_data(2, &meta(1.5, 10, "b"));
        db.store_meta_data(1, &meta(2.25, 30, "a"));
        db.store(&[1, 2, 3], &[4, 5, 6]);
        db.destroy();
        let mut db = Db::new(&dir, true);
        let stats = db.stats_struct();
        assert_eq!(
            stats,
            Stats {
                song_count: 2,
                total_duration: 3.75,
                total_fingerprints: 40
            }
        );

        let mut seen = Vec::new();
        assert!(db.visit_metadata(|id, row| {
            seen.push((id, row.path.clone()));
            true
        }));
        assert_eq!(seen, [(1, b"a".to_vec()), (2, b"b".to_vec())]);
        let mut calls = 0;
        assert!(!db.visit_metadata(|_, _| {
            calls += 1;
            false
        }));
        assert_eq!(calls, 1);

        let storage = db.storage().unwrap();
        assert_eq!(storage.entries, 3);
        assert_eq!(storage.page_size, 4096);
        assert_eq!(storage.depth, 1);
        assert_eq!(
            storage.file_bytes,
            std::fs::metadata(format!("{dir}/data.mdb")).unwrap().len()
        );
        assert!(storage.file_bytes > 0);
        db.destroy();
    });
}

#[test]
fn a_missing_metadata_row_is_reported_and_a_short_one_is_not_read() {
    time_limited(|| {
        let dir = temp_dir("meta-rows");
        let mut db = Db::new(&dir, false);
        let id = 7u32;
        let (missing, notice) = crate::out::capture(|| db.find_meta_data(id));
        assert!(missing.is_none());
        assert_eq!(notice.stdout, b"No meta data with key 7 \n");

        let short = [0u8; METADATA_BYTES - 1];
        let (mut key, mut value) = (val(&id), super::lmdb::bytes_val(&short));
        // SAFETY: the transaction is open; key and value point to live buffers.
        let stored =
            unsafe { mdb_put(db.txn, db.dbi_resource_map, &raw mut key, &raw mut value, 0) };
        assert_eq!(stored, 0);
        let (short, notice) = crate::out::capture(|| db.find_meta_data(id));
        assert!(short.is_none());
        assert!(notice.stdout.is_empty());
        db.destroy();
    });
}

#[test]
fn full_results_are_reported_once() {
    time_limited(|| {
        let dir = temp_dir("results-full");
        let mut db = Db::new(&dir, false);
        db.store(&[5, 5, 5], &[10, 11, 12]);
        let mut hits = [0u64; 2];
        let ((), once) = crate::out::capture(|| {
            db.find(5, 5, &mut hits);
            db.find(5, 5, &mut hits);
        });
        assert_eq!(once.stderr.matches("Warning: Results full").count(), 1);
        db.destroy();
    });
}

#[test]
fn error_codes_match_lmdb() {
    for (code, name) in [
        (MDB_NOTFOUND, "MDB_NOTFOUND"),
        (MDB_CORRUPTED, "MDB_CORRUPTED"),
        (MDB_VERSION_MISMATCH, "MDB_VERSION_MISMATCH"),
        (MDB_INVALID, "MDB_INVALID"),
    ] {
        assert!(strerror(code).starts_with(name), "{}", strerror(code));
    }
}

/// Postings of one hash are kept as integers, in numeric order (C opens
/// the table with `MDB_DUPFIXED | MDB_INTEGERDUP`).
#[test]
fn postings_are_sorted_as_integers() {
    time_limited(|| {
        let dir = temp_dir("dups");
        let mut db = Db::new(&dir, false);
        db.store(&[9, 9, 9], &[256, 1, 2]);
        let mut hits = [0u64; 4];
        assert_eq!(db.find(9, 9, &mut hits), 3);
        assert_eq!(&hits[..3], &[1, 2, 256]);
        db.destroy();
    });
}

#[test]
fn ranges_list_entries_with_their_keys() {
    time_limited(|| {
        use crate::geometry::DbHit;
        let dir = temp_dir("range");
        let mut db = Db::new(&dir, false);
        db.store(&[5, 9, 9, 12, 20], &[50, 2, 1, 120, 200]);
        let mut out = [DbHit { key: 0, value: 0 }; 8];
        let pairs = |out: &[DbHit]| out.iter().map(|h| (h.key, h.value)).collect::<Vec<_>>();
        assert_eq!(db.range(9, 9, &mut out), Some(2));
        assert_eq!(pairs(&out[..2]), [(9, 1), (9, 2)]);
        assert_eq!(db.range(6, 12, &mut out), Some(3));
        assert_eq!(pairs(&out[..3]), [(9, 1), (9, 2), (12, 120)]);
        assert_eq!(db.range(13, 19, &mut out), Some(0));
        assert_eq!(db.range(21, u64::MAX, &mut out), Some(0));
        assert_eq!(db.range(12, 9, &mut out), Some(0));
        // A full buffer reports one more than it holds.
        assert_eq!(db.range(0, u64::MAX, &mut out[..3]), Some(4));
        assert_eq!(pairs(&out[..3]), [(5, 50), (9, 1), (9, 2)]);
        assert_eq!(db.range(0, u64::MAX, &mut out[..5]), Some(5));
        db.destroy();
    });
}
