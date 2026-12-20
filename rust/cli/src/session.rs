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

//! Everything the CLI does with the core (`olaf_cli_session.zig`): one
//! runner per run, and the store, query, delete and cache operations built
//! on it, plus read-only database access.

use std::fs::File;
use std::io::{BufWriter, Read as _, Write as _};

use olaf::db::Db;
use olaf::gabor::{self, GaborConfig};
use olaf::geometry::{AlignmentResult, Lookup};
use olaf::meta::{identifier_id, Metadata};
use olaf::processor::{self, Mode, RunOptions, Runner};
use olaf::reader::Reader;

use crate::audio::Stream;
use crate::config::{self, Config};
use crate::error::{Error, Result};
use crate::log;
use crate::output::{self, Match, QueryFormat, QueryInfo, QueryStats};
use crate::sha256::Sha256;

/// Per-file statistics from the stream processor.
#[derive(Clone, Copy, Debug, Default)]
pub struct RunStats {
    pub audio_seconds: f64,
    pub cpu_seconds: f64,
    pub fingerprints: usize,
}

/// Numeric on-disk id of an identifier.
pub fn name_to_id(identifier: &str) -> u32 {
    identifier_id(identifier.as_bytes())
}

/// True when the LMDB data file exists (`dbExists`).
pub fn db_exists(db_folder: &str) -> bool {
    std::fs::metadata(format!("{db_folder}data.mdb")).is_ok()
}

/// The Gabor strategy of a preset; 0 for the FFT presets.
fn strategy(cfg: &Config) -> u32 {
    match cfg.preset.as_str() {
        "robust" => 4,
        "gabor-triplet" => 3,
        "gabor-pair" => 2,
        _ => 0,
    }
}

/// Versioned digest of the extraction settings (`extractionProfile`): an
/// index only accepts fingerprints made with the same ones.
pub fn extraction_profile(cfg: &Config) -> String {
    let g = strategy(cfg);
    let common = [
        1,
        g,
        cfg.target_sample_rate,
        cfg.audio_step_size,
        cfg.filter_size_time,
        cfg.filter_size_frequency,
        cfg.min_event_point_magnitude.to_bits(),
    ];
    let fft = [
        cfg.number_of_eps_per_fp,
        cfg.audio_block_size,
        cfg.min_frequency_bin,
        cfg.max_frequency_bin,
        cfg.max_event_points,
        cfg.event_point_threshold,
        cfg.max_event_point_usages,
        cfg.min_time_distance,
        cfg.max_time_distance,
        cfg.min_freq_distance,
        cfg.max_freq_distance,
        cfg.max_fingerprints,
        u32::from(cfg.sqrt_magnitude),
        u32::from(cfg.use_magnitude_info),
    ];
    let log = [
        cfg.bands_per_octave,
        cfg.minimum_frequency,
        cfg.maximum_frequency,
        cfg.reference_frequency,
    ];
    let mut hash = Sha256::default();
    for v in common {
        hash.update(&v.to_le_bytes());
    }
    for v in if g == 0 { &fft[..] } else { &log[..] } {
        hash.update(&v.to_le_bytes());
    }
    if g == 0 && cfg.number_of_eps_per_fp == 3 {
        hash.update(b"ranked-triplets-2-same-bin-power-fine-gap");
    }
    if g == 4 && cfg.robust_index_triplets != 5 {
        hash.update(&cfg.robust_index_triplets.to_le_bytes());
    }
    hash.hex()
}

/// The core's settings for a CLI config (`CoreConfig.init`), after the CLI
/// checks.
pub fn core_config(cfg: &Config) -> Result<olaf::config::Config> {
    config::validate(cfg)?;
    let i = |v: u32| v as i32;
    Ok(olaf::config::Config {
        db_folder: cfg.db_folder.clone(),
        audio_block_size: i(cfg.audio_block_size),
        audio_sample_rate: i(cfg.target_sample_rate),
        audio_step_size: i(cfg.audio_step_size),
        bytes_per_audio_sample: i(cfg.bytes_per_audio_sample),
        verbose: cfg.verbose,
        min_pair_frame_runs: cfg.min_pair_frame_runs as u8,
        max_event_points_per_block: 0,
        filter_size_time: i(cfg.filter_size_time),
        half_filter_size_time: i(cfg.filter_size_time / 2),
        filter_size_frequency: i(cfg.filter_size_frequency),
        half_filter_size_frequency: i(cfg.filter_size_frequency / 2),
        min_event_point_magnitude: cfg.min_event_point_magnitude,
        min_frequency_bin: i(cfg.min_frequency_bin),
        max_frequency_bin: i(cfg.max_frequency_bin),
        max_event_point_usages: i(cfg.max_event_point_usages),
        max_event_points: i(cfg.max_event_points),
        event_point_threshold: i(cfg.event_point_threshold),
        sqrt_magnitude: cfg.sqrt_magnitude,
        use_magnitude_info: cfg.use_magnitude_info,
        number_of_eps_per_fp: i(cfg.number_of_eps_per_fp),
        min_time_distance: i(cfg.min_time_distance),
        max_time_distance: i(cfg.max_time_distance),
        min_freq_distance: i(cfg.min_freq_distance),
        max_freq_distance: i(cfg.max_freq_distance),
        max_fingerprints: cfg.max_fingerprints as usize,
        max_results: cfg.max_results as usize,
        search_range: i(cfg.search_range),
        min_match_count: i(cfg.min_match_count),
        min_match_time_diff: cfg.min_match_time_diff,
        keep_matches_for: cfg.keep_matches_for,
        print_result_every: cfg.print_result_every,
        max_db_collisions: cfg.max_db_collisions as usize,
        ext: olaf::config::Extensions::default(),
    })
}

/// Options for one run (`RunOptions`).
#[derive(Default)]
pub struct Options<'a> {
    /// Cache mode: the fingerprint and metadata files.
    pub cache_files: Option<(&'a mut dyn std::io::Write, &'a mut dyn std::io::Write)>,
    /// Receives every result the matcher reports.
    pub on_result: Option<&'a mut dyn FnMut(&Match)>,
    /// A live stream (CSV queries of standard input): Gabor reports matches
    /// as they come instead of once at the end.
    pub live: bool,
    /// Printed before every block of results.
    pub header: Option<&'a [u8]>,
    pub suppress_summary: bool,
}

/// Settings for a sequence of runs (`Session`).
pub struct Session {
    pub profile: String,
    pub core: olaf::config::Config,
    /// The Gabor settings, for the Gabor presets.
    pub gabor: Option<GaborConfig>,
}

/// The Gabor settings of a CLI config (`Session.init`).
fn gabor_config(cfg: &Config) -> GaborConfig {
    let i = |v: u32| v as i32;
    GaborConfig {
        strategy: strategy(cfg) as i32,
        bands: i(cfg.bands_per_octave),
        index_triplets: i(cfg.robust_index_triplets),
        query_triplets: i(cfg.robust_query_triplets),
        low: i(cfg.minimum_frequency),
        high: i(cfg.maximum_frequency),
        reference: i(cfg.reference_frequency),
        threshold: f64::from(cfg.min_score),
        candidates: cfg.diagnostic_candidates,
        lookup: match cfg.robust_lookup.as_str() {
            "bounded" => Lookup::Bounded,
            "adaptive" => Lookup::Adaptive,
            "ratio_window" => Lookup::RatioWindow,
            "exact_geometry" => Lookup::ExactGeometry,
            "anchor_window" => Lookup::AnchorWindow,
            _ => Lookup::Broad,
        },
    }
}

/// A Gabor alignment as a row (`aligned`): times in seconds, from hops of
/// `step` seconds.
fn aligned(r: &AlignmentResult, path: &[u8], step: f64) -> Match {
    let q0 = step * f64::from(r.query_start);
    let q1 = step * f64::from(r.query_stop);
    Match {
        match_count: r.count as i32,
        query_start: q0 as f32,
        query_stop: q1 as f32,
        path: path.to_vec(),
        match_identifier: r.id,
        reference_start: (r.offset * step + r.time_factor * q0) as f32,
        reference_stop: (r.offset * step + r.time_factor * q1) as f32,
        extended: Some(output::Alignment {
            score: r.score,
            time_factor: r.time_factor,
            pitch_factor: r.pitch_factor,
            reference_offset: r.offset * step,
            coverage: r.coverage,
            ambiguous: r.ambiguous,
            alternative_reference_offset: r.alternative_offset * step,
            alternative_score: r.alternative_score,
        }),
    }
}

impl Session {
    pub fn new(cfg: &Config) -> Result<Session> {
        let gabor = (strategy(cfg) != 0).then(|| gabor_config(cfg));
        let mut core = core_config(cfg)?;
        if gabor.is_none() && cfg.diagnostic_candidates {
            core.min_match_count = 1;
        }
        Ok(Session {
            profile: extraction_profile(cfg),
            core,
            gabor,
        })
    }

    fn check_profile(&self, db: &mut Db) -> Result<()> {
        if db.profile(&self.profile, false) {
            Ok(())
        } else {
            Err(Error::ExtractionProfileMismatch)
        }
    }

    /// Processes one decoded input in `mode`. The database (if any) is
    /// committed on success and aborted on failure.
    pub fn run(
        &mut self,
        mode: Mode,
        stream: &mut Stream,
        identifier: &str,
        opts: Options<'_>,
    ) -> Result<RunStats> {
        let Options {
            mut cache_files,
            on_result,
            live,
            header,
            suppress_summary,
        } = opts;
        let mut runner: Runner<Db> =
            Runner::new(mode, self.core.clone()).ok_or(Error::InvalidConfigValue)?;
        if let Some(db) = runner.db.as_mut() {
            if let Err(e) = self.check_profile(db) {
                runner.destroy();
                return Err(e);
            }
        }
        if let Some((_, meta)) = cache_files.as_mut() {
            if writeln!(meta, "profile={}", self.profile).is_err() {
                return Err(Error::CacheWriteFailed);
            }
        }
        if let Some(g) = self.gabor {
            return self.run_gabor(
                &g,
                runner,
                mode,
                stream,
                identifier,
                cache_files,
                on_result,
                live,
            );
        }
        let reader = Reader::from_pcm(self.core.audio_step_size as usize, stream.pcm());
        let mut forward =
            on_result.map(|cb| move |m: &olaf::matcher::Match<'_>| cb(&Match::from_core(m)));
        let options = RunOptions {
            header,
            suppress_summary,
            on_result: forward
                .as_mut()
                .map(|f| f as &mut dyn FnMut(&olaf::matcher::Match<'_>)),
            cache: cache_files.map(|(fp, meta)| {
                (
                    fp as &mut dyn std::io::Write,
                    meta as &mut dyn std::io::Write,
                )
            }),
        };
        match processor::run(&mut runner, reader, identifier.as_bytes(), options) {
            Some(summary) => {
                runner.destroy();
                Ok(RunStats {
                    audio_seconds: summary.audio_duration,
                    cpu_seconds: summary.cpu_time,
                    fingerprints: summary.fingerprints,
                })
            }
            None => {
                runner.abort();
                Err(Error::FftProcessingFailed)
            }
        }
    }

    /// The Gabor branch of [`Session::run`] (`olaf_gabor_run`).
    #[expect(
        clippy::too_many_arguments,
        reason = "the parts of run's options it needs"
    )]
    fn run_gabor(
        &self,
        g: &GaborConfig,
        mut runner: Runner<Db>,
        mode: Mode,
        stream: &mut Stream,
        identifier: &str,
        cache_files: Option<(&mut dyn std::io::Write, &mut dyn std::io::Write)>,
        on_result: Option<&mut dyn FnMut(&Match)>,
        live: bool,
    ) -> Result<RunStats> {
        let mut read = stream.pcm();
        let mut report = on_result.map(|cb| {
            move |r: &AlignmentResult, path: &[u8], step: f64| cb(&aligned(r, path, step))
        });
        let report = report.as_mut().map(|f| f as &mut gabor::Report<'_>);
        let settings = match (cache_files, runner.db.as_mut()) {
            (Some((fp, meta)), _) => gabor::Settings::Cache(fp, meta),
            (None, Some(db)) => gabor::Settings::Index(
                match mode {
                    Mode::Store => gabor::Mode::Store,
                    Mode::Delete => gabor::Mode::Delete,
                    _ => gabor::Mode::Query,
                },
                db,
            ),
            (None, None) => {
                runner.destroy();
                return Err(Error::GaborProcessingFailed);
            }
        };
        let path = if live { None } else { Some("") };
        match gabor::run(
            g, &self.core, &mut *read, path, identifier, settings, report,
        ) {
            Some(stats) => {
                runner.destroy();
                Ok(RunStats {
                    audio_seconds: stats.duration,
                    cpu_seconds: stats.cpu,
                    fingerprints: stats.fingerprints,
                })
            }
            None => {
                runner.abort();
                Err(Error::GaborProcessingFailed)
            }
        }
    }

    /// Creates the database when there is none yet (`ensureDb`).
    fn ensure_db(&self) -> Result<()> {
        if db_exists(&self.core.db_folder) {
            return Ok(());
        }
        let mut db = Db::new(&self.core.db_folder, false);
        let checked = self.check_profile(&mut db);
        db.destroy();
        checked
    }
}

/// Removes files when dropped.
struct Scratch(Vec<String>);

impl Drop for Scratch {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

type CacheWriters = (BufWriter<File>, BufWriter<File>);

fn open_cache_files(fingerprints: &str, meta: &str) -> Result<CacheWriters> {
    let fp = File::create(fingerprints).map_err(|_| Error::CacheFileOpenFailed)?;
    let meta = File::create(meta).map_err(|_| Error::CacheFileOpenFailed)?;
    Ok((BufWriter::new(fp), BufWriter::new(meta)))
}

fn close_cache_files(files: CacheWriters) -> Result<()> {
    let (fp, meta) = files;
    let a = fp.into_inner().is_ok();
    let b = meta.into_inner().is_ok();
    if a && b {
        Ok(())
    } else {
        Err(Error::CacheWriteFailed)
    }
}

fn run_cache(
    session: &mut Session,
    stream: &mut Stream,
    identifier: &str,
    fp_path: &str,
    meta_path: &str,
) -> Result<RunStats> {
    let mut files = open_cache_files(fp_path, meta_path)?;
    let stats = session.run(
        Mode::Cache,
        stream,
        identifier,
        Options {
            cache_files: Some((&mut files.0, &mut files.1)),
            suppress_summary: true,
            ..Options::default()
        },
    );
    let closed = close_cache_files(files);
    let stats = stats?;
    closed?;
    Ok(stats)
}

/// Stores one input in three phases, so `store --threads N` extracts in
/// parallel: extract into a scratch cache without the database, then open a
/// writer, check its profile and import the cache with the metadata.
/// Returns the internal id. Prints nothing.
pub fn store(stream: &mut Stream, identifier: &str, cfg: &Config) -> Result<(u32, RunStats)> {
    let mut session = Session::new(cfg)?;
    let internal_id = name_to_id(identifier);
    let scratch = crate::threading::create_temp_path(".fp")?;
    let tdb = format!("{scratch}.tdb");
    let meta = format!("{scratch}.meta");
    let _cleanup = Scratch(vec![tdb.clone(), meta.clone()]);
    let stats = run_cache(&mut session, stream, identifier, &tdb, &meta)?;
    import_cache(
        &session,
        &tdb,
        identifier,
        stats.audio_seconds as f32,
        stats.fingerprints as i64,
    )?;
    Ok((internal_id, stats))
}

fn import_cache(
    session: &Session,
    path: &str,
    identifier: &str,
    duration: f32,
    fingerprints: i64,
) -> Result<()> {
    if fingerprints < 0 {
        return Err(Error::MalformedCacheFile);
    }
    let mut db = Db::new(&session.core.db_folder, false);
    if let Err(e) = session.check_profile(&mut db) {
        db.abort();
        return Err(e);
    }
    let id = name_to_id(identifier);
    if !db.import(path, id, fingerprints as u64) {
        db.abort();
        return Err(Error::MalformedCacheFile);
    }
    db.store_meta_data(
        id,
        &Metadata::new(duration, fingerprints, identifier.as_bytes()),
    );
    db.destroy();
    Ok(())
}

/// Live queries (raw standard input) print results every few seconds and
/// forget old matches, unless the config says otherwise.
fn apply_live_defaults(core: &mut olaf::config::Config) {
    if core.print_result_every == 0.0 {
        core.print_result_every = 3.0;
    }
    if core.keep_matches_for == 0.0 {
        core.keep_matches_for = 10.0;
    }
}

/// Queries one input, printing CSV rows as they come or one JSON object.
pub fn query(
    info: &QueryInfo<'_>,
    stream: &mut Stream,
    identifier: &str,
    cfg: &Config,
    exclude: u32,
    format: QueryFormat,
    live: bool,
) -> Result<()> {
    let mut session = Session::new(cfg)?;
    session.ensure_db()?;
    match format {
        QueryFormat::Csv => {
            if live {
                apply_live_defaults(&mut session.core);
            }
            let mut printed = false;
            let gabor = session.gabor.is_some();
            let mut on_result = |m: &Match| {
                // Gabor only reports matches; the FFT matcher's "no results"
                // row has no identifier.
                if exclude != 0 && (gabor || m.match_count > 0) && m.match_identifier == exclude {
                    return;
                }
                output::write_match_row(info, m);
                printed = true;
            };
            session.run(
                Mode::Query,
                stream,
                identifier,
                Options {
                    on_result: Some(&mut on_result),
                    live,
                    header: Some(output::QUERY_CSV_HEADER.as_bytes()),
                    ..Options::default()
                },
            )?;
            if !printed {
                output::write_match_row(info, &Match::none());
            }
            Ok(())
        }
        QueryFormat::Json => {
            let (matches, stats) = collect(&mut session, stream, identifier, exclude)?;
            output::write_query_json(
                info,
                &QueryStats {
                    fingerprints: stats.fingerprints,
                    audio_seconds: stats.audio_seconds,
                    cpu_seconds: stats.cpu_seconds,
                },
                &matches,
            )
        }
    }
}

fn collect(
    session: &mut Session,
    stream: &mut Stream,
    identifier: &str,
    exclude: u32,
) -> Result<(Vec<Match>, RunStats)> {
    let mut list = Vec::new();
    let gabor = session.gabor.is_some();
    let mut on_result = |m: &Match| {
        if exclude != 0 && (gabor || m.match_count > 0) && m.match_identifier == exclude {
            return;
        }
        if m.match_count != 0 {
            list.push(m.clone());
        }
    };
    let stats = session.run(
        Mode::Query,
        stream,
        identifier,
        Options {
            on_result: Some(&mut on_result),
            suppress_summary: true,
            ..Options::default()
        },
    )?;
    Ok((list, stats))
}

/// Queries and returns the matches with the run's statistics (has, REST, TUI).
pub fn query_collect(
    stream: &mut Stream,
    identifier: &str,
    cfg: &Config,
    exclude: u32,
) -> Result<(Vec<Match>, RunStats)> {
    let mut session = Session::new(cfg)?;
    session.ensure_db()?;
    collect(&mut session, stream, identifier, exclude)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteResult {
    Deleted(usize),
    NotIndexed,
    NoDatabase,
}

/// Whether `identifier` can be deleted, checked before the core runs.
pub fn delete_status(identifier: &str, cfg: &Config) -> Result<DeleteResult> {
    let Some(mut db) = ReadDb::open(cfg)? else {
        return Ok(DeleteResult::NoDatabase);
    };
    let stored = db.is_stored(identifier);
    db.close();
    Ok(if stored {
        DeleteResult::Deleted(0)
    } else {
        DeleteResult::NotIndexed
    })
}

pub fn delete(stream: &mut Stream, identifier: &str, cfg: &Config) -> Result<DeleteResult> {
    let status = delete_status(identifier, cfg)?;
    if status != DeleteResult::Deleted(0) {
        return Ok(status);
    }
    let mut session = Session::new(cfg)?;
    let stats = session.run(
        Mode::Delete,
        stream,
        identifier,
        Options {
            suppress_summary: true,
            ..Options::default()
        },
    )?;
    Ok(DeleteResult::Deleted(stats.fingerprints))
}

fn cache_digest(path: &str) -> Result<String> {
    let mut file = File::open(path).map_err(|_| Error::CacheFileOpenFailed)?;
    let mut hash = Sha256::default();
    let mut buf = vec![0u8; 16384];
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(Error::CacheReadFailed),
        };
        hash.update(&buf[..n]);
    }
    Ok(hash.hex())
}

/// Extracts fingerprints into a cache file pair (`olaf cache`).
pub fn cache_to_files(
    stream: &mut Stream,
    identifier: &str,
    cfg: &Config,
    fp_path: &str,
    meta_path: &str,
) -> Result<()> {
    let mut session = Session::new(cfg)?;
    run_cache(&mut session, stream, identifier, fp_path, meta_path)?;
    let digest = cache_digest(fp_path)?;
    let mut meta = std::fs::OpenOptions::new()
        .append(true)
        .open(meta_path)
        .map_err(|_| Error::CacheFileOpenFailed)?;
    meta.write_all(format!("sha256={digest}\n").as_bytes())
        .map_err(|_| Error::CacheWriteFailed)
}

/// What a `.meta` file of `olaf cache` records.
#[derive(Clone, Debug)]
pub struct CacheMeta {
    pub digest: Option<String>,
    pub profile: Option<String>,
    pub identifier: String,
    pub duration: f32,
    pub fingerprints: i64,
}

/// Parses a `.meta` file; `None` when it has no `path=` entry.
pub fn read_cache_meta(meta_path: &str) -> Result<Option<CacheMeta>> {
    let content = std::fs::read(meta_path)?;
    if content.len() > 64 * 1024 {
        return Err(Error::StreamTooLong);
    }
    let content = String::from_utf8_lossy(&content).into_owned();
    let (mut digest, mut profile, mut path) = (None, None, None);
    let (mut duration, mut fingerprints) = (0f32, 0i64);
    for line in content.split(['\r', '\n']).filter(|l| !l.is_empty()) {
        let Some(eq) = line.find('=') else { continue };
        let key = &line[..eq];
        let value = line[eq + 1..].trim_matches(|c| c == ' ' || c == '\t');
        match key {
            "sha256" => {
                if value.len() != 64 || digest.is_some() {
                    return Err(Error::MalformedCacheFile);
                }
                digest = Some(value.to_owned());
            }
            "profile" => {
                if value.len() != 64 || profile.is_some() {
                    return Err(Error::MalformedCacheFile);
                }
                profile = Some(value.to_owned());
            }
            "path" => path = Some(value.to_owned()),
            "duration" => duration = value.parse().map_err(|_| Error::MalformedCacheFile)?,
            "fingerprints" => {
                fingerprints = value.parse().map_err(|_| Error::MalformedCacheFile)?
            }
            _ => {}
        }
    }
    let Some(identifier) = path.filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    Ok(Some(CacheMeta {
        digest,
        profile,
        identifier,
        duration,
        fingerprints,
    }))
}

pub struct CachedFile<'a> {
    pub cache_path: &'a str,
    pub meta: &'a CacheMeta,
}

/// Stores cache files written by `olaf cache`; one result per entry.
pub fn store_cached_files(entries: &[CachedFile<'_>], cfg: &Config) -> Result<Vec<Option<Error>>> {
    let session = Session::new(cfg)?;
    let mut results = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry.meta.profile.as_deref() != Some(session.profile.as_str()) {
            results.push(Some(Error::ExtractionProfileMismatch));
            continue;
        }
        if let Some(expected) = &entry.meta.digest {
            match cache_digest(entry.cache_path) {
                Err(e) => {
                    results.push(Some(e));
                    continue;
                }
                Ok(actual) if actual != *expected => {
                    results.push(Some(Error::CacheDigestMismatch));
                    continue;
                }
                Ok(_) => {}
            }
        }
        results.push(
            import_cache(
                &session,
                entry.cache_path,
                &entry.meta.identifier,
                entry.meta.duration,
                entry.meta.fingerprints,
            )
            .err(),
        );
    }
    Ok(results)
}

/// Metadata of a stored recording.
#[derive(Clone, Debug)]
pub struct ResourceMeta {
    pub duration: f32,
    pub path: Vec<u8>,
}

/// A read-only database handle; `open` gives `None` when there is no
/// database yet.
pub struct ReadDb {
    db: Db,
}

impl ReadDb {
    pub fn open(cfg: &Config) -> Result<Option<ReadDb>> {
        if !db_exists(&cfg.db_folder) {
            return Ok(None);
        }
        let session = Session::new(cfg)?;
        let mut db = Db::new(&session.core.db_folder, true);
        session.check_profile(&mut db)?;
        Ok(Some(ReadDb { db }))
    }

    pub fn close(self) {
        self.db.destroy();
    }

    pub fn is_stored(&mut self, identifier: &str) -> bool {
        self.db.has_meta_data(name_to_id(identifier))
    }

    pub fn meta(&mut self, id: u32) -> Option<ResourceMeta> {
        if !self.db.has_meta_data(id) {
            return None;
        }
        self.db.find_meta_data(id).map(|m| ResourceMeta {
            duration: m.duration,
            path: m.path,
        })
    }

    pub fn stats(&mut self) -> olaf::db::Stats {
        self.db.stats_struct()
    }

    /// Storage details, then every metadata row from the same snapshot.
    pub fn report(
        &mut self,
        mut record: impl FnMut(u32, &Metadata) -> Result<()>,
    ) -> Result<olaf::db::Storage> {
        let storage = self.db.storage().ok_or(Error::DatabaseStatsFailed)?;
        let mut failure = None;
        let complete = self.db.visit_metadata(|id, row| match record(id, row) {
            Ok(()) => true,
            Err(e) => {
                failure = Some(e);
                false
            }
        });
        if !complete {
            return Err(failure.unwrap_or(Error::DatabaseScanFailed));
        }
        Ok(storage)
    }
}

/// The Zig error `access()` reports.
#[cfg(unix)]
fn access_error(code: i32) -> Error {
    match code {
        libc::EPERM => Error::PermissionDenied,
        libc::EROFS => Error::ReadOnlyFileSystem,
        libc::ENOTDIR => Error::FileNotFound,
        _ => Error::from(&std::io::Error::from_raw_os_error(code)),
    }
}

#[cfg(unix)]
const R_OK: i32 = libc::R_OK;
#[cfg(unix)]
const W_OK: i32 = libc::W_OK;
#[cfg(windows)]
const R_OK: i32 = 4;
#[cfg(windows)]
const W_OK: i32 = 2;

/// Zig's `access` on Windows only asks whether the path exists.
#[cfg(windows)]
fn access(path: &str, _mode: i32) -> std::result::Result<(), Error> {
    std::fs::metadata(path)
        .map(|_| ())
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::FileNotFound,
            std::io::ErrorKind::PermissionDenied => Error::PermissionDenied,
            _ => Error::from(&e),
        })
}

#[cfg(unix)]
fn access(path: &str, mode: i32) -> std::result::Result<(), Error> {
    let c = std::ffi::CString::new(path).map_err(|_| Error::FileNotFound)?;
    // SAFETY: c is a valid NUL-terminated path.
    if unsafe { libc::access(c.as_ptr(), mode) } == 0 {
        Ok(())
    } else {
        Err(access_error(
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
        ))
    }
}

/// Checks the database before any worker starts, and creates it when
/// `create` is set and there is none (`prepareDb`): LMDB failures inside
/// the core end the process, so the common causes are reported here.
pub fn prepare_db(cfg: &Config, create: bool) -> Result<()> {
    let folder = &cfg.db_folder;
    if let Err(e) = access(folder, W_OK) {
        log::err(format_args!(
            "database folder '{folder}' is not writable ({e})"
        ));
        return Err(Error::DatabaseNotWritable);
    }
    for name in ["data.mdb", "lock.mdb"] {
        let path = crate::util::join(folder, name);
        match access(&path, R_OK | W_OK) {
            Ok(()) | Err(Error::FileNotFound) => {}
            Err(e) => {
                log::err(format_args!("database file '{path}' is not readable and writable ({e}); the bundled LMDB needs write access even to query"));
                return Err(Error::DatabaseNotWritable);
            }
        }
    }
    if !create {
        return Ok(());
    }
    Session::new(cfg)?.ensure_db()
}

/// For each identifier, whether it is already indexed.
pub fn stored_flags(cfg: &Config, identifiers: &[&str]) -> Result<Vec<bool>> {
    let mut flags = vec![false; identifiers.len()];
    if identifiers.is_empty() {
        return Ok(flags);
    }
    let Some(mut db) = ReadDb::open(cfg)? else {
        return Ok(flags);
    };
    for (id, flag) in identifiers.iter().zip(flags.iter_mut()) {
        *flag = db.is_stored(id);
    }
    db.close();
    Ok(flags)
}

/// Database totals; zeros when there is no database yet.
pub fn stats(cfg: &Config) -> Result<olaf::db::Stats> {
    let Some(mut db) = ReadDb::open(cfg)? else {
        return Ok(olaf::db::Stats::default());
    };
    let s = db.stats();
    db.close();
    Ok(s)
}

/// Metadata for `id`; `None` when unknown or there is no database.
pub fn lookup_meta(cfg: &Config, id: u32) -> Result<Option<ResourceMeta>> {
    let Some(mut db) = ReadDb::open(cfg)? else {
        return Ok(None);
    };
    let m = db.meta(id);
    db.close();
    Ok(m)
}
