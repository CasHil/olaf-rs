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

//! Runs extraction and one of the store, query, delete or print actions on a
//! recording (`olaf_runner.c`, `olaf_stream_processor.c`).

use crate::cast::{to_f64, ToF32};
use crate::cfmt::fx;
use crate::config::Config;
use crate::features::{Features, Status, Totals};
use crate::fp_extractor::{hash, Fingerprint};
use crate::index::{Index, Store};
use crate::matcher::{print_result, Matcher};
use crate::meta::{identifier_id, Metadata};
use crate::reader::Reader;
use crate::spectral::Spectral;
use crate::writers;

/// An index the runner can open, write and close: the LMDB index
/// (`olaf_db.c` with `olaf_fp_db_writer.c`) or the in-memory index
/// (`olaf_db_mem.c` with `olaf_fp_db_writer_mem.c`).
pub trait Backend: Index + Store + Sized {
    /// Buffers the fingerprints of one recording.
    type Writer;

    /// Opens the index (`olaf_db_new`).
    fn open(folder: &str, readonly: bool) -> Self;
    /// A writer for recording `id` (`olaf_fp_db_writer_new`).
    fn writer(&mut self, id: u32) -> Self::Writer;
    /// Adds a batch to be stored or deleted.
    fn append(&mut self, writer: &mut Self::Writer, fingerprints: &[Fingerprint], store: bool);
    /// Writes what the writer holds (`olaf_fp_db_writer_destroy`).
    fn finish(&mut self, writer: Self::Writer, store: bool);
    /// Removes the metadata of recording `id`.
    fn delete_meta_data(&mut self, id: u32);
    /// Commits and closes the index.
    fn destroy(self);
    /// Discards uncommitted changes and closes the index. Dropping does
    /// that for both indexes (LMDB aborts an open transaction on drop).
    fn abort(self) {}
}

#[cfg(feature = "lmdb")]
impl Backend for crate::db::Db {
    type Writer = writers::DbWriter;

    fn open(folder: &str, readonly: bool) -> Self {
        crate::db::Db::new(folder, readonly)
    }
    fn writer(&mut self, id: u32) -> Self::Writer {
        writers::DbWriter::new(id)
    }
    fn append(&mut self, writer: &mut Self::Writer, fingerprints: &[Fingerprint], store: bool) {
        writer.append(self, fingerprints, store);
    }
    fn finish(&mut self, writer: Self::Writer, store: bool) {
        writer.finish(self, store);
    }
    fn delete_meta_data(&mut self, id: u32) {
        crate::db::Db::delete_meta_data(self, id);
    }
    fn destroy(self) {
        crate::db::Db::destroy(self);
    }
}

/// The in-memory index of `olaf_mem`, on the compiled-in reference. Stored
/// recordings are printed to standard output as a reference header.
impl Backend for crate::mem::MemDb<'static> {
    type Writer = crate::mem::MemWriter;

    fn open(_folder: &str, _readonly: bool) -> Self {
        crate::mem::MemDb::new(crate::mem::reference())
    }
    fn writer(&mut self, _id: u32) -> Self::Writer {
        crate::mem::MemWriter::with_capacity(100_000)
    }
    fn append(&mut self, writer: &mut Self::Writer, fingerprints: &[Fingerprint], store: bool) {
        if store {
            writer.store(fingerprints);
        }
    }
    fn finish(&mut self, writer: Self::Writer, _store: bool) {
        writer.finish(&mut |b: &[u8]| crate::out::write_bytes(b));
    }
    fn delete_meta_data(&mut self, _id: u32) {}
    fn destroy(self) {}
}

impl Store for crate::mem::MemDb<'_> {
    fn store(&mut self, _keys: &[u64], _values: &[u64]) {}

    fn store_meta_data(&mut self, id: u32, meta: &Metadata) {
        crate::mem::write_meta_data(&mut |b: &[u8]| crate::out::write_bytes(b), id, meta);
    }
}

/// What the runner does with the fingerprints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Query,
    Store,
    Delete,
    Print,
    /// Writes fingerprints and metadata to cache files.
    Cache,
}

/// Shared state for a sequence of recordings: settings, mode and index.
pub struct Runner<D: Backend> {
    pub config: Config,
    pub mode: Mode,
    pub db: Option<D>,
}

impl<D: Backend> Runner<D> {
    /// Opens the index (read-only for queries, none for printing). Returns
    /// `None` for invalid settings.
    #[must_use]
    pub fn new(mode: Mode, config: Config) -> Option<Runner<D>> {
        if !config.check() {
            return None;
        }
        let db = match mode {
            Mode::Print | Mode::Cache => {
                if config.verbose {
                    crate::ceprintln!("No DB needed in PRINT or CACHE mode");
                }
                None
            }
            _ => {
                let readonly = mode == Mode::Query;
                if config.verbose {
                    crate::ceprintln!(
                        "Open DB at in readonly mode {} folder '{}'",
                        i32::from(readonly),
                        config.db_folder
                    );
                }
                Some(D::open(&config.db_folder, readonly))
            }
        };
        Some(Runner { config, mode, db })
    }

    /// Commits and closes the index.
    pub fn destroy(self) {
        if let Some(db) = self.db {
            db.destroy();
        }
    }

    /// Discards uncommitted changes and closes the index.
    pub fn abort(self) {
        if let Some(db) = self.db {
            db.abort();
        }
    }
}

/// Summary of one processed recording.
#[derive(Clone, Copy, Debug, Default)]
pub struct Summary {
    pub audio_duration: f64,
    pub cpu_time: f64,
    pub fingerprints: usize,
}

#[cfg(unix)]
pub(crate) fn cpu_clock() -> f64 {
    // Process CPU time, as C's clock() measures it.
    clock(libc::CLOCK_PROCESS_CPUTIME_ID)
}

#[cfg(unix)]
fn thread_cpu_clock() -> f64 {
    clock(libc::CLOCK_THREAD_CPUTIME_ID)
}

#[cfg(unix)]
fn clock(id: libc::clockid_t) -> f64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is a valid out pointer.
    unsafe { libc::clock_gettime(id, &raw mut ts) };
    let whole = |n| to_f64(usize::try_from(n).unwrap_or(0));
    whole(ts.tv_sec) + whole(ts.tv_nsec / 1000) / 1e6
}

/// C's clock() on Windows: time since the process started, in ms.
#[cfg(windows)]
pub(crate) fn cpu_clock() -> f64 {
    extern "C" {
        fn clock() -> core::ffi::c_long;
    }
    // SAFETY: clock takes no arguments.
    f64::from(unsafe { clock() }) / 1000.0
}

#[cfg(windows)]
fn thread_cpu_clock() -> f64 {
    cpu_clock()
}

struct Extraction<'a> {
    config: &'a Config,
    reader: Reader,
    frontend: Spectral,
    features: Features,
    samples: Vec<f32>,
    shows_progress: bool,
    input_ended: bool,
}

impl<'a> Extraction<'a> {
    fn new(config: &'a Config, reader: Reader, query: bool) -> std::io::Result<Extraction<'a>> {
        let hop = hop(config)?;
        Ok(Extraction {
            config,
            reader,
            frontend: Spectral::new(hop, config.sqrt_magnitude)
                .ok_or_else(|| std::io::Error::from_raw_os_error(libc::ENOMEM))?,
            features: Features::new(config, query),
            samples: vec![0.0; hop],
            shows_progress: false,
            input_ended: false,
        })
    }

    fn run(&mut self, mut sink: impl FnMut(&[Fingerprint])) -> Option<Totals> {
        loop {
            match self.features.next() {
                Status::NeedInput => {
                    self.show_progress();
                    self.supply_frame();
                }
                Status::Ready if self.features.fingerprints().is_empty() => {}
                Status::Ready => sink(self.features.fingerprints()),
                Status::Eof => return Some(*self.features.totals()),
                Status::Error => return None,
            }
        }
    }

    fn supply_frame(&mut self) {
        loop {
            if let Some(power) = self.frontend.next() {
                return self.features.push(power);
            }
            if self.input_ended {
                return self.features.close();
            }
            let n = self.reader.read_samples(&mut self.samples);
            self.input_ended = n < self.samples.len();
            if self.reader.failed() || !self.frontend.feed(&self.samples[..n]) {
                return self.features.fail();
            }
            if self.input_ended {
                self.frontend.flush();
            }
        }
    }

    fn show_progress(&self) {
        let totals = self.features.totals();
        if self.shows_progress && totals.frames != 0 && totals.frames.is_multiple_of(100) {
            crate::ceprintln!(
                "Time: {}s  fps: {} ",
                fx(self.audio_duration(), 3),
                totals.fingerprints
            );
        }
    }

    fn audio_duration(&self) -> f64 {
        seconds(
            self.reader.total_samples_read(),
            self.config.audio_sample_rate,
        )
    }
}

fn hop(config: &Config) -> std::io::Result<usize> {
    usize::try_from(config.audio_step_size)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
}

fn report_overflows(totals: &Totals) {
    if totals.peak_overflows != 0 || totals.fingerprint_overflows != 0 {
        crate::ceprintln!(
            "FFT capacity reached: {} dropped peaks, {} fingerprint overflows",
            totals.peak_overflows,
            totals.fingerprint_overflows
        );
    }
}

fn report_summary(mode: Mode, fingerprints: usize, audio_duration: f64, cpu_time: f64) {
    let ratio = audio_duration / cpu_time;
    let verb = match mode {
        Mode::Store => "Stored",
        Mode::Query => "Matched",
        Mode::Delete => "Deleted",
        Mode::Print => "Printed",
        Mode::Cache => "Cached",
    };
    let per_second = to_f64(fingerprints) / audio_duration;
    crate::ceprintln!(
        "{} {} fp's from {}s ({} fp/s) in {}s ({} times realtime)",
        verb,
        fingerprints,
        fx(audio_duration, 1),
        fx(per_second, 0),
        fx(cpu_time, 3),
        fx(ratio, 0)
    );
}

/// Processes one recording read from `raw_path` (standard input for `None`)
/// and identified by `orig_path`. Returns `Ok(Err(()))` when reading failed.
///
/// # Errors
///
/// When the audio cannot be opened.
pub fn process<D: Backend>(
    runner: &mut Runner<D>,
    raw_path: Option<&str>,
    orig_path: &[u8],
) -> Result<Result<Summary, ()>, std::io::Error> {
    let reader = Reader::new(hop(&runner.config)?, raw_path)?;
    Ok(run(runner, reader, orig_path, RunOptions::default()).ok_or(()))
}

/// Fingerprints as `(hash, anchor hop)` and the duration in seconds.
pub type Fingerprinted = (Vec<(u64, u32)>, f64);

/// The fingerprints `store` makes of a raw audio file, as `(hash, anchor
/// hop)`, and the file's duration in seconds. `None` when extraction fails.
///
/// # Errors
///
/// When the file cannot be opened.
pub fn fingerprint_file(
    config: &Config,
    raw_path: &str,
) -> Result<Option<Fingerprinted>, std::io::Error> {
    let reader = Reader::new(hop(config)?, Some(raw_path))?;
    fingerprint_reader(config, reader)
}

fn fingerprint_reader(
    config: &Config,
    reader: Reader,
) -> Result<Option<Fingerprinted>, std::io::Error> {
    let mut extraction = Extraction::new(config, reader, false)?;
    let mut out = Vec::new();
    let finished = extraction.run(|fps| {
        #[expect(clippy::cast_sign_loss, reason = "anchor hops are not negative")]
        out.extend(fps.iter().map(|f| (hash(f), f.time_index1 as u32)));
    });
    Ok(finished.map(|_| (out, extraction.audio_duration())))
}

/// [`fingerprint_file`] for samples in memory: the same frames, peaks and
/// fingerprints. `None` when extraction fails.
#[must_use]
pub fn fingerprint_samples(config: &Config, samples: &[f32]) -> Option<Fingerprinted> {
    let hop = hop(config).ok()?;
    let mut rest: std::collections::VecDeque<f32> = samples.iter().copied().collect();
    let reader = Reader::from_pcm(
        hop,
        Box::new(move |out: &mut [f32]| {
            let n = out.len().min(rest.len());
            for (o, s) in out.iter_mut().zip(rest.drain(..n)) {
                *o = s;
            }
            // At most one hop, and hops came from an i32. A larger count would
            // make the reader fail.
            i32::try_from(n).unwrap_or(i32::MAX)
        }),
    );
    fingerprint_reader(config, reader).ok().flatten()
}

/// Duration of `samples` at `rate` samples per second.
fn seconds(samples: usize, rate: i32) -> f64 {
    to_f64(samples) / f64::from(rate)
}

/// The metadata row of a processed recording.
fn recording(audio_duration: f64, fingerprints: usize, path: &[u8]) -> Metadata {
    Metadata::new(
        audio_duration.to_f32(),
        i64::try_from(fingerprints).unwrap_or(i64::MAX),
        path,
    )
}

/// Where [`run`] reports and writes.
#[derive(Default)]
pub struct RunOptions<'a> {
    /// Printed to standard output before every block of query results.
    pub header: Option<&'a [u8]>,
    /// Leave out the summary line on standard error.
    pub suppress_summary: bool,
    /// Receives query results; `None` prints them as `olaf_c` does.
    pub on_result: Option<&'a mut dyn FnMut(&crate::matcher::Match<'_>)>,
    /// Cache mode: the fingerprint file and the metadata file.
    pub cache: Option<(&'a mut dyn std::io::Write, &'a mut dyn std::io::Write)>,
}

/// The fingerprint header of print and cache mode.
fn write_header<W: std::io::Write>(mode: Mode, cache: Option<&mut W>) {
    match (mode, cache) {
        (Mode::Print, _) => writers::write_header(),
        (Mode::Cache, Some(fps)) => {
            let _ = writers::write_header_to(fps);
        }
        _ => {}
    }
}

/// Processes one recording from `reader`, identified by `orig_path`, the
/// way `olaf_stream_processor_run` does with the options the stream
/// processor's setters give. `None` when reading or extracting failed; the
/// caller then aborts the index.
pub fn run<D: Backend>(
    runner: &mut Runner<D>,
    reader: Reader,
    orig_path: &[u8],
    opts: RunOptions<'_>,
) -> Option<Summary> {
    let config = runner.config.clone();
    let mode = runner.mode;
    let id = identifier_id(orig_path);
    let mut extraction = Extraction::new(&config, reader, mode == Mode::Query).ok()?;
    extraction.shows_progress = orig_path == b"stdin";
    let mut on_result = opts.on_result;
    let mut matcher = (mode == Mode::Query).then(|| {
        Matcher::new(&config, |m: &crate::matcher::Match<'_>| {
            match on_result.as_mut() {
                Some(f) => f(m),
                None => print_result(m),
            }
        })
    });
    if let Some(m) = matcher.as_mut() {
        m.set_header(opts.header);
    }
    // Like C's fprintf, a failed cache write is not an error here: callers
    // see it when they flush or close the files.
    let mut cache = opts.cache;
    let mut db_writer = match (mode, runner.db.as_mut()) {
        (Mode::Store | Mode::Delete, Some(db)) => Some(db.writer(id)),
        _ => None,
    };
    write_header(mode, cache.as_mut().map(|(fps, _)| fps));

    let start = cpu_clock();
    let totals = extraction.run(|fingerprints| {
        let db = runner.db.as_mut();
        match mode {
            Mode::Query => {
                if let (Some(m), Some(db)) = (matcher.as_mut(), db) {
                    m.match_fingerprints(db, fingerprints);
                }
            }
            Mode::Store | Mode::Delete => {
                if let (Some(w), Some(db)) = (db_writer.as_mut(), db) {
                    db.append(w, fingerprints, mode == Mode::Store);
                }
            }
            Mode::Print => writers::write_fingerprints(fingerprints),
            Mode::Cache => {
                if let Some((fps, _)) = cache.as_mut() {
                    let _ = writers::write_fingerprints_to(*fps, fingerprints);
                }
            }
        }
    })?;
    report_overflows(&totals);
    let audio_duration = extraction.audio_duration();
    let meta = recording(audio_duration, totals.fingerprints, orig_path);
    match mode {
        Mode::Query => {
            if let (Some(m), Some(db)) = (matcher.as_mut(), runner.db.as_mut()) {
                m.print_header();
                m.print_results(db);
            }
        }
        Mode::Store | Mode::Delete => {
            let store = mode == Mode::Store;
            let db = runner.db.as_mut()?;
            if let Some(w) = db_writer.take() {
                db.finish(w, store);
            }
            if store {
                db.store_meta_data(id, &meta);
            } else {
                db.delete_meta_data(id);
            }
        }
        Mode::Print => {}
        Mode::Cache => {
            if let Some((_, meta_file)) = cache.as_mut() {
                let _ = writers::write_meta_to(*meta_file, &meta);
            }
        }
    }
    drop(matcher);
    let cpu_time = cpu_clock() - start;
    if !opts.suppress_summary {
        report_summary(mode, totals.fingerprints, audio_duration, cpu_time);
    }
    drop(extraction);
    Some(Summary {
        audio_duration,
        cpu_time,
        fingerprints: totals.fingerprints,
    })
}

/// Fingerprints of one recording, extracted for storing but not yet written.
pub struct Extracted {
    id: u32,
    keys: Vec<u64>,
    values: Vec<u64>,
    meta: Metadata,
    audio_duration: f64,
    fingerprints: usize,
    extract_cpu_time: f64,
}

/// The index-free half of [`process`] in store mode: reads and fingerprints
/// one recording, collecting the postings in memory. Safe to run on any
/// thread. Same results as [`process`] for the same input.
///
/// # Errors
///
/// When the file cannot be opened.
pub fn extract_for_store(
    config: &Config,
    raw_path: &str,
    orig_path: &[u8],
) -> Result<Result<Extracted, ()>, std::io::Error> {
    let id = identifier_id(orig_path);
    let reader = Reader::new(hop(config)?, Some(raw_path))?;
    let mut extraction = Extraction::new(config, reader, false)?;
    let (mut keys, mut values) = (Vec::new(), Vec::new());

    let start = thread_cpu_clock();
    let Some(totals) = extraction.run(|fingerprints| {
        writers::postings(id, fingerprints, &mut keys, &mut values);
    }) else {
        return Ok(Err(()));
    };
    report_overflows(&totals);
    let audio_duration = extraction.audio_duration();
    let extract_cpu_time = thread_cpu_clock() - start;
    Ok(Ok(Extracted {
        id,
        keys,
        values,
        meta: recording(audio_duration, totals.fingerprints, orig_path),
        audio_duration,
        fingerprints: totals.fingerprints,
        extract_cpu_time,
    }))
}

impl Extracted {
    /// Writes the postings and metadata to the index and prints the summary
    /// line, as [`process`] does at the end of a recording. The reported CPU
    /// time is the extracting thread's plus the time spent writing.
    ///
    /// # Panics
    ///
    /// When `runner` has no index.
    pub fn store<D: Backend>(self, runner: &mut Runner<D>) {
        let write_start = thread_cpu_clock();
        let db = runner.db.as_mut().expect("store mode opens the index"); // INFALLIBLE: Runner::new
        db.store(&self.keys, &self.values);
        db.store_meta_data(self.id, &self.meta);
        let cpu_time = self.extract_cpu_time + (thread_cpu_clock() - write_start);
        report_summary(
            Mode::Store,
            self.fingerprints,
            self.audio_duration,
            cpu_time,
        );
    }
}

#[cfg(all(test, feature = "lmdb"))]
#[path = "processor_tests.rs"]
mod tests;
