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

//! `olaf_diagnostics.c`: JSON Lines with the frequency axis, spectra, peaks
//! and fingerprints of one recording, for either backend, without an index.

use std::fmt::Write as _;
use std::io::Write;

use super::{Frontend, Source};
use crate::cfmt::g;
use crate::config::Config;
use crate::features::{Features, Status};
use crate::fp_extractor::hash;
use crate::gbr::{Analyzer, Scale};
use crate::geometry::{Geometry, Point, INVARIANT, PAIR, TRIPLET};
use crate::log_peaks::LogPeaks;
use crate::spectral::Spectral;

/// The sampling interval of each band, in samples, recomputed from the
/// analysis plan: the grid exposes a uniform grid only.
fn band_steps(
    front: &Frontend,
    sample_rate: f64,
    bands: f64,
    low: f64,
    high: f64,
    reference: f64,
) -> Option<Vec<u64>> {
    let scale = Scale::new(bands, low / sample_rate, reference / sample_rate)?;
    let a = Analyzer::new(&scale)?;
    let axis = front.frequencies();
    let mut steps = Vec::with_capacity(axis.len());
    for band in (0..a.n_bandpass_bands()).rev() {
        let hz = scale.bandpass_band_ff(f64::from(band)) * sample_rate;
        if hz < low || hz > high {
            continue;
        }
        let shift = a.band_step_log2(band);
        if off_axis(axis, steps.len(), hz, shift) {
            return None;
        }
        steps.push(1u64 << shift);
    }
    (steps.len() == axis.len()).then_some(steps)
}

/// Whether band `hz` with step `1 << shift` fails to be axis entry `at`.
/// The frontend builds its axis from the same scale and bounds, so this
/// guard from C never fires.
#[expect(clippy::float_cmp, reason = "C requires the same frequencies")]
fn off_axis(axis: &[f64], at: usize, hz: f64, shift: i32) -> bool {
    at >= axis.len() || hz != axis[at] || !(0..63).contains(&shift)
}

fn fingerprint(out: &mut dyn Write, key: u64, frame: u32) -> bool {
    writeln!(
        out,
        "{{\"type\":\"fingerprint\",\"frame\":{frame},\"hash\":{key}}}"
    )
    .is_ok()
}

fn peak(out: &mut dyn Write, frame: i64, bin: i32, value: f32) -> bool {
    value.is_finite()
        && writeln!(
            out,
            "{{\"type\":\"peak\",\"frame\":{frame},\"bin\":{bin},\"value\":{}}}",
            g(value, 9)
        )
        .is_ok()
}

fn spectrum(out: &mut dyn Write, power: &[f32], frame: i64, sample: i64) -> bool {
    if !power.iter().all(|p| p.is_finite()) {
        return false;
    }
    let mut line =
        format!("{{\"type\":\"spectrum\",\"frame\":{frame},\"sample\":{sample},\"values\":[");
    for (i, p) in power.iter().enumerate() {
        let _ = write!(line, "{}{}", if i == 0 { "" } else { "," }, g(*p, 9));
    }
    line.push_str("]}\n");
    out.write_all(line.as_bytes()).is_ok()
}

/// Drains the feature stream after one spectrum, or after the end of input.
fn print_features(
    out: &mut dyn Write,
    features: &mut Features,
    power: Option<&[f32; crate::ep_extractor::BINS]>,
) -> bool {
    match power {
        Some(p) => features.push(p),
        None => features.close(),
    }
    let status = loop {
        let status = features.next();
        if status != Status::Ready {
            break status;
        }
        for p in features.peaks() {
            if !peak(out, i64::from(p.time_index), p.frequency_bin, p.magnitude) {
                return false;
            }
        }
        for f in features.fingerprints() {
            #[expect(clippy::cast_sign_loss, reason = "C passes the int as uint32_t")]
            let frame = f.time_index1 as u32;
            if !fingerprint(out, hash(f), frame) {
                return false;
            }
        }
    };
    status
        == if power.is_some() {
            Status::NeedInput
        } else {
            Status::Eof
        }
}

#[expect(clippy::large_enum_variant, reason = "one per call")]
enum Pipeline {
    Fft(Spectral, Box<Features>),
    Gabor(Frontend, LogPeaks, Geometry),
}

struct FftTime {
    frame: i64,
    hop: i64,
}

fn print_fft(
    out: &mut dyn Write,
    s: &mut Spectral,
    features: &mut Features,
    spectra: bool,
    time: &mut FftTime,
) -> bool {
    while let Some(power) = s.next() {
        if spectra && !spectrum(out, power, time.frame, time.frame * time.hop) {
            return false;
        }
        time.frame += 1;
        if !print_features(out, features, Some(power)) {
            return false;
        }
    }
    true
}

fn print_gabor(
    out: &mut dyn Write,
    front: &mut Frontend,
    peaks: &mut LogPeaks,
    geometry: &mut Geometry,
    spectra: bool,
) -> bool {
    while let Some(f) = front.next() {
        if spectra && !spectrum(out, f.power, f.frame_index, f.sample_time) {
            return false;
        }
        let ok = peaks.feed(f.power, f.frame_index, &mut |t, b, v| {
            peak(out, t, b, v)
                && geometry.peak(t, b, v, &mut |k, fr, _: &[Point]| fingerprint(out, k, fr))
        });
        if !ok {
            return false;
        }
    }
    !front.failed()
}

/// `olaf_diagnostics_print_index`: writes JSON Lines for the PCM from
/// `read` to `out`. `profile` must start with 64 hexadecimal digits.
/// `preset` is `olaf`, `olaf-lite`, `gabor-pair`, `gabor-triplet` or
/// `robust`; frequencies are in Hz. With `spectra`, every frame is written
/// too. Returns false on invalid input, extraction failure or an output error.
#[expect(clippy::too_many_arguments, reason = "mirrors the C function")]
#[expect(clippy::too_many_lines, reason = "mirrors the C function")]
pub fn print_index(
    config: &Config,
    read: &mut Source<'_>,
    preset: &str,
    profile: &str,
    bands: i32,
    low: i32,
    high: i32,
    reference: i32,
    index_triplets: i32,
    spectra: bool,
    out: &mut dyn Write,
) -> bool {
    let Some(profile) = profile
        .get(..64)
        .filter(|p| p.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return false;
    };
    let gabor = preset != "olaf" && preset != "olaf-lite";
    if gabor && !["gabor-pair", "gabor-triplet", "robust"].contains(&preset) {
        return false;
    }
    let amplitude = !gabor && config.sqrt_magnitude;
    let (sr, hop) = (config.audio_sample_rate, config.audio_step_size);
    let (bands_f, low_f, high_f, ref_f) = (
        f64::from(bands),
        f64::from(low),
        f64::from(high),
        f64::from(reference),
    );
    let mut steps = Vec::new();
    let mut pipeline = if gabor {
        // C checks sr > 0 && hop > 0 first; Frontend::new refuses those too.
        let Some(front) = Frontend::new(sr, hop, bands_f, low_f, high_f, ref_f, false) else {
            return false;
        };
        if front.bin_count() > 512 {
            return false;
        }
        let Some(s) = band_steps(&front, f64::from(sr), bands_f, low_f, high_f, ref_f) else {
            return false;
        };
        steps = s;
        let strategy = match preset {
            "robust" => INVARIANT,
            "gabor-pair" => PAIR,
            _ => TRIPLET,
        };
        let peaks = LogPeaks::new(
            front.bin_count(),
            config.filter_size_frequency,
            config.filter_size_time,
            config.min_event_point_magnitude,
        );
        let geometry = if strategy == INVARIANT {
            Geometry::invariant(bands, index_triplets)
        } else {
            Geometry::new(strategy, bands)
        };
        let (Some(peaks), Some(geometry)) = (peaks, geometry) else {
            return false;
        };
        Pipeline::Gabor(front, peaks, geometry)
    } else {
        let Some(s) = (if sr > 0 {
            usize::try_from(hop)
                .ok()
                .and_then(|h| Spectral::new(h, amplitude))
        } else {
            None
        }) else {
            return false;
        };
        let mut features = Box::new(Features::new(config, false));
        features.keep_peaks();
        Pipeline::Fft(s, features)
    };
    let mut head = format!("{{\"type\":\"axis\",\"preset\":\"{preset}\",\"profile\":\"{profile}\",\"sample_rate\":{sr},\"hop\":{hop},\"bands_per_octave\":");
    let (axis, latency, block): (Vec<f64>, i64, i64) = match &pipeline {
        Pipeline::Gabor(f, ..) => {
            let _ = write!(head, "{}", g(bands_f, 9));
            (
                f.frequencies().to_vec(),
                f.latency_samples(),
                f.block_samples(),
            )
        }
        Pipeline::Fft(..) => {
            head.push('0');
            (
                (0..512u32)
                    .map(|i| f64::from(i) * f64::from(sr) / 1024.0)
                    .collect(),
                i64::from(hop),
                i64::from(hop),
            )
        }
    };
    let _ = write!(
        head,
        ",\"unit\":\"{}\",\"latency_samples\":{latency},\"block_samples\":{block},\"hz\":[",
        if amplitude { "amplitude" } else { "power" }
    );
    for (i, hz) in axis.iter().enumerate() {
        let _ = write!(head, "{}{}", if i == 0 { "" } else { "," }, g(*hz, 17));
    }
    if gabor {
        head.push_str("],\"native_step_samples\":[");
        for (i, s) in steps.iter().enumerate() {
            let _ = write!(head, "{}{s}", if i == 0 { "" } else { "," });
        }
    }
    head.push_str("]}\n");
    if out.write_all(head.as_bytes()).is_err() {
        return false;
    }
    let mut sample_count: u64 = 0;
    let mut fft_time = FftTime {
        frame: 0,
        hop: i64::from(hop),
    };
    let mut samples = [0.0f32; 1024];
    loop {
        let n = read(&mut samples);
        let Some(count) = usize::try_from(n).ok().filter(|&n| n <= 1024) else {
            return false;
        };
        let fed = match &mut pipeline {
            Pipeline::Gabor(f, ..) => f.feed(&samples[..count]),
            Pipeline::Fft(s, _) => s.feed(&samples[..count]),
        };
        if !fed {
            return false;
        }
        sample_count += count as u64;
        let done = count < 1024;
        let printed = match &mut pipeline {
            Pipeline::Gabor(front, peaks, geometry) => {
                (!done || front.flush()) && print_gabor(out, front, peaks, geometry, spectra)
            }
            Pipeline::Fft(s, features) => {
                if done {
                    s.flush();
                }
                print_fft(out, s, features, spectra, &mut fft_time)
            }
        };
        if !printed {
            return false;
        }
        if done {
            break;
        }
    }
    let ok = match &mut pipeline {
        Pipeline::Gabor(_, peaks, geometry) => {
            peaks.flush(&mut |t, b, v| {
                peak(out, t, b, v)
                    && geometry.peak(t, b, v, &mut |k, fr, _: &[Point]| fingerprint(out, k, fr))
            }) && geometry.flush(&mut |k, fr, _: &[Point]| fingerprint(out, k, fr))
        }
        Pipeline::Fft(_, features) => print_features(out, features, None),
    };
    ok && writeln!(out, "{{\"type\":\"end\",\"samples\":{sample_count}}}").is_ok()
        && out.flush().is_ok()
}

/// `olaf_diagnostics_print`: [`print_index`] with five invariant
/// combinations per anchor.
#[expect(clippy::too_many_arguments, reason = "mirrors the C function")]
pub fn print(
    config: &Config,
    read: &mut Source<'_>,
    preset: &str,
    profile: &str,
    bands: i32,
    low: i32,
    high: i32,
    reference: i32,
    spectra: bool,
    out: &mut dyn Write,
) -> bool {
    print_index(
        config, read, preset, profile, bands, low, high, reference, 5, spectra, out,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_band_on_the_lower_bound_is_kept() {
        crate::test_util::time_limited(|| {
            // Bounds are inclusive: start exactly on a band centre.
            let wide = Frontend::new(16000, 128, 12.0, 100.0, 4000.0, 440.0, false).unwrap();
            let low = wide.frequencies()[3];
            let front = Frontend::new(16000, 128, 12.0, low, 4000.0, 440.0, false).unwrap();
            assert_eq!(front.frequencies()[0].to_bits(), low.to_bits());
            let steps = band_steps(&front, 16000.0, 12.0, low, 4000.0, 440.0).unwrap();
            assert_eq!(steps.len(), front.bin_count());
        });
    }

    #[test]
    fn a_band_on_the_upper_bound_is_kept() {
        crate::test_util::time_limited(|| {
            let wide = Frontend::new(16000, 128, 12.0, 100.0, 4000.0, 440.0, false).unwrap();
            let high = wide.frequencies()[20];
            let front = Frontend::new(16000, 128, 12.0, 100.0, high, 440.0, false).unwrap();
            assert_eq!(
                front.frequencies().last().unwrap().to_bits(),
                high.to_bits()
            );
            let steps = band_steps(&front, 16000.0, 12.0, 100.0, high, 440.0).unwrap();
            assert_eq!(steps.len(), front.bin_count());
        });
    }

    #[test]
    fn gabor_spectra_hold_at_most_512_bins() {
        crate::test_util::time_limited(|| {
            let config = Config::default_desktop();
            let profile = "0".repeat(64);
            // 96 bands per octave from 195 Hz to 7.9 kHz are 512 bins, from
            // 194 Hz 513.
            let run = |low: i32| {
                let mut out = Vec::new();
                let mut silence = |_: &mut [f32]| 0;
                print_index(
                    &config,
                    &mut silence,
                    "gabor-triplet",
                    &profile,
                    96,
                    low,
                    7900,
                    440,
                    0,
                    false,
                    &mut out,
                )
            };
            assert!(run(195));
            assert!(!run(194));
        });
    }

    #[test]
    fn gabor_spectra_are_power_even_with_sqrt_magnitude() {
        crate::test_util::time_limited(|| {
            let mut config = Config::default_desktop();
            config.sqrt_magnitude = true;
            let profile = "0".repeat(64);
            for (preset, unit) in [("olaf", "amplitude"), ("gabor-triplet", "power")] {
                let mut out = Vec::new();
                let mut silence = |_: &mut [f32]| 0;
                assert!(print_index(
                    &config,
                    &mut silence,
                    preset,
                    &profile,
                    24,
                    100,
                    4000,
                    440,
                    0,
                    false,
                    &mut out,
                ));
                let text = String::from_utf8(out).unwrap();
                assert!(text.contains(&format!("\"unit\":\"{unit}\"")), "{text}");
            }
        });
    }

    /// Records every write, failing the one numbered `fail`.
    struct Writes {
        seen: Vec<String>,
        fail: usize,
    }

    impl Write for Writes {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.seen.push(String::from_utf8_lossy(buf).into_owned());
            if self.seen.len() == self.fail {
                Err(std::io::Error::other("full"))
            } else {
                Ok(buf.len())
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn run_failing_at(fail: usize, preset: &str) -> (bool, Vec<String>) {
        let mut left = 4000;
        let mut tone = |buf: &mut [f32]| {
            let n = buf.len().min(left);
            for (i, v) in buf[..n].iter_mut().enumerate() {
                *v = f32::from(u8::from((i * 7) % 37 < 18)) - 0.5;
            }
            left -= n;
            i32::try_from(n).unwrap()
        };
        let mut out = Writes {
            seen: Vec::new(),
            fail,
        };
        let (config, profile) = (Config::default_desktop(), "0".repeat(64));
        let ok = print_index(
            &config, &mut tone, preset, &profile, 48, 100, 4000, 440, 0, false, &mut out,
        );
        (ok, out.seen)
    }

    #[test]
    fn a_failed_write_at_the_end_fails_the_run() {
        crate::test_util::time_limited(|| {
            for preset in ["olaf", "gabor-triplet"] {
                let (ok, seen) = run_failing_at(0, preset);
                assert!(ok, "{preset}");
                // The last write before the end line comes from flushing the
                // pipeline once the input ran out.
                let end = seen.iter().position(|w| w.contains("\"end\"")).unwrap();
                assert!(!run_failing_at(end, preset).0, "{preset}");
            }
        });
    }
}
