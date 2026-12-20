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

//! How well does Olaf do its embedded job: recognising music through a
//! microphone on a microcontroller?
//!
//! The benchmark indexes 12 of the 16 corpus recordings, plus distractors
//! (the same 12 played faster or slower, or backwards) to grow the index to
//! a given number of hours. It then plays clips through the ESP32 matcher
//! ([`olaf::listener::Listener`], the sketch's code path) with the kinds of
//! damage a microphone in a room adds, and counts:
//!
//! - **recall**: clips whose best match is the right recording at the right
//!   time,
//! - **wrong**: clips whose best match is another recording or time,
//! - **false alarms**: clips of the 4 recordings left out of the index that
//!   report any match,
//! - the seconds of audio heard before the right answer was first printed,
//! - index bytes, peak heap and CPU time per second of audio.
//!
//! Usage: `olaf-embedded-bench <corpus/raw> [hours] [key=value]...`, where
//! the keys override [`Config::esp_32`] (see `apply`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use olaf::config::Config;
use olaf::listener::Listener;
use olaf::matcher::Match;
use olaf::packed::{pack_lossy, Lossy, PackedDb, Recording, Settings};

/// Counts live heap bytes and the peak, for the matcher's RAM.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: forwards to the system allocator and only adds counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(now, Ordering::Relaxed);
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

const RATE: f64 = 16000.0;

/// Recordings left out of the index: their clips must not match.
const HELD_OUT: [&str; 4] = [
    "198-209-0000",
    "Kevin_MacLeod_-_Vibe_Ace",
    "glacier-bay-humpback",
    "admiralbob77_-_Choice_-_Drum-bass",
];

/// A small deterministic generator, so every run uses the same clips.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        let (u, v) = (self.unit().max(1e-12), self.unit());
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    }
}

fn read_raw(path: &std::path::Path) -> Vec<f32> {
    let bytes = std::fs::read(path).expect("corpus file");
    bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

/// Plays `x` `speed` times as fast (linear interpolation).
fn resample(x: &[f32], speed: f64) -> Vec<f32> {
    let n = ((x.len() as f64 - 1.0) / speed) as usize;
    (0..n)
        .map(|i| {
            let p = i as f64 * speed;
            let j = p as usize;
            let f = (p - j as f64) as f32;
            x[j] * (1.0 - f) + x[(j + 1).min(x.len() - 1)] * f
        })
        .collect()
}

/// Index-time robustness check (olaf-next experiment): keep only the
/// fingerprints that also come out of `copies` damaged copies of the
/// recording (at least `need` of them, within one hop). The damage here is
/// not the benchmark's: white noise at 5 dB, and a 250 Hz to 3 kHz band with
/// noise at 10 dB.
#[derive(Clone, Copy)]
struct Robust {
    copies: u32,
    need: u32,
}

fn robust_fingerprint(config: &Config, audio: &[f32], r: Option<Robust>) -> Vec<(u64, u32)> {
    let clean = fingerprint(config, audio);
    let Some(r) = r else { return clean };
    let level = rms(audio).max(1e-6);
    let mut seen: std::collections::HashMap<(u64, u32), u32> = std::collections::HashMap::new();
    for k in 0..r.copies {
        let mut x = audio.to_vec();
        let mut rng = Rng(0x5eed_0000 + u64::from(k));
        let snr = if k % 2 == 0 {
            5.0
        } else {
            biquad(&mut x, 250.0, true);
            biquad(&mut x, 3000.0, false);
            10.0
        };
        let sigma = level / 10f64.powf(snr / 20.0);
        for v in &mut x {
            *v += (rng.gauss() * sigma) as f32;
        }
        let mut here = std::collections::HashSet::new();
        for (h, t) in fingerprint(config, &x) {
            for dt in [t.wrapping_sub(1), t, t + 1] {
                here.insert((h, dt));
            }
        }
        for k in here {
            *seen.entry(k).or_default() += 1;
        }
    }
    clean.into_iter().filter(|k| seen.get(k).copied().unwrap_or(0) >= r.need).collect()
}

/// Fingerprints of a whole recording, as `olaf_pack store` makes them.
fn fingerprint(config: &Config, audio: &[f32]) -> Vec<(u64, u32)> {
    olaf::processor::fingerprint_samples(config, audio)
        .expect("extraction")
        .0
}

/// What a microphone in a room does to a clip.
#[derive(Clone, Copy, Debug)]
enum Damage {
    Clean,
    Noise(f64),
    /// Speech from a held-out recording at this SNR.
    Babble(f64),
    /// A small speaker (300 Hz to 3.4 kHz) in a reverberant room, with
    /// noise at 15 dB SNR.
    Speaker,
}

impl Damage {
    fn name(self) -> String {
        match self {
            Damage::Clean => "clean".into(),
            Damage::Noise(snr) => format!("noise {snr} dB"),
            Damage::Babble(snr) => format!("speech {snr} dB"),
            Damage::Speaker => "speaker+room".into(),
        }
    }
}

const DAMAGES: [Damage; 6] = [
    Damage::Clean,
    Damage::Noise(10.0),
    Damage::Noise(5.0),
    Damage::Noise(0.0),
    Damage::Babble(5.0),
    Damage::Speaker,
];

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|&v| f64::from(v) * f64::from(v)).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

/// A biquad filter (RBJ cookbook), `high` for high-pass.
fn biquad(x: &mut [f32], cutoff: f64, high: bool) {
    let w = std::f64::consts::TAU * cutoff / RATE;
    let (s, c) = w.sin_cos();
    let alpha = s / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
    let (b0, b1, b2) = if high {
        ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0)
    } else {
        ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0)
    };
    let (a0, a1, a2) = (1.0 + alpha, -2.0 * c, 1.0 - alpha);
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    for v in x.iter_mut() {
        let x0 = f64::from(*v);
        let y0 = (b0 * x0 + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2) / a0;
        (x2, x1, y2, y1) = (x1, x0, y1, y0);
        *v = y0 as f32;
    }
}

fn damage(clip: &[f32], d: Damage, speech: &[f32], rng: &mut Rng) -> Vec<f32> {
    let mut x = clip.to_vec();
    let level = rms(clip).max(1e-6);
    let add_noise = |x: &mut [f32], snr: f64, rng: &mut Rng| {
        let sigma = level / 10f64.powf(snr / 20.0);
        for v in x.iter_mut() {
            *v += (rng.gauss() * sigma) as f32;
        }
    };
    match d {
        Damage::Clean => {}
        Damage::Noise(snr) => add_noise(&mut x, snr, rng),
        Damage::Babble(snr) => {
            let start = (rng.next() as usize) % (speech.len() - x.len());
            let part = &speech[start..start + x.len()];
            let gain = level / rms(part).max(1e-6) / 10f64.powf(snr / 20.0);
            for (v, &s) in x.iter_mut().zip(part) {
                *v += (f64::from(s) * gain) as f32;
            }
        }
        Damage::Speaker => {
            biquad(&mut x, 300.0, true);
            biquad(&mut x, 3400.0, false);
            // Sparse room response: 300 reflections decaying with RT60 0.5 s.
            let dry = x.clone();
            for _ in 0..300 {
                let delay = 80 + (rng.next() as usize) % 6400;
                let t = delay as f64 / RATE;
                let g = 0.35 * 10f64.powf(-3.0 * t / 0.5) * (rng.unit() * 2.0 - 1.0);
                for i in delay..x.len() {
                    x[i] += (f64::from(dry[i - delay]) * g) as f32;
                }
            }
            add_noise(&mut x, 15.0, rng);
        }
    }
    // Keep it in range, as a 16-bit microphone would.
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
    if peak > 0.99 {
        for v in &mut x {
            *v *= 0.99 / peak;
        }
    }
    x
}

/// Overrides `key=value` on the ESP32 settings.
fn apply(c: &mut Config, kv: &str) {
    let (k, v) = kv.split_once('=').expect("key=value");
    let i = || v.parse::<i32>().expect("integer");
    let f = || v.parse::<f32>().expect("number");
    match k {
        "eps" => c.number_of_eps_per_fp = i(),
        "range" => c.search_range = i(),
        "min_count" => c.min_match_count = i(),
        "min_runs" => c.min_pair_frame_runs = i() as u8,
        "collisions" => c.max_db_collisions = i() as usize,
        "max_eps" => c.max_event_points = i(),
        "ep_threshold" => c.event_point_threshold = i(),
        "max_fps" => c.max_fingerprints = i() as usize,
        "usages" => c.max_event_point_usages = i(),
        "min_dt" => c.min_time_distance = i(),
        "max_dt" => c.max_time_distance = i(),
        "min_df" => c.min_freq_distance = i(),
        "max_df" => c.max_freq_distance = i(),
        "filter_t" => {
            c.filter_size_time = i();
            c.half_filter_size_time = i() / 2;
        }
        "filter_f" => {
            c.filter_size_frequency = i();
            c.half_filter_size_frequency = i() / 2;
        }
        "min_mag" => c.min_event_point_magnitude = f(),
        "min_bin" => c.min_frequency_bin = i(),
        "max_bin" => c.max_frequency_bin = i(),
        "keep" => c.keep_matches_for = f(),
        "min_diff" => c.min_match_time_diff = f(),
        "merge" => c.ext.merge_adjacent_offsets = i() != 0,
        _ => panic!("unknown setting {k}"),
    }
}

struct Outcome {
    correct: bool,
    wrong: bool,
    any: bool,
    /// Seconds of audio heard when the right answer was first reported.
    latency: Option<f64>,
    /// Peak heap bytes the listener used.
    heap: usize,
}

fn listen(config: &Config, db: PackedDb<'_>, audio: &[f32], truth: Option<(u32, f64)>) -> Outcome {
    let heard = std::cell::Cell::new(0usize);
    let mut best: Option<(i32, u32, f64)> = None;
    let mut latency = None;
    let mut any = false;
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    {
        let mut on_result = |m: &Match<'_>| {
            if m.match_count == 0 {
                return;
            }
            any = true;
            let offset = f64::from(m.reference_start) - f64::from(m.query_start);
            if let Some((id, true_offset)) = truth {
                if m.match_identifier == id && (offset - true_offset).abs() <= 1.0 && latency.is_none() {
                    latency = Some(heard.get() as f64 / RATE);
                }
            }
            if best.is_none_or(|b| m.match_count > b.0) {
                best = Some((m.match_count, m.match_identifier, offset));
            }
        };
        let mut listener = Listener::new(config, db, &mut on_result).expect("settings");
        for chunk in audio.chunks(256) {
            heard.set(heard.get() + chunk.len());
            listener.push(chunk);
        }
    }
    let heap = PEAK.load(Ordering::Relaxed) - base;
    let correct = match (best, truth) {
        (Some((_, id, off)), Some((tid, toff))) => id == tid && (off - toff).abs() <= 1.0,
        _ => false,
    };
    Outcome {
        correct,
        wrong: best.is_some() && !correct,
        any,
        latency,
        heap,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let corpus = std::path::Path::new(args.get(1).expect("usage: olaf-embedded-bench <corpus/raw> [hours] [key=value]..."));
    let hours: f64 = args.get(2).map_or(0.0, |h| h.parse().expect("hours"));
    // `library` starts from Config::esp_32_library (and its store settings)
    // instead of the upstream ESP32 settings.
    // `store_fps=N` limits fingerprints per frame for the index only.
    let mut config = Config::esp_32();
    let mut store_fps = None;
    let mut library_store = false;
    let mut store_only = Vec::new();
    // `hash_drop=N`, `hop_shift=N`: lossy packing (olaf-next).
    let mut lossy = Lossy::default();
    // `robust=copies/need`: index-time robustness check.
    let mut robust = None;
    for kv in args.iter().skip(3) {
        if let Some(rest) = kv.strip_prefix("store:") {
            store_only.push(rest.to_string());
            continue;
        }
        if kv == "library" {
            config = Settings::Esp32Library.config();
            library_store = true;
        } else if let Some(n) = kv.strip_prefix("max_repeats=") {
            lossy.max_repeats = n.parse().expect("max_repeats");
        } else if let Some(n) = kv.strip_prefix("robust=") {
            let (c, n) = n.split_once('/').expect("robust=copies/need");
            robust = Some(Robust { copies: c.parse().expect("copies"), need: n.parse().expect("need") });
        } else if let Some(n) = kv.strip_prefix("hash_drop=") {
            lossy.hash_drop = n.parse().expect("hash_drop");
        } else if let Some(n) = kv.strip_prefix("hop_shift=") {
            lossy.hop_shift = n.parse().expect("hop_shift");
        } else if let Some(n) = kv.strip_prefix("store_fps=") {
            store_fps = Some(n.parse::<usize>().expect("store_fps"));
        } else {
            apply(&mut config, kv);
        }
    }
    assert!(config.check(), "invalid settings");
    let clip_seconds = std::env::var("CLIP").map_or(10.0, |v| v.parse().expect("CLIP"));

    let mut names: Vec<String> = std::fs::read_dir(corpus)
        .expect("corpus")
        .filter_map(|e| {
            let p = e.ok()?.path();
            if p.extension()? == "raw" {
                Some(p.file_stem()?.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect();
    names.sort();
    let audio: Vec<Vec<f32>> = names.iter().map(|n| read_raw(&corpus.join(format!("{n}.raw")))).collect();
    let indexed: Vec<usize> = (0..names.len()).filter(|&i| !HELD_OUT.contains(&names[i].as_str())).collect();
    let held: Vec<usize> = (0..names.len()).filter(|&i| HELD_OUT.contains(&names[i].as_str())).collect();
    let speech = &audio[names.iter().position(|n| n == "198-209-0000").expect("speech recording")];

    // The index: the 12 recordings, then distractors until `hours`.
    let t0 = Instant::now();
    let mut store_config = if library_store {
        let mut c = Settings::Esp32Library.store_config();
        // Overrides of the query settings apply to the index too, except
        // the ones the index sets itself.
        let (fps, ft, hft) = (c.max_fingerprints, c.filter_size_time, c.half_filter_size_time);
        c = config.clone();
        (c.max_fingerprints, c.filter_size_time, c.half_filter_size_time) = (fps, ft, hft);
        c
    } else {
        config.clone()
    };
    store_config.max_results = 10;
    if let Some(n) = store_fps {
        store_config.max_fingerprints = n;
    }
    // `store:key=value` changes the settings of the index only.
    for kv in &store_only {
        apply(&mut store_config, kv);
    }
    let mut refs: Vec<(u32, String, f64, Vec<(u64, u32)>)> = Vec::new();
    for (k, &i) in indexed.iter().enumerate() {
        let a = &audio[i];
        refs.push((k as u32 + 1, names[i].clone(), a.len() as f64 / RATE, robust_fingerprint(&store_config, a, robust)));
    }
    // The in-memory extraction must be what `olaf_pack store` does to a file.
    let first = corpus.join(format!("{}.raw", names[indexed[0]]));
    let from_file = olaf::processor::fingerprint_file(&store_config, first.to_str().expect("path"))
        .expect("readable")
        .expect("extraction");
    if robust.is_none() {
        assert_eq!(from_file.0, refs[0].3, "extraction differs from olaf_pack's");
    }
    let base_seconds: f64 = refs.iter().map(|r| r.2).sum();
    let mut seconds = base_seconds;
    let mut variant = 0u32;
    let speeds = [0.93, 1.07, 0.88, 1.12, 0.84, 1.17, 0.80, 1.22, 0.76, 1.27, 0.73, 1.33];
    while seconds < hours * 3600.0 {
        // Speed changes, each also played backwards; then the same again
        // with a small gain change and noise floor so they stay distinct.
        let speed = speeds[(variant / 2) as usize % speeds.len()]
            * (1.0 + 0.011 * f64::from(variant / (2 * speeds.len() as u32)));
        let backwards = variant % 2 == 1;
        let work: Vec<_> = std::thread::scope(|s| {
            let handles: Vec<_> = indexed
                .iter()
                .map(|&i| {
                    let (a, sc) = (&audio[i], &store_config);
                    s.spawn(move || {
                        let mut x = resample(a, speed);
                        if backwards {
                            x.reverse();
                        }
                        let fps = robust_fingerprint(sc, &x, robust);
                        (x.len() as f64 / RATE, fps)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("thread")).collect()
        });
        for (&i, (dur, fps)) in indexed.iter().zip(work) {
            refs.push((
                1000 + variant * 100 + i as u32,
                format!("{}@{speed:.3}{}", names[i], if backwards { "r" } else { "" }),
                dur,
                fps,
            ));
            seconds += dur;
            if seconds >= hours * 3600.0 {
                break;
            }
        }
        variant += 1;
    }
    let recordings: Vec<Recording<'_>> = refs
        .iter()
        .map(|r| Recording { id: r.0, path: r.1.as_bytes(), duration: r.2, fingerprints: &r.3 })
        .collect();
    let fps: usize = refs.iter().map(|r| r.3.len()).sum();
    let bytes = pack_lossy(&recordings, Settings::Esp32, lossy).expect("index fits");
    let build_time = t0.elapsed().as_secs_f64();

    // Clips: 6 per indexed recording and condition, 12 per held-out one.
    let clip = (clip_seconds * RATE) as usize;
    // SEED picks another set of clips, to check a setting on clips it was
    // not chosen with.
    let mut rng = Rng(std::env::var("SEED").map_or(42, |v| v.parse().expect("SEED")));
    let mut jobs = Vec::new();
    for (k, &i) in indexed.iter().enumerate() {
        if audio[i].len() < clip + 16000 {
            continue;
        }
        for _ in 0..6 {
            let start = (rng.next() as usize) % (audio[i].len() - clip);
            for d in DAMAGES {
                jobs.push((Some((k as u32 + 1, start as f64 / RATE)), i, start, d, rng.next()));
            }
        }
    }
    let positives = jobs.len();
    for &i in &held {
        if audio[i].len() < clip + 16000 {
            continue;
        }
        for _ in 0..12 {
            let start = (rng.next() as usize) % (audio[i].len() - clip);
            for d in [Damage::Clean, Damage::Noise(5.0), Damage::Babble(5.0), Damage::Speaker] {
                jobs.push((None, i, start, d, rng.next()));
            }
        }
    }

    let db = PackedDb::new(&bytes).expect("valid");
    let clips: Vec<Vec<f32>> = jobs
        .iter()
        .map(|&(_, i, start, d, seed)| damage(&audio[i][start..start + clip], d, speech, &mut Rng(seed)))
        .collect();
    // Diagnostics (capacity warnings) go to standard error.
    let t1 = Instant::now();
    // One thread, as on the device; the CPU time is the matcher's alone.
    let outcomes: Vec<Outcome> = jobs
        .iter()
        .zip(&clips)
        .map(|(&(truth, ..), x)| listen(&config, db, x, truth))
        .collect();
    let query_time = t1.elapsed().as_secs_f64();
    if std::env::var("MISSES").is_ok() {
        for ((truth, i, start, d, _), (o, x)) in jobs.iter().zip(outcomes.iter().zip(&clips)).take(positives) {
            if !o.correct {
                let _ = truth;
                eprintln!("miss {} at {:.1}s {} rms {:.4}", names[*i], *start as f64 / RATE, d.name(), rms(x));
            }
        }
    }
    let heap = outcomes.iter().map(|o| o.heap).max().unwrap_or(0);

    // Report.
    println!("index: {} recordings, {:.2} h, {} fingerprints, {} bytes ({:.2} B/fp; upstream's format: {} bytes), built in {:.1} s",
        refs.len(), seconds / 3600.0, fps, bytes.len(), bytes.len() as f64 / fps as f64, fps * 8, build_time);
    println!("settings: {}", args[3..].join(" "));
    let mut total = (0, 0, 0);
    for d in DAMAGES {
        let (mut n, mut ok, mut wrong, mut lat) = (0, 0, 0, Vec::new());
        for ((truth, _, _, dd, _), o) in jobs.iter().zip(&outcomes).take(positives) {
            let _ = truth;
            if dd.name() != d.name() {
                continue;
            }
            n += 1;
            ok += usize::from(o.correct);
            wrong += usize::from(o.wrong);
            if let Some(l) = o.latency {
                lat.push(l);
            }
        }
        lat.sort_by(f64::total_cmp);
        let median = lat.get(lat.len() / 2).copied().unwrap_or(f64::NAN);
        println!("  {:<14} recall {:>5.1}%  wrong {:>4.1}%  median time to answer {:.1} s", d.name(), 100.0 * ok as f64 / n as f64, 100.0 * wrong as f64 / n as f64, median);
        total.0 += n;
        total.1 += ok;
        total.2 += wrong;
    }
    let negatives = &outcomes[positives..];
    let alarms = negatives.iter().filter(|o| o.any).count();
    let audio_seconds = jobs.len() as f64 * clip_seconds;
    println!(
        "RESULT recall {:.1}% wrong {:.1}% false_alarms {:.1}% ({}/{}) cpu {:.3} ms per audio s, heap peak {} KiB",
        100.0 * total.1 as f64 / total.0 as f64,
        100.0 * total.2 as f64 / total.0 as f64,
        100.0 * alarms as f64 / negatives.len() as f64,
        alarms,
        negatives.len(),
        1000.0 * query_time / audio_seconds,
        heap / 1024
    );
}
