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

//! Replays every case in `rust/app-cases/` against `olaf_rs`.
//!
//! The cases were recorded from the C binary (`olaf_c`), so this test is a
//! differential check: any byte that differs from C fails it. A `[..]` in an
//! expected line matches any text within that line (CPU times, temp paths).

mod common;

use common::line_matches;

#[test]
fn every_recorded_case_matches_c() {
    common::replay("app-cases", env!("CARGO_BIN_EXE_olaf_rs"), 63);
}

#[test]
fn wildcard_matching() {
    assert!(line_matches("Stored 5 fp's [..]", "Stored 5 fp's in 0.1s"));
    assert!(line_matches("a[..]c[..]e", "abcde"));
    assert!(!line_matches("a[..]c", "abd"));
    assert!(!line_matches("abc", "abcd"));
    assert!(line_matches("[..]", ""));
}

/// Runs `olaf_rs` through `rust/olaf_session.sh`; returns stdout and stderr.
fn session(args: &[&str]) -> (String, String) {
    let out = std::process::Command::new("sh")
        .arg(common::rust_dir().join("olaf_session.sh"))
        .arg(env!("CARGO_BIN_EXE_olaf_rs"))
        .args(args)
        .output()
        .expect("run olaf_session.sh");
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (text(&out.stdout), text(&out.stderr))
}

/// `--threads N` is the Rust binary's own option, so no C case covers it.
#[test]
fn threads_option() {
    let files = ["@drese-midi", "a", "@solo-trumpet", "b"];
    let (serial, _) = session(&[&["print"][..], &files].concat());
    let (parallel, _) = session(&[&["print", "--threads", "2"][..], &files].concat());
    // Without the first line, which echoes the arguments.
    let strip = |s: &str| s.lines().skip(1).collect::<Vec<_>>().join("\n");
    assert!(serial.lines().count() > 10, "{serial}");
    assert_eq!(strip(&serial), strip(&parallel));

    let (stdout, stderr) = session(&["print", "--threads", "0", "@drese-midi", "a"]);
    assert!(stdout.ends_with("[exit 253]\n"), "{stdout}");
    assert_eq!(stderr, "Error: --threads needs a positive number\n");
}

#[test]
fn parallel_query_warns_about_full_results_once() {
    let rate = 16_000usize;
    let mut state = 12_345u32;
    let mut freqs = [0f32; 3];
    let mut samples = Vec::with_capacity(rate * 2);
    for i in 0..rate * 2 {
        if i % (rate / 4) == 0 {
            for f in &mut freqs {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *f = 200.0 + f32::from(u16::try_from(state >> 16).unwrap()) % 3000.0;
            }
        }
        let t = f64::from(u32::try_from(i).unwrap()) / f64::from(u32::try_from(rate).unwrap());
        let sum: f64 = freqs
            .iter()
            .map(|&f| (2.0 * std::f64::consts::PI * f64::from(f) * t).sin())
            .sum();
        #[expect(clippy::cast_possible_truncation, reason = "audio sample")]
        samples.push((sum / 3.0) as f32);
    }

    let cfg = olaf::config::Config::default_desktop();
    let (fps, _) = olaf::processor::fingerprint_samples(&cfg, &samples).unwrap();
    assert!(!fps.is_empty());
    let hash = fps[0].0;

    let home = std::env::temp_dir().join(format!("olaf-parallel-warn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let db_dir = home.join(".olaf").join("db");
    std::fs::create_dir_all(&db_dir).unwrap();
    let raw = home.join("query.raw");
    let raw_bytes: Vec<u8> = samples.into_iter().flat_map(f32::to_le_bytes).collect();
    std::fs::write(&raw, raw_bytes).unwrap();

    let mut db = olaf::db::Db::new(&format!("{}/", db_dir.display()), false);
    let keys = vec![hash; cfg.max_db_collisions + 1];
    let values: Vec<u64> = (1..=u64::try_from(keys.len()).unwrap()).collect();
    db.store(&keys, &values);
    db.destroy();

    let raw_str = raw.to_str().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_olaf_rs"))
        .env("HOME", &home)
        .args(["query", "--threads", "2", raw_str, "a", raw_str, "b"])
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&home);

    assert!(out.status.success(), "{:?}", out.status);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        stderr
            .lines()
            .filter(|l| l.starts_with("Warning: Results full,"))
            .count(),
        1,
        "{stderr}"
    );
    assert_eq!(
        stderr.lines().filter(|l| l.starts_with("Matched ")).count(),
        2,
        "{stderr}"
    );
}
