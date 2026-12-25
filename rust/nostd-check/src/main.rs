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

//! Runs the `no_std` build of the `olaf` crate on the host: the same FFT
//! front end, feature extractor, matcher and in-memory index an ESP32
//! build uses, without the standard library inside the crate.
//!
//! ```text
//! olaf-nostd-check print audio.raw   # fingerprints, as `olaf_mem print`
//! olaf-nostd-check query audio.raw   # matches, as `olaf_mem query`
//! olaf-nostd-check listen < audio.s16 # the ESP32 sketch's live matching
//! ```
//!
//! Standard output must equal `olaf_mem`'s (see rust/bench/mem_check.sh).

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Counts live and peak heap bytes, to size a microcontroller's heap
/// (`OLAF_HEAP_REPORT=1` prints the peak on stderr).
struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

use olaf::config::Config;
use olaf::features::{Features, Status};
use olaf::fp_extractor::hash;
use olaf::index::Index;
use olaf::matcher::{Match, Matcher};
use olaf::mem::{reference, MemDb};
use olaf::packed::PackedDb;
use olaf::spectral::Spectral;

fn diag(args: std::fmt::Arguments<'_>) {
    eprint!("{args}");
}

/// The ESP32 sketch sets `stderr = stdout`, so its diagnostics go to Serial.
fn diag_to_stdout(args: std::fmt::Arguments<'_>) {
    print!("{args}");
}

fn listen(packed_index: Option<&str>) {
    olaf::diag::set_sink(diag_to_stdout);
    let Some(path) = packed_index else {
        return listen_to(&Config::esp_32(), MemDb::new(reference()));
    };
    let bytes = std::fs::read(path).expect("packed index file");
    let db = PackedDb::new(&bytes).expect("packed index");
    listen_to(&db.settings().config(), db);
}

fn listen_to(config: &Config, db: impl Index) {
    use std::io::Read;
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).expect("audio");
    // Count only what the matcher allocates, not the input.
    let baseline = LIVE.load(Ordering::Relaxed);
    PEAK.store(baseline, Ordering::Relaxed);
    let on_result = |m: &Match<'_>| {
        let mut o = std::io::stdout().lock();
        let _ = write!(o, "{}, {}, {}, ", m.match_count, f(m.query_start, 2), f(m.query_stop, 2));
        let _ = o.write_all(m.path);
        let _ = writeln!(o, ", {}, {}, {}", m.match_identifier, f(m.reference_start, 2), f(m.reference_stop, 2));
    };
    let Some(mut listener) = olaf::listener::Listener::new(config, db, on_result) else {
        std::process::exit(1)
    };
    // 64-byte reads, as the sketch's i2s_read.
    for chunk in input.chunks(64) {
        let samples: Vec<f32> = chunk
            .chunks_exact(2)
            .map(|b| olaf::listener::i16_sample(i16::from_le_bytes([b[0], b[1]]), 40))
            .collect();
        listener.push(&samples);
        if listener.failed() {
            break;
        }
    }
    if std::env::var_os("OLAF_HEAP_REPORT").is_some() {
        eprintln!("peak heap: {} bytes", PEAK.load(Ordering::Relaxed) - baseline);
    }
}

/// `printf("%.Nf")` for finite values.
fn f(v: f32, p: usize) -> String {
    format!("{:.*}", p, v as f64)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args[1] == "listen" {
        return listen(args.get(2).map(String::as_str));
    }
    olaf::diag::set_sink(diag);
    let (mode, path) = (args[1].as_str(), &args[2]);
    let bytes = std::fs::read(path).expect("audio");
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();

    let config = Config::mem();
    let hop = config.audio_step_size as usize;
    let query = mode == "query";
    let mut features = Features::new(&config, query);
    let mut frontend = Spectral::new(hop, config.sqrt_magnitude).expect("front end");
    let mut db = MemDb::new(reference());
    let out = std::io::stdout();
    let mut out = out.lock();
    let mut matcher = Matcher::new(&config, |m: &Match<'_>| {
        let mut o = std::io::stdout().lock();
        let _ = write!(
            o,
            "{}, {}, {}, ",
            m.match_count,
            f(m.query_start, 2),
            f(m.query_stop, 2)
        );
        let _ = o.write_all(m.path);
        let _ = writeln!(
            o,
            ", {}, {}, {}",
            m.match_identifier,
            f(m.reference_start, 2),
            f(m.reference_stop, 2)
        );
    });
    if !query {
        let _ = writeln!(out, "fp_hash, t1, f1, m1, t2, f2, m2, t3, f3, m3");
    }

    // The loop of processor::drive, with the file in memory.
    let mut chunks = samples.chunks(hop);
    let mut eof = false;
    loop {
        let status = features.next();
        if status == Status::NeedInput {
            loop {
                if let Some(power) = frontend.next() {
                    features.push(power);
                    break;
                }
                if eof {
                    features.close();
                    break;
                }
                let chunk = chunks.next().unwrap_or(&[]);
                eof = chunk.len() < hop;
                frontend.feed(chunk);
                if eof {
                    frontend.flush();
                }
            }
            continue;
        }
        if status != Status::Ready {
            break;
        }
        let fps = features.fingerprints();
        if fps.is_empty() {
            continue;
        }
        if query {
            matcher.match_fingerprints(&mut db, fps);
        } else {
            for p in fps {
                let _ = writeln!(
                    out,
                    "{}, {}, {}, {}, {}, {}, {}, {}, {}, {}",
                    hash(p),
                    p.time_index1,
                    p.frequency_bin1,
                    f(p.magnitude1, 6),
                    p.time_index2,
                    p.frequency_bin2,
                    f(p.magnitude2, 6),
                    p.time_index3,
                    p.frequency_bin3,
                    f(p.magnitude3, 6)
                );
            }
        }
    }
    if query {
        matcher.print_results(&mut db);
    }
}
