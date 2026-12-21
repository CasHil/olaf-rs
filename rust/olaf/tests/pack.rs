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

//! `olaf_pack`: store, stats and query on synthetic recordings.

#![allow(
    clippy::cast_precision_loss,
    clippy::float_cmp,
    reason = "small synthetic audio and exact expected values"
)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use olaf::config::Config;
use olaf::meta::identifier_id;
use olaf::packed::{PackedDb, Settings};
use olaf::processor::{fingerprint_file, fingerprint_samples};

const BIN: &str = env!("CARGO_BIN_EXE_olaf_pack");

/// Twenty seconds of random notes with decaying envelopes: enough peaks
/// to fingerprint, and different for each seed.
fn notes(seed: u64, seconds: usize) -> Vec<f32> {
    let mut s = seed;
    let mut next = || {
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (s >> 33) as u32
    };
    let mut out = vec![0f32; 16000 * seconds];
    let note = 1600;
    for (n, block) in out.chunks_mut(note).enumerate() {
        let f1 = 200.0 + (next() % 3000) as f32;
        let f2 = 300.0 + (next() % 4000) as f32;
        for (i, v) in block.iter_mut().enumerate() {
            let t = (n * note + i) as f32 / 16000.0;
            let env = (-(i as f32) / 600.0).exp();
            *v = 0.3
                * env
                * ((t * f1 * std::f32::consts::TAU).sin()
                    + 0.6 * (t * f2 * std::f32::consts::TAU).sin());
        }
    }
    out
}

fn write_raw(path: &Path, samples: &[f32]) {
    let bytes: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(path, bytes).expect("write audio");
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("olaf-pack-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp dir");
    d
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("olaf_pack runs")
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[test]
fn stores_and_finds_recordings() {
    let d = dir("store");
    let (a, b) = (notes(1, 20), notes(2, 20));
    write_raw(&d.join("a.raw"), &a);
    write_raw(&d.join("b.raw"), &b);
    write_raw(&d.join("clip.raw"), &b[16000 * 6..16000 * 14]);
    let index = d.join("lib.olafpk");
    let p = |f: &str| d.join(f).to_string_lossy().into_owned();

    // Library indexes store hops in units of two unless `--exact`.
    for (flag, settings, magic) in [
        (None, Settings::Esp32Library, b"OLAFPK2\0"),
        (Some("--exact"), Settings::Esp32Library, b"OLAFPK1\0"),
        (Some("--pairs"), Settings::Esp32, b"OLAFPK1\0"),
        (Some("--compact"), Settings::Esp32Compact, b"OLAFPK2\0"),
    ] {
        let mut args = vec!["store"];
        args.extend(flag);
        let (ip, ap, bp) = (index.to_string_lossy().into_owned(), p("a.raw"), p("b.raw"));
        args.extend([ip.as_str(), ap.as_str(), "song a", bp.as_str(), "song b"]);
        let out = run(&args);
        assert!(out.status.success(), "{}", text(&out.stderr));

        // The index holds what the library makes of each file.
        let bytes = std::fs::read(&index).expect("index");
        assert_eq!(&bytes[..8], magic, "{flag:?}");
        let db = PackedDb::new(&bytes).expect("valid");
        assert_eq!(db.settings(), settings);
        assert_eq!(db.recordings(), 2);
        let config = settings.store_config();
        let fa = fingerprint_file(&config, &p("a.raw"))
            .expect("read")
            .expect("extract");
        let fb = fingerprint_samples(&config, &b).expect("extract");
        assert_eq!(db.len(), fa.0.len() + fb.0.len());
        let ra = db.recording(0);
        assert_eq!(
            (ra.id, ra.path, ra.fingerprints as usize),
            (identifier_id(b"song a"), &b"song a"[..], fa.0.len())
        );
        assert_eq!(ra.duration, 20.0);
        assert_eq!(db.recording(1).path, b"song b");
        let stats = format!(
            "2 recordings, 0.7 minutes, {} fingerprints, {} bytes ({:.2} bytes per fingerprint), settings {settings:?}\n",
            db.len(),
            bytes.len(),
            bytes.len() as f64 / db.len() as f64
        );
        assert_eq!(text(&out.stdout), stats);
        assert_eq!(
            text(&run(&["stats", &index.to_string_lossy()]).stdout),
            stats
        );

        // A clip from 6 s into song b, matched as the firmware does.
        let out = run(&["query", &index.to_string_lossy(), &p("clip.raw")]);
        assert!(out.status.success());
        let lines = text(&out.stdout);
        let id = identifier_id(b"song b").to_string();
        let hit = lines
            .lines()
            .map(|l| l.split(", ").collect::<Vec<_>>())
            .filter(|f| f.len() == 7 && f[3] == "song b" && f[4] == id)
            .find(|f| {
                let offset: f32 = f[5].parse::<f32>().unwrap() - f[1].parse::<f32>().unwrap();
                (offset - 6.0).abs() < 0.5
            });
        assert!(hit.is_some(), "{lines}");
        assert!(!lines.contains("song a"), "{lines}");
    }
}

#[test]
fn refuses_bad_arguments_and_files() {
    let d = dir("bad");
    write_raw(&d.join("a.raw"), &notes(3, 3));
    let a = d.join("a.raw").to_string_lossy().into_owned();
    let index = d.join("x.olafpk").to_string_lossy().into_owned();
    for args in [
        vec![],
        vec!["nope"],
        vec!["store", index.as_str(), a.as_str()],
        vec!["store", "--pairs", index.as_str()],
        vec!["store", index.as_str(), a.as_str(), "a", a.as_str()],
        vec!["query", index.as_str()],
        vec!["stats"],
    ] {
        let out = run(&args);
        assert_eq!(out.status.code(), Some(246), "{args:?}");
        assert!(text(&out.stderr).starts_with("olaf_pack store"), "{args:?}");
    }
    // Missing audio, an unwritable index, missing or invalid index files.
    let missing = d.join("missing.raw").to_string_lossy().into_owned();
    assert_eq!(
        run(&["store", &index, &missing, "m"]).status.code(),
        Some(1)
    );
    let nowhere = d.join("no/such/dir.olafpk").to_string_lossy().into_owned();
    let out = run(&["store", &nowhere, &a, "a"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).starts_with(&nowhere));
    assert_eq!(run(&["stats", &missing]).status.code(), Some(1));
    let out = run(&["stats", &a]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out.stderr), "Not a packed index: Magic\n");
    assert_eq!(run(&["query", &a, &a]).status.code(), Some(1));
}

#[test]
fn samples_and_files_fingerprint_alike() {
    let d = dir("alike");
    let audio = notes(4, 7);
    // Not a whole number of hops: the last partial hop counts too.
    let audio = &audio[..audio.len() - 100];
    write_raw(&d.join("a.raw"), audio);
    let c = Config::esp_32_library();
    let from_file = fingerprint_file(&c, &d.join("a.raw").to_string_lossy())
        .unwrap()
        .unwrap();
    let from_memory = fingerprint_samples(&c, audio).unwrap();
    assert!(!from_file.0.is_empty());
    assert_eq!(from_file, from_memory);
    assert_eq!(from_file.1, audio.len() as f64 / 16000.0);
    let mut bad = c.clone();
    bad.audio_step_size = -1;
    assert!(fingerprint_samples(&bad, audio).is_none());
    assert_eq!(
        fingerprint_file(&bad, "x").err().map(|e| e.kind()),
        Some(std::io::ErrorKind::InvalidInput)
    );
    assert!(fingerprint_file(&c, &d.join("none.raw").to_string_lossy()).is_err());
}
