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

//! `olaf_pack`: builds a packed index of many recordings for a
//! microcontroller ([`olaf::packed`]), and queries one on the desktop with
//! the firmware's code path. Not in upstream Olaf.
//!
//! ```text
//! olaf_pack store [--pairs | --compact] [--exact] index.olafpk audio.raw name [audio.raw name]...
//! olaf_pack query index.olafpk clip.raw
//! olaf_pack stats index.olafpk
//! ```
//!
//! Audio is raw 16 kHz mono f32, as for `olaf_mem`. `store` uses
//! [`Config::esp_32_library`] (triplets, see [`Settings::store_config`])
//! unless `--pairs` asks for upstream's ESP32 settings. `query` reads the
//! settings from the index.
//!
//! olaf-next (experimental): library indexes store hops in units of two
//! ([`Lossy::hop_shift`] 1) and leave out hashes stored more than three
//! times ([`Lossy::max_repeats`]): on `rust/bench/embedded` at 12 hours,
//! 13% less flash and a third less matcher RAM for half a point of recall.
//! Their header says `OLAFPK2`, which earlier releases do not read.
//! `--exact` packs losslessly, as earlier releases do. `--compact` keeps
//! every hash at most once and matches on 3 fingerprints instead of 5: at 12
//! hours 1.7 MB and 75 KiB of RAM for 90% recall (default: 2.5 MB, 103 KiB,
//! 92%), and 24 hours in 2.4 MB.

use std::process::exit;

use olaf::config::Config;
use olaf::listener::Listener;
use olaf::matcher::{print_result, Match};
use olaf::meta::identifier_id;
use olaf::packed::{pack_lossy, Lossy, PackedDb, Recording, Settings};
use olaf::processor::fingerprint_file;

fn usage() -> ! {
    eprintln!(
        "olaf_pack store [--pairs | --compact] [--exact] index.olafpk audio.raw name [audio.raw name]..."
    );
    eprintln!("olaf_pack query index.olafpk clip.raw");
    eprintln!("olaf_pack stats index.olafpk");
    exit(-10)
}

fn read(path: &str) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        exit(1)
    })
}

fn open(bytes: &[u8]) -> PackedDb<'_> {
    PackedDb::new(bytes).unwrap_or_else(|e| {
        eprintln!("Not a packed index: {e:?}");
        exit(1)
    })
}

fn store(args: &[String]) {
    let (settings, args) = match args.first().map(String::as_str) {
        Some("--pairs") => (Settings::Esp32, &args[1..]),
        Some("--compact") => (Settings::Esp32Compact, &args[1..]),
        _ => (Settings::Esp32Library, args),
    };
    let (exact, args) = match args.first().map(String::as_str) {
        Some("--exact") => (true, &args[1..]),
        _ => (false, args),
    };
    let lossy = if exact || settings == Settings::Esp32 {
        Lossy::default()
    } else {
        Lossy {
            hash_drop: 0,
            hop_shift: 1,
            // A compact index keeps every hash once.
            max_repeats: if settings == Settings::Esp32Compact {
                1
            } else {
                3
            },
        }
    };
    if args.len() < 3 || args.len() % 2 == 0 {
        usage();
    }
    let config = settings.store_config();
    let mut made = Vec::new();
    for pair in args[1..].chunks(2) {
        let (raw, name) = (&pair[0], &pair[1]);
        match fingerprint_file(&config, raw) {
            Ok(Some((fps, duration))) => {
                made.push((identifier_id(name.as_bytes()), name, duration, fps));
            }
            Ok(None) => {
                eprintln!("{raw}: fingerprint extraction failed");
                exit(1)
            }
            Err(e) => {
                eprintln!("{raw}: {e}");
                exit(1)
            }
        }
    }
    let recordings: Vec<Recording<'_>> = made
        .iter()
        .map(|(id, name, duration, fps)| Recording {
            id: *id,
            path: name.as_bytes(),
            duration: *duration,
            fingerprints: fps,
        })
        .collect();
    let Some(bytes) = pack_lossy(&recordings, settings, lossy) else {
        eprintln!("The recordings do not fit a packed index");
        exit(1)
    };
    if let Err(e) = std::fs::write(&args[0], &bytes) {
        eprintln!("{}: {e}", args[0]);
        exit(1)
    }
    stats(&bytes);
}

#[expect(clippy::cast_precision_loss, reason = "a printed ratio")]
fn stats(bytes: &[u8]) {
    let db = open(bytes);
    let seconds: f64 = (0..db.recordings()).map(|i| db.recording(i).duration).sum();
    println!(
        "{} recordings, {:.1} minutes, {} fingerprints, {} bytes ({:.2} bytes per fingerprint), settings {:?}",
        db.recordings(),
        seconds / 60.0,
        db.len(),
        db.size(),
        db.size() as f64 / db.len().max(1) as f64,
        db.settings()
    );
}

fn query(index: &str, clip: &str) {
    let bytes = read(index);
    let db = open(&bytes);
    let config: Config = db.settings().config();
    let audio = read(clip);
    let mut listener =
        Listener::new(&config, db, |m: &Match<'_>| print_result(m)).unwrap_or_else(|| {
            eprintln!("Invalid settings");
            exit(1)
        });
    let samples: Vec<f32> = audio
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    for chunk in samples.chunks(256) {
        listener.push(chunk);
    }
    olaf::out::flush();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("store") => store(&args[2..]),
        Some("query") if args.len() == 4 => query(&args[2], &args[3]),
        Some("stats") if args.len() == 3 => stats(&read(&args[2])),
        _ => usage(),
    }
}
