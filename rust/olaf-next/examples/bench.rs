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
//! Compares olaf-next (`olaf_next::Matcher`) with the exact one on the same clips.
//!
//!     cargo run --release -p olaf-next --example bench -- eval [CORPUS_DIR]
//!     cargo run --release -p olaf-next --example bench -- peaks RECORDING.raw OUT.peaks
//!
//! `eval` takes the first 30 s of eight recordings of the corpus
//! (`rust/bench/fetch_corpus.sh`) as references, or in another directory
//! of 16 kHz mono 32-bit float files every recording that is long enough.
//! Each is played from 24 places, clean, with noise as loud as the music,
//! and through a simulated small speaker in a room. For false alarms every
//! reference listens to all other recordings, at three speeds, and to
//! noise. The settings were chosen on the corpus, so only another
//! directory is an independent check. A match counts from the first block that the
//! Listen page would act on: the second report of the same place for the
//! exact matcher (`js/match_tracker.js`), the first for olaf-next.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "seconds of audio and small counts"
)]

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::error::Error;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::{env, fs, thread};

use olaf::config::Config;
use olaf::features::{Features, Status};
use olaf::fp_extractor::hash;
use olaf::listener::Listener;
use olaf::matcher::Match;
use olaf::mem::{try_pack, MemDb, Reference};
use olaf::spectral::Spectral;
use olaf_next::{pack_peaks, Matcher, Recording};

const RATE: usize = 16_000;
const REFERENCES: [&str; 8] = [
    "Hungarian_Dance_number_5_-_Allegro_in_F_",
    "147793__setuniman__sweet-waltz-0i-22mi",
    "442789__lena-orsa__happy-music-pistachio",
    "Karissa_Hobbs_-_Lets_Go_Fishin",
    "Kevin_MacLeod_-_P_I_Tchaikovsky_Dance_of",
    "Kevin_MacLeod_-_Vibe_Ace",
    "drese-midi",
    "pibble",
];
const SOUNDS: [&str; 3] = ["clean", "noise", "room"];
const CLIP_SECONDS: usize = 6;
const PLACE_TOLERANCE: f32 = 0.3;

struct Random(u32);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 as f32 / 2_147_483_648.0 - 1.0
    }
}

fn read_raw(path: &str) -> Result<Vec<f32>, Box<dyn Error>> {
    let bytes = fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect())
}

fn loudness(samples: &[f32]) -> f32 {
    (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt()
}

fn with_noise(samples: &[f32], share: f32, random: &mut Random) -> Vec<f32> {
    let level = loudness(samples) * share * 3f32.sqrt();
    samples.iter().map(|v| v + level * random.next()).collect()
}

fn in_a_room(samples: &[f32], random: &mut Random) -> Vec<f32> {
    let mut echoes = vec![(0, 1.0)];
    for i in 1..60 {
        let delay = i * 67 + (random.next().abs() * 60.0) as usize;
        echoes.push((delay, 0.5 * random.next() * (-(delay as f32) / 900.0).exp()));
    }
    let mut heard = vec![0.0; samples.len()];
    for (delay, gain) in echoes {
        for (out, sample) in heard[delay..].iter_mut().zip(samples) {
            *out += gain * sample;
        }
    }
    let (mut before, mut treble) = (0.0, 0.0);
    for v in &mut heard {
        treble = 0.89 * (treble + *v - before);
        before = *v;
        *v = treble;
    }
    with_noise(&heard, 0.23, random)
}

fn at_speed(samples: &[f32], speed: f32) -> Vec<f32> {
    let len = (samples.len() as f32 / speed) as usize - 2;
    (0..len)
        .map(|i| {
            let at = i as f32 * speed;
            let before = at as usize;
            let share = at - before as f32;
            samples[before] * (1.0 - share) + samples[before + 1] * share
        })
        .collect()
}

struct Indexes {
    exact: Vec<u64>,
    live: Vec<u8>,
}

fn exact_index(samples: &[f32]) -> Vec<u64> {
    let config = Config::mem();
    let mut features = Features::new(&config, false);
    let mut spectral = Spectral::new(256, false).expect("a valid hop");
    let mut packed = Vec::new();
    let mut store = |features: &mut Features| {
        while features.next() == Status::Ready {
            let keys = features.fingerprints().iter();
            packed.extend(keys.filter_map(|f| try_pack(hash(f), f.time_index1.cast_unsigned())));
        }
    };
    for hop in samples.chunks(256) {
        spectral.feed(hop);
        while let Some(power) = spectral.next() {
            features.push(power);
            store(&mut features);
        }
    }
    features.close();
    store(&mut features);
    packed.sort_unstable();
    packed
}

struct Found {
    seconds: f32,
    offset: f32,
}

fn by_block(samples: &[f32], mut push: impl FnMut(&[f32]), clock: &Cell<f32>) {
    for (i, hop) in samples.chunks(256).enumerate() {
        clock.set(((i + 1) * 256) as f32 / RATE as f32);
        push(hop);
    }
}

fn exact(samples: &[f32], index: &[u64]) -> Option<Found> {
    let config = Config::esp_32();
    let reference = Reference {
        fps: index,
        audio_id: 1,
        audio_path: b"",
        audio_duration: 30.0,
    };
    let (clock, places, found) = (
        Cell::new(0.0),
        RefCell::new(BTreeMap::new()),
        RefCell::new(None),
    );
    let mut listener = Listener::new(&config, MemDb::new(reference), |m: &Match<'_>| {
        if m.query_start <= 0.0 || found.borrow().is_some() {
            return;
        }
        let offset = m.reference_start - m.query_start;
        let mut places = places.borrow_mut();
        let reports = places.entry((offset * 2.0).round() as i32).or_insert(0);
        *reports += 1;
        if *reports == 2 {
            *found.borrow_mut() = Some(Found {
                seconds: clock.get(),
                offset,
            });
        }
    })
    .expect("valid settings");
    by_block(samples, |hop| listener.push(hop), &clock);
    drop(listener);
    found.into_inner()
}

fn live(samples: &[f32], peaks: &[u8]) -> Option<Found> {
    let (clock, found) = (Cell::new(0.0), RefCell::new(None));
    let reference = Recording {
        peaks,
        audio_id: 1,
        audio_path: b"",
    };
    let mut matcher = Matcher::new(reference, |m: &Match<'_>| {
        if m.match_count > 0 {
            let offset = m.reference_start - m.query_start;
            found.borrow_mut().get_or_insert(Found {
                seconds: clock.get(),
                offset,
            });
        }
    })
    .expect("a recording with peaks");
    by_block(samples, |hop| matcher.push(hop), &clock);
    drop(matcher);
    found.into_inner()
}

fn on_all_cores<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    let cores = thread::available_parallelism().map_or(1, usize::from);
    thread::scope(|scope| {
        for _ in 0..cores {
            scope.spawn(|| {
                while let Some((i, item)) = Some(next.fetch_add(1, Ordering::Relaxed))
                    .and_then(|i| Some((i, items.get(i)?)))
                {
                    let result = work(item);
                    done.lock().expect("no worker panicked").push((i, result));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("no worker panicked");
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

struct Clip {
    reference: usize,
    sound: usize,
    starts: f32,
    samples: Vec<f32>,
}

fn clips(recordings: &[(String, Vec<f32>)], names: &[usize]) -> Vec<Clip> {
    let (mut places, mut noise) = (Random(7), Random(99));
    let mut clips = Vec::new();
    for (reference, &recording) in names.iter().enumerate() {
        for second in 0..24 {
            let start = second * RATE + (places.next().abs() * 4000.0) as usize;
            let samples = &recordings[recording].1[start..start + CLIP_SECONDS * RATE];
            for sound in 0..SOUNDS.len() {
                let samples = match sound {
                    0 => samples.to_vec(),
                    1 => with_noise(samples, 1.0, &mut noise),
                    _ => in_a_room(samples, &mut noise),
                };
                clips.push(Clip {
                    reference,
                    sound,
                    starts: start as f32 / RATE as f32,
                    samples,
                });
            }
        }
    }
    clips
}

fn strangers(recordings: &[(String, Vec<f32>)]) -> Vec<(usize, Vec<f32>)> {
    let mut clips = Vec::new();
    for (recording, (_, samples)) in recordings.iter().enumerate() {
        for speed in [1.0, 0.93, 1.08] {
            let played = at_speed(samples, speed);
            let long_enough = played.chunks(10 * RATE).filter(|c| c.len() >= 3 * RATE);
            clips.extend(long_enough.map(|c| (recording, c.to_vec())));
        }
    }
    let mut random = Random(5);
    clips.extend((0..10).map(|_| {
        (
            usize::MAX,
            (0..10 * RATE).map(|_| 0.3 * random.next()).collect(),
        )
    }));
    clips
}

fn at_share(sorted: &[f32], share: f32) -> f32 {
    let at = (sorted.len() as f32 * share) as usize;
    sorted.get(at).copied().unwrap_or(f32::NAN)
}

fn references(recordings: &[(String, Vec<f32>)]) -> Vec<usize> {
    let long_enough = (0..recordings.len()).filter(|&r| recordings[r].1.len() >= 31 * RATE);
    let (chosen, others): (Vec<_>, Vec<_>) =
        long_enough.partition(|&r| REFERENCES.contains(&&*recordings[r].0));
    if chosen.is_empty() {
        others
    } else {
        chosen
    }
}

fn eval(corpus: &str) -> Result<(), Box<dyn Error>> {
    let mut paths: Vec<_> = fs::read_dir(corpus)?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    let mut recordings = Vec::new();
    for path in paths {
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        recordings.push((name, read_raw(&path.to_string_lossy())?));
    }
    let names = references(&recordings);
    let indexes: Vec<Indexes> = names
        .iter()
        .map(|&r| {
            let samples = &recordings[r].1[..30 * RATE];
            Indexes {
                exact: exact_index(samples),
                live: pack_peaks(samples),
            }
        })
        .collect();
    let clips = clips(&recordings, &names);
    let strangers = strangers(&recordings);
    let trials: Vec<(usize, &[f32])> = strangers
        .iter()
        .flat_map(|(recording, samples)| {
            let others = (0..names.len()).filter(|&r| names[r] != *recording);
            others.map(|r| (r, &samples[..]))
        })
        .collect();
    let listen = |matcher: &str, reference: usize, samples: &[f32]| {
        let index = &indexes[reference];
        if matcher == "exact" {
            exact(samples, &index.exact)
        } else {
            live(samples, &index.live)
        }
    };

    println!(
        "matcher  sound   median   90%  right place  wrong place  no match in {CLIP_SECONDS} s"
    );
    for matcher in ["exact", "next"] {
        let found = on_all_cores(&clips, |c| listen(matcher, c.reference, &c.samples));
        for (sound, sound_name) in SOUNDS.iter().enumerate() {
            let chosen = clips.iter().zip(&found).filter(|(c, _)| c.sound == sound);
            let (mut times, mut wrong, mut missed) = (Vec::new(), 0, 0);
            for (clip, found) in chosen {
                match found {
                    None => missed += 1,
                    Some(f) if (f.offset - clip.starts).abs() > PLACE_TOLERANCE => wrong += 1,
                    Some(f) => times.push(f.seconds),
                }
            }
            times.sort_by(f32::total_cmp);
            let right = times.len();
            let (median, most) = (at_share(&times, 0.5), at_share(&times, 0.9));
            println!("{matcher:8} {sound_name:6} {median:6.2} s {most:5.2} s {right:8} {wrong:12} {missed:12}");
        }
        let alarms = on_all_cores(&trials, |(r, samples)| {
            listen(matcher, *r, samples).is_some()
        });
        let count = alarms.iter().filter(|&&a| a).count();
        println!(
            "{matcher:8} false alarms: {count} in {} trials of up to 10 s",
            trials.len()
        );
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["eval"] => eval(concat!(env!("CARGO_MANIFEST_DIR"), "/../bench/corpus/raw")),
        ["eval", corpus] => eval(corpus),
        ["peaks", recording, out] => Ok(fs::write(out, pack_peaks(&read_raw(recording)?))?),
        _ => Err("usage: bench eval [CORPUS_DIR] | peaks RECORDING.raw OUT.peaks".into()),
    }
}
