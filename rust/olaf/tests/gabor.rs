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

//! The Gabor pipeline against output recorded from the C build
//! (`rust/bench/gabor/record_gabor_cases.sh`, cases in `rust/gabor-cases`).
//! `rust/bench/gabor/gabor_check.sh` runs the same comparison over the
//! whole benchmark corpus.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use olaf::cfmt::g;
use olaf::config::Config;
use olaf::db::Db;
use olaf::gabor::{self, diagnostics, GaborConfig, Mode, Settings};
use olaf::geometry::{AlignmentResult, Lookup};

fn rust_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

const FIXTURES: [&str; 4] = ["drese-midi", "hungarian-dance", "solo-trumpet", "vibe-ace"];
const PRESETS: [&str; 3] = ["gabor-pair", "gabor-triplet", "robust"];
const PROFILE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn fixture(name: &str) -> Vec<f32> {
    let ogg = rust_dir().join("fixtures").join(format!("{name}.ogg"));
    let out = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&ogg)
        .args(["-ac", "1", "-ar", "16000", "-f", "f32le", "-"])
        .output()
        .expect("run ffmpeg");
    assert!(out.status.success(), "ffmpeg failed on {name}");
    out.stdout
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

/// The excerpt and the 4 % faster excerpt `make_queries.py` cuts.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "as Python computes them"
)]
fn queries(x: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let start = 160_000.min(x.len() / 3);
    let clip = x[start..(start + 15 * 16000).min(x.len())].to_vec();
    let mut fast = Vec::new();
    let mut pos = 0.0f64;
    while pos + 1.0 < clip.len() as f64 {
        let i = pos as usize;
        let f = pos - i as f64;
        fast.push((f64::from(clip[i]) * (1.0 - f) + f64::from(clip[i + 1]) * f) as f32);
        pos += 1.04;
    }
    (clip, fast)
}

/// Reads like `fread`: as many samples as fit, until the end.
fn reader(samples: &[f32]) -> impl FnMut(&mut [f32]) -> i32 + '_ {
    let mut at = 0;
    move |out: &mut [f32]| {
        let n = out.len().min(samples.len() - at);
        out[..n].copy_from_slice(&samples[at..at + n]);
        at += n;
        i32::try_from(n).unwrap()
    }
}

fn fnv(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x} {}", bytes.len())
}

fn settings(preset: &str) -> (Config, GaborConfig) {
    let mut c = Config::default_desktop();
    // olaf (diagnostics only) keeps the default settings.
    let g = GaborConfig::apply_preset(preset, &mut c)
        .unwrap_or_else(|| GaborConfig::preset("gabor-triplet").unwrap());
    (c, g)
}

fn expected(name: &str) -> String {
    fs::read_to_string(rust_dir().join("gabor-cases").join(name)).unwrap()
}

#[test]
fn diagnostics_and_cache_match_c() {
    let audio: Vec<Vec<f32>> = FIXTURES.iter().map(|f| fixture(f)).collect();
    let (mut diag, mut cache) = (String::new(), String::new());
    for preset in ["olaf"].into_iter().chain(PRESETS) {
        let (c, gc) = settings(preset);
        for (name, samples) in FIXTURES.iter().zip(&audio) {
            for spectra in [false, true] {
                let mut out = Vec::new();
                let ok = diagnostics::print_index(
                    &c,
                    &mut reader(samples),
                    preset,
                    PROFILE,
                    gc.bands,
                    gc.low,
                    gc.high,
                    gc.reference,
                    gc.index_triplets,
                    spectra,
                    &mut out,
                );
                out.extend_from_slice(format!("ok={}\n", u8::from(ok)).as_bytes());
                writeln!(diag, "{preset} {name} {} {}", u8::from(spectra), fnv(&out)).unwrap();
            }
            if preset == "olaf" {
                continue;
            }
            let path = format!("{name}.raw");
            let (mut fps, mut meta) = (Vec::new(), Vec::new());
            let stats = gabor::run(
                &gc,
                &c,
                &mut reader(samples),
                Some(&path),
                &path,
                Settings::Cache(&mut fps, &mut meta),
                None,
            )
            .unwrap();
            let mut all = format!(
                "ok=1 fingerprints={} duration={}\n",
                stats.fingerprints,
                g(stats.duration, 17)
            )
            .into_bytes();
            all.extend(fps);
            all.extend(meta);
            writeln!(cache, "{preset} {name} {}", fnv(&all)).unwrap();
        }
    }
    assert_eq!(diag, expected("diag.txt"));
    assert_eq!(cache, expected("cache.txt"));
}

/// Diagnostics with edge settings, as `record_gabor_cases.sh` lists them in
/// `diag-edges.txt`. Index 5 goes through [`diagnostics::print`].
#[test]
fn diagnostics_with_edge_settings_match_c() {
    let short: Vec<f32> = fixture("solo-trumpet")[..16_000].to_vec();
    let mut got = String::new();
    let expected = expected("diag-edges.txt");
    for line in expected.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let n = |i: usize| f[i].parse::<i32>().unwrap();
        let (preset, bands, low, high, reference) = (f[0], n(1), n(2), n(3), n(4));
        let (mut c, _) = settings(preset);
        c.audio_sample_rate = n(5);
        c.audio_step_size = n(6);
        let mut out = Vec::new();
        let ok = if n(7) == 5 {
            diagnostics::print(
                &c,
                &mut reader(&short),
                preset,
                PROFILE,
                bands,
                low,
                high,
                reference,
                true,
                &mut out,
            )
        } else {
            diagnostics::print_index(
                &c,
                &mut reader(&short),
                preset,
                PROFILE,
                bands,
                low,
                high,
                reference,
                n(7),
                true,
                &mut out,
            )
        };
        out.extend_from_slice(format!("ok={}\n", u8::from(ok)).as_bytes());
        writeln!(got, "{} {}", f[..8].join(" "), fnv(&out)).unwrap();
    }
    assert_eq!(got, expected);
}

fn report(out: &mut String, r: &AlignmentResult, path: &[u8], step: f64) {
    writeln!(
        out,
        "match id={} count={} q={}..{} tf={} pf={} off={} cov={} score={} amb={} alt={},{} path={} step={}",
        r.id,
        r.count,
        r.query_start,
        r.query_stop,
        g(r.time_factor, 17),
        g(r.pitch_factor, 17),
        g(r.offset, 17),
        g(r.coverage, 17),
        g(r.score, 17),
        u8::from(r.ambiguous),
        g(r.alternative_offset, 17),
        g(r.alternative_score, 17),
        String::from_utf8_lossy(path),
        g(step, 17)
    )
    .unwrap();
}

/// How `gabor_c` runs: live, with `OLAF_LOOKUP`, with `OLAF_CANDIDATES`,
/// and with `OLAF_MAX_RESULTS`, `OLAF_MIN_MATCH`, `OLAF_KEEP_FOR` and
/// `OLAF_EVERY`.
#[derive(Clone, Copy, Default)]
struct Run {
    live: bool,
    lookup: Option<Lookup>,
    candidates: bool,
    max_results: Option<usize>,
    min_match: Option<i32>,
    keep_for: Option<f32>,
    every: Option<f32>,
}

const FILE: Run = Run {
    live: false,
    lookup: None,
    candidates: false,
    max_results: None,
    min_match: None,
    keep_for: None,
    every: None,
};

/// One `gabor_c` invocation: run each input, as a file or live.
fn session(
    out: &mut String,
    folder: &str,
    preset: &str,
    mode: Mode,
    inputs: &[(&str, &[f32])],
    run: Run,
) {
    let (mut c, mut gc) = settings(preset);
    if let Some(n) = run.max_results {
        c.max_results = n;
    }
    if let Some(n) = run.min_match {
        c.min_match_count = n;
    }
    if let Some(t) = run.keep_for {
        c.keep_matches_for = t;
    }
    if let Some(t) = run.every {
        c.print_result_every = t;
    }
    if let Some(l) = run.lookup {
        gc.lookup = l;
    }
    gc.candidates = run.candidates;
    let mut db = Db::new(folder, mode == Mode::Query);
    for (name, samples) in inputs {
        let mut found = String::new();
        let mut cb =
            |r: &AlignmentResult, path: &[u8], step: f64| report(&mut found, r, path, step);
        let stats = gabor::run(
            &gc,
            &c,
            &mut reader(samples),
            (!run.live).then_some(*name),
            name,
            Settings::Index(mode, &mut db),
            Some(&mut cb),
        );
        let s = stats.unwrap_or_default();
        out.push_str(&found);
        writeln!(
            out,
            "{name} ok={} fingerprints={} duration={}",
            u8::from(stats.is_some()),
            s.fingerprints,
            g(s.duration, 17)
        )
        .unwrap();
    }
    db.destroy();
}

const LOOKUPS: [Lookup; 5] = [
    Lookup::Broad,
    Lookup::AnchorWindow,
    Lookup::ExactGeometry,
    Lookup::RatioWindow,
    Lookup::Bounded,
];

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "the session list of record_gabor_cases.sh"
)]
fn store_query_and_delete_match_c() {
    let audio: Vec<(String, Vec<f32>)> = FIXTURES
        .iter()
        .map(|f| (format!("{f}.raw"), fixture(f)))
        .collect();
    let clips: Vec<(String, Vec<f32>, String, Vec<f32>)> = FIXTURES
        .iter()
        .zip(&audio)
        .map(|(f, (_, x))| {
            let (clip, fast) = queries(x);
            (format!("{f}.clip.raw"), clip, format!("{f}.fast.raw"), fast)
        })
        .collect();
    for preset in PRESETS {
        let folder =
            std::env::temp_dir().join(format!("olaf-gabor-test-{}-{preset}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let folder = format!("{}/", folder.display());
        let mut out = String::new();
        let all: Vec<(&str, &[f32])> = audio
            .iter()
            .map(|(n, x)| (n.as_str(), x.as_slice()))
            .collect();
        session(&mut out, &folder, preset, Mode::Store, &all, FILE);
        for (clip, x, fast, y) in &clips {
            session(
                &mut out,
                &folder,
                preset,
                Mode::Query,
                &[(clip, x), (fast, y)],
                FILE,
            );
        }
        session(
            &mut out,
            &folder,
            preset,
            Mode::Query,
            &[(&clips[0].2, &clips[0].3)],
            Run { live: true, ..FILE },
        );
        // All fixtures back to back: long enough for the windowed reports.
        let mix: Vec<f32> = audio.iter().flat_map(|(_, x)| x.iter().copied()).collect();
        let mix = [("mix.raw", mix.as_slice())];
        for run in [
            FILE,
            Run {
                max_results: Some(1),
                ..FILE
            },
            Run {
                min_match: Some(4),
                max_results: Some(3),
                ..FILE
            },
            Run {
                live: true,
                every: Some(1.0),
                keep_for: Some(2.0),
                ..FILE
            },
            Run {
                live: true,
                every: Some(2.0),
                keep_for: Some(0.0),
                min_match: Some(4),
                ..FILE
            },
            // Short enough that matches found at the very end expire in
            // the final report unless it ages them from the last hop.
            Run {
                live: true,
                every: Some(1.0),
                keep_for: Some(0.5),
                ..FILE
            },
        ] {
            session(&mut out, &folder, preset, Mode::Query, &mix, run);
        }
        let fast: Vec<(&str, &[f32])> = clips
            .iter()
            .map(|(_, _, n, y)| (n.as_str(), y.as_slice()))
            .collect();
        let candidates = Run {
            candidates: true,
            ..FILE
        };
        session(&mut out, &folder, preset, Mode::Query, &fast, candidates);
        let lookups: &[Lookup] = if preset == "robust" { &LOOKUPS } else { &[] };
        for (lookup, (clip, x, fast, y)) in lookups
            .iter()
            .flat_map(|l| clips.iter().map(move |clip| (*l, clip)))
        {
            let run = Run {
                lookup: Some(lookup),
                ..FILE
            };
            let recordings: [(&str, &[f32]); 2] = [(clip, x), (fast, y)];
            session(&mut out, &folder, preset, Mode::Query, &recordings, run);
        }
        session(
            &mut out,
            &folder,
            preset,
            Mode::Delete,
            &[all[0], all[3]],
            FILE,
        );
        for (clip, x, ..) in &clips {
            session(&mut out, &folder, preset, Mode::Query, &[(clip, x)], FILE);
        }
        let _ = fs::remove_dir_all(folder.trim_end_matches('/'));
        assert_eq!(out, expected(&format!("{preset}.out")), "{preset}");
    }
}
