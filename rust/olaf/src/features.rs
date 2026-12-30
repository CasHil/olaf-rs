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

//! Pull-based streaming feature extraction (`olaf_features.c`): spectra in,
//! fingerprint batches out.

use crate::config::Config;
#[cfg(not(lean_engine))]
pub(crate) use crate::ep_extractor::EpExtractor as Extractor;
use crate::ep_extractor::{EventPoint, BINS};
use crate::fp_extractor::{Fingerprint, FpExtractor};
#[cfg(lean_engine)]
pub(crate) use crate::lean_peaks::LeanExtractor as Extractor;
use alloc::vec::Vec;

/// Result of one pull.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// A batch is ready (it may hold no fingerprints).
    Ready,
    /// Supply the next frame, or close the input.
    NeedInput,
    /// All input was consumed.
    Eof,
    /// The input failed.
    Error,
}

/// Per-recording totals.
#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub frames: usize,
    pub peaks: usize,
    pub fingerprints: usize,
    pub peak_overflows: usize,
    pub fingerprint_overflows: usize,
}

/// Feature stream for one recording.
pub struct Features {
    ep: Extractor,
    fp: FpExtractor,
    threshold: usize,
    totals: Totals,
    status: Status,
    /// A spectrum is waiting in the peak extractor's input buffer.
    pending: bool,
    closed: bool,
    failed: bool,
    /// The new peaks of the last `Ready` batch, when kept (see
    /// [`Self::keep_peaks`]).
    peaks: Option<Vec<EventPoint>>,
}

impl Features {
    /// A stream for these settings. Queries keep four triplets per anchor.
    #[must_use]
    pub fn new(c: &Config, query: bool) -> Features {
        Features {
            ep: Extractor::new(c),
            fp: FpExtractor::new(c, if query { 4 } else { 2 }),
            threshold: usize::try_from(c.event_point_threshold).unwrap_or(usize::MAX),
            totals: Totals::default(),
            status: Status::NeedInput,
            pending: false,
            closed: false,
            failed: false,
            peaks: None,
        }
    }

    /// Supplies the next power spectrum.
    pub fn push(&mut self, power: &[f32; BINS]) {
        *self.spectrum_mut() = *power;
    }

    pub(crate) fn spectrum_mut(&mut self) -> &mut [f32; BINS] {
        self.pending = true;
        self.ep.spectrum_mut()
    }

    /// Marks the end of the input.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// Reports an input error.
    pub fn fail(&mut self) {
        self.failed = true;
    }

    /// Jumps the frame counter, for tests of very long streams.
    #[cfg(test)]
    pub(crate) fn skip_to_frame(&mut self, frame: usize) {
        self.totals.frames = frame;
    }

    /// Keeps the new peaks of every `Ready` batch for [`Self::peaks`]
    /// (`Olaf_Feature_Batch.peaks`), as the browser module shows them.
    pub fn keep_peaks(&mut self) {
        self.peaks.get_or_insert_with(Vec::new);
    }

    /// The peaks found in the frame of the last `Ready` batch, as they were
    /// before fingerprints were combined. Empty unless [`Self::keep_peaks`]
    /// was called.
    #[must_use]
    pub fn peaks(&self) -> &[EventPoint] {
        self.peaks.as_deref().unwrap_or(&[])
    }

    /// The most recent spectrum (`olaf_features_magnitudes`).
    #[must_use]
    pub fn magnitudes(&self) -> &[f32; BINS] {
        self.ep.magnitudes()
    }

    /// Current totals.
    #[must_use]
    pub fn totals(&self) -> &Totals {
        &self.totals
    }

    fn frame(&self) -> i32 {
        i32::try_from(self.totals.frames).unwrap_or(i32::MAX)
    }

    fn combine(&mut self, frame: i32) {
        self.fp.extract(&mut self.ep.event_points, frame);
        self.totals.fingerprints = self.fp.total_fp_extracted;
        self.totals.fingerprint_overflows = self.fp.overflows;
    }

    /// Pulls until fingerprints, new peaks or a reader status are available.
    /// The fingerprints of a `Ready` batch are in [`Self::fingerprints`].
    #[expect(
        clippy::should_implement_trait,
        reason = "returns a status every call, not an Option"
    )]
    pub fn next(&mut self) -> Status {
        self.fp.fingerprints.clear();
        if let Some(peaks) = &mut self.peaks {
            peaks.clear();
        }
        if self.status == Status::Eof || self.status == Status::Error {
            return self.status;
        }
        if self.failed {
            self.status = Status::Error;
            return self.status;
        }
        while core::mem::take(&mut self.pending) {
            let frame = self.frame();
            if frame == i32::MAX {
                self.status = Status::Error;
                return self.status;
            }
            self.totals.frames += 1;
            let previous = self.ep.event_points.len();
            self.ep.extract(frame);
            let count = self.ep.event_points.len();
            let peaks = count - previous;
            if let Some(kept) = &mut self.peaks {
                kept.extend_from_slice(&self.ep.event_points[previous..count]);
            }
            self.totals.peaks += peaks;
            self.totals.peak_overflows = self.ep.overflows;
            if count > self.threshold {
                self.combine(frame);
                return Status::Ready;
            }
            if peaks != 0 {
                return Status::Ready;
            }
        }
        if !self.closed {
            return Status::NeedInput;
        }
        self.status = Status::Eof;
        if self.ep.event_points.is_empty() {
            return Status::Eof;
        }
        // One last combination at the next input tick.
        self.combine(self.frame());
        if self.fp.fingerprints.is_empty() {
            Status::Eof
        } else {
            Status::Ready
        }
    }

    /// Fingerprints of the last `Ready` batch.
    #[must_use]
    pub fn fingerprints(&self) -> &[Fingerprint] {
        &self.fp.fingerprints
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn features() -> Features {
        Features::new(&Config::default_desktop(), false)
    }

    fn silence() -> [f32; BINS] {
        [0.0; BINS]
    }

    #[test]
    fn waits_for_input_until_closed() {
        let mut f = features();
        assert_eq!(f.next(), Status::NeedInput);
        f.push(&silence());
        assert_eq!(f.next(), Status::NeedInput);
        assert_eq!(f.totals().frames, 1);
        assert_eq!(f.totals().peaks, 0);
        assert!(f.fingerprints().is_empty());
    }

    #[test]
    fn closing_without_peaks_ends_the_stream_and_stays_ended() {
        let mut f = features();
        f.push(&silence());
        f.close();
        assert_eq!(f.next(), Status::Eof);
        assert_eq!(f.next(), Status::Eof);
        assert_eq!(f.totals().fingerprints, 0);
    }

    #[test]
    fn a_failed_input_is_an_error_and_stays_one() {
        let mut f = features();
        f.push(&silence());
        f.fail();
        assert_eq!(f.next(), Status::Error);
        f.close();
        assert_eq!(f.next(), Status::Error);
        assert_eq!(
            f.totals().frames,
            0,
            "no frame is processed after a failure"
        );
    }

    #[test]
    fn the_frame_counter_stops_at_i32_max() {
        let mut f = features();
        f.skip_to_frame(i32::MAX as usize);
        f.push(&silence());
        assert_eq!(f.next(), Status::Error);
        assert_eq!(f.next(), Status::Error);
    }

    #[test]
    fn peaks_are_kept_only_on_request() {
        let mut f = features();
        assert!(f.peaks().is_empty());
        f.keep_peaks();
        assert!(f.peaks().is_empty());
        f.push(&silence());
        f.next();
        assert!(f.peaks().is_empty());
    }

    #[test]
    fn a_spectrum_with_peaks_yields_a_batch_and_totals() {
        let mut f = features();
        f.keep_peaks();
        let mut ready = 0;
        let mut kept = 0;
        for frame in 0..200u8 {
            let mut p = silence();
            p[40 + (usize::from(frame) * 7) % 300] = 1000.0 + f32::from(frame);
            p[100 + (usize::from(frame) * 3) % 200] = 500.0;
            f.push(&p);
            if f.next() == Status::Ready {
                ready += 1;
            }
            kept += f.peaks().len();
        }
        f.close();
        while f.next() == Status::Ready {
            ready += 1;
        }
        assert_eq!(f.totals().frames, 200);
        assert!(ready > 0);
        assert!(f.totals().peaks > 0, "{:?}", f.totals());
        assert_eq!(kept, f.totals().peaks, "kept peaks match the totals");
        assert_eq!(f.next(), Status::Eof);
    }
}
