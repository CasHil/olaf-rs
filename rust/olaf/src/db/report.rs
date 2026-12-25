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

use super::lmdb::{strerror, table_stat};
use super::{check, Db, Metadata};
use crate::cfmt::fx;
use crate::cprint;
use crate::out;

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

#[allow(clippy::cast_precision_loss, reason = "C divides floats as well")]
fn prints_per_second(fingerprints: i64, seconds: f32) -> f32 {
    fingerprints as f32 / seconds
}

fn print_recording(id: u32, row: &Metadata) {
    let rate = if row.duration > 0.0 {
        prints_per_second(row.fingerprints, row.duration)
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

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "C prints the count as an int"
)]
fn c_count(entries: usize) -> c_int {
    entries as c_int
}

impl Db {
    fn file_bytes(&self) -> Option<u64> {
        std::fs::metadata(format!("{}/data.mdb", self.path))
            .ok()
            .map(|m| m.len())
    }

    fn print_meta_data_stats(&mut self) {
        let (mut songs, mut duration, mut fingerprints) = (0u32, 0f32, 0i64);
        let walked = self.walk_metadata(|id, row| {
            if songs == 0 {
                cprint!("  key  \tduration(s)\tPrints(#)\tPrints(#/s)\tpath\n");
            }
            print_recording(id, row);
            duration += row.duration;
            fingerprints += row.fingerprints;
            songs += 1;
        });
        check(walked);
        if songs == 0 {
            cprint!("Number of songs (#):\t{}\n", 0);
            cprint!("Total duration (s):\t{}\n", fx(0.0, 3));
            cprint!("Avg prints/s (fp/s):\t{}\n", fx(0.0, 3));
            return;
        }
        let per_second = prints_per_second(fingerprints, duration);
        cprint!("Number of songs (#):\t{}\n", songs);
        cprint!("Total duration (s):\t{}\n", fx(duration, 3));
        cprint!("Avg prints/s (fp/s):\t{}\n", fx(per_second, 3));
        cprint!("\n");
    }

    /// Prints LMDB statistics and the indexed recordings (`olaf_db_stats`).
    pub fn stats(&mut self) {
        let stats = match table_stat(self.txn, self.dbi_fps) {
            Ok(stats) => stats,
            Err(code) => {
                eprintln!("Can't retrieve the database statistics: {}", strerror(code));
                return;
            }
        };
        cprint!("[MDB database statistics]\n");
        cprint!("=========================\n");
        cprint!("> Size of database page:        {}\n", stats.ms_psize);
        cprint!("> Depth of the B-tree:          {}\n", stats.ms_depth);
        cprint!(
            "> Number of items in databases: {}\n",
            c_count(stats.ms_entries)
        );
        let bytes = self.file_bytes().unwrap_or(0);
        cprint!(
            "> File size of the databases:   {}MB\n",
            bytes / (1024 * 1024)
        );
        cprint!("=========================\n\n");
        self.print_meta_data_stats();
    }

    /// Totals over the metadata table (`olaf_db_stats_struct`). A damaged
    /// table is fatal, as in C.
    pub fn stats_struct(&mut self) -> Stats {
        let mut stats = Stats::default();
        let walked = self.walk_metadata(|_, row| {
            stats.total_duration += row.duration;
            stats.total_fingerprints += row.fingerprints;
            stats.song_count += 1;
        });
        check(walked);
        stats
    }

    /// File and tree sizes of the fingerprint table (`olaf_db_storage`).
    pub fn storage(&mut self) -> Option<Storage> {
        let stats = table_stat(self.txn, self.dbi_fps).ok()?;
        Some(Storage {
            file_bytes: self.file_bytes()?,
            entries: stats.ms_entries as u64,
            page_size: stats.ms_psize,
            depth: stats.ms_depth,
        })
    }
}
