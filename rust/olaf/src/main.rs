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

//! `olaf_rs`: the Rust port of the standalone raw-audio CLI `olaf_c`
//! (`src/olaf.c`). Arguments, output and exit codes match the C program.
//!
//! ```text
//! olaf_rs store [--threads N] audio.raw name [audio.raw name]...
//! olaf_rs query [--threads N] audio.raw name [audio.raw name]...   (or raw audio on stdin)
//! olaf_rs print audio.raw name | delete audio.raw name
//! olaf_rs stats | has name... | name_to_id name | store_cached cache.csv...
//! ```
//!
//! The one addition to the C interface: `store`, `query` and `print` process
//! several recordings in parallel, on all cores unless `--threads N` (right
//! after the command) says otherwise. Output and the index come out the same
//! as with one thread.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::sync::mpsc;

use olaf::cfmt::fx;
use olaf::config::Config;
use olaf::cprint;
use olaf::db::{identifier_id, Db};
use olaf::out;
use olaf::processor::{extract_for_store, process, Extracted, Mode, Runner};
use olaf::writers;

fn print_help(message: &str) -> ! {
    eprint!("{message}");
    eprintln!("\tolaf_c [query audio.raw audio.wav | print audio.raw audio.wav |store [raw_audio.raw audio.wav]... | stats | name_to_id file_name.mp3 | delete raw_audio.raw audio.wav ]");
    out::exit(-10)
}

fn perror(what: &str, error: &std::io::Error) {
    let text = error.to_string();
    // Rust appends " (os error N)"; perror prints only the message.
    let text = text.split(" (os error").next().unwrap_or(&text);
    eprintln!("{what}: {text}");
}

fn stats() -> ! {
    let config = Config::default_desktop();
    let mut db = Db::new(&config.db_folder, true);
    db.stats();
    db.destroy();
    out::exit(0)
}

fn has(args: &[OsString]) -> ! {
    let config = Config::default_desktop();
    let mut db = Db::new(&config.db_folder, true);
    cprint!("audio file path; internal identifier; duration (s); fingerprints (#)\n");
    for arg in &args[2..] {
        let path = arg.as_bytes();
        let id = identifier_id(path);
        out::write_bytes(path);
        if db.has_meta_data(id) {
            let row = db.find_meta_data(id).unwrap_or_default();
            cprint!(";{};{};{}\n", id, fx(row.duration, 3), row.fingerprints);
        } else {
            cprint!(";;;\n");
        }
    }
    db.destroy();
    out::exit(0)
}

fn store_cached(args: &[OsString]) -> ! {
    let config = Config::default_desktop();
    let mut db = Db::new(&config.db_folder, false);
    for arg in &args[2..] {
        writers::store_cached(&mut db, &config, &arg.to_string_lossy());
    }
    db.destroy();
    out::exit(0)
}

/// Removes a leading `--threads N` after `store`, `query` or `print` and
/// returns N. Defaults to
/// the number of available cores.
fn take_threads(args: &mut Vec<OsString>) -> usize {
    let parallel_command = matches!(
        args.get(1).map(|a| a.as_bytes()),
        Some(b"store" | b"query" | b"print")
    );
    if args.len() >= 4 && parallel_command && args[2].as_bytes() == b"--threads" {
        let n = args[3]
            .to_str()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0);
        let Some(n) = n else {
            eprintln!("Error: --threads needs a positive number");
            out::exit(-3);
        };
        args.drain(2..4);
        return n;
    }
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

/// The outcome of one recording, computed on a worker thread.
enum Outcome {
    /// The audio could not be opened.
    OpenFailed(std::io::Error),
    /// Reading the audio failed half way.
    ReadFailed,
    /// Store mode: postings to write on the main thread.
    Store(Extracted),
    /// Print and query mode: everything is in the captured output.
    Done,
}

type Job<'j> = (Option<&'j str>, &'j [u8]);

type Done = (usize, Outcome, out::Captured);

fn work_off<'j>(
    next: impl Fn() -> Option<(usize, &'j Job<'j>)>,
    work: impl Fn(&str, &[u8]) -> Outcome,
    tx: &mpsc::Sender<Done>,
) {
    while let Some((i, &(raw, orig))) = next() {
        let raw = raw.expect("parallel jobs read files, not stdin"); // INFALLIBLE: stdin is a single job
        let (outcome, output) = out::capture(|| work(raw, orig));
        if tx.send((i, outcome, output)).is_err() {
            break;
        }
    }
}

fn receive(
    rx: &mpsc::Receiver<Done>,
    pending: &mut BTreeMap<usize, (Outcome, out::Captured)>,
    i: usize,
) -> (Outcome, out::Captured) {
    loop {
        if let Some(done) = pending.remove(&i) {
            return done;
        }
        let (j, outcome, output) = rx.recv().expect("a worker owns every job"); // INFALLIBLE: workers send each job they take
        pending.insert(j, (outcome, output));
    }
}

fn without_warning(stderr: &str) -> String {
    stderr
        .lines()
        .filter(|l| !l.starts_with(RESULTS_FULL))
        .flat_map(|l| [l, "\n"])
        .collect()
}

/// Processes `jobs` on `threads` workers. The main thread writes each
/// recording's output (and, for `store`, its index entries) in argument
/// order, so stdout, stderr, the index and the error handling are the same
/// as one recording after the other. Only reported CPU times differ.
fn run_parallel(mut runner: Runner<Db>, jobs: &[Job<'_>], threads: usize) -> ! {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mode = runner.mode;
    let config = runner.config.clone();
    let shared = (mode == Mode::Query).then(|| {
        runner
            .db
            .as_ref()
            .expect("query mode opens the index")
            .share()
    }); // INFALLIBLE: Runner::new
    let next_job = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();

    let work = |raw: &str, orig: &[u8]| -> Outcome {
        if mode == Mode::Store {
            return match extract_for_store(&config, raw, orig) {
                Err(e) => Outcome::OpenFailed(e),
                Ok(Err(())) => Outcome::ReadFailed,
                Ok(Ok(extracted)) => Outcome::Store(extracted),
            };
        }
        let mut local = Runner {
            config: config.clone(),
            mode,
            db: shared.as_ref().map(olaf::db::SharedEnv::read_view),
        };
        match process(&mut local, Some(raw), orig) {
            Err(e) => Outcome::OpenFailed(e),
            Ok(Err(())) => Outcome::ReadFailed,
            Ok(Ok(_)) => Outcome::Done,
        }
    };

    let next = || {
        let i = next_job.fetch_add(1, Ordering::Relaxed);
        Some((i, jobs.get(i)?))
    };

    std::thread::scope(|scope| {
        for _ in 0..threads.min(jobs.len()) {
            let (tx, next, work) = (tx.clone(), &next, &work);
            scope.spawn(move || {
                work_off(next, work, &tx);
            });
        }
        drop(tx);

        let mut pending = BTreeMap::new();
        // The index handle warns about full results once per process.
        let mut warned = false;
        for i in 0..jobs.len() {
            let (outcome, mut output) = receive(&rx, &mut pending, i);
            let full = output.stderr.contains(RESULTS_FULL);
            if full && warned {
                output.stderr = without_warning(&output.stderr);
            }
            warned |= full;
            output.emit();
            match outcome {
                Outcome::OpenFailed(e) => {
                    perror("Olaf stream processor", &e);
                    runner.destroy();
                    out::exit(1);
                }
                Outcome::ReadFailed => {
                    eprintln!("Error reading FFT features");
                    runner.abort();
                    out::exit(1);
                }
                Outcome::Store(extracted) => extracted.store(&mut runner),
                Outcome::Done => {}
            }
        }
        runner.destroy();
        out::exit(0)
    })
}

const RESULTS_FULL: &str = "Warning: Results full,";

fn main() {
    let mut args: Vec<OsString> = std::env::args_os().collect();
    let threads = take_threads(&mut args);
    if args.len() < 2 {
        print_help("No filename given\n");
    }
    let mut config = Config::default_desktop();
    let command = args[1].as_bytes();
    let mode = match command {
        b"store" => Mode::Store,
        b"query" => Mode::Query,
        b"delete" => Mode::Delete,
        b"print" => Mode::Print,
        b"name_to_id" => {
            let name = args.get(2).map_or(&b""[..], |a| a.as_bytes());
            cprint!("{}\n", identifier_id(name));
            out::exit(0)
        }
        b"stats" => stats(),
        b"has" => has(&args),
        b"store_cached" => store_cached(&args),
        _ => {
            eprintln!("{} Unknown command: ", args[1].to_string_lossy());
            print_help("Unknown command\n");
        }
    };

    let from_stdin = mode == Mode::Query && args.len() == 2;
    if from_stdin {
        config.print_result_every = 3.0;
        config.keep_matches_for = 10.0;
    }
    let Some(mut runner) = Runner::<Db>::new(mode, config) else {
        perror(
            "Olaf runner",
            &std::io::Error::from_raw_os_error(libc::EINVAL),
        );
        out::exit(1)
    };

    let mut jobs: Vec<(Option<&str>, &[u8])> = Vec::new();
    let raw_paths: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if from_stdin {
        eprintln!("Start listening for incoming raw audio samples piped in over STDIN.");
        jobs.push((None, b"stdin"));
    } else {
        if args.len() % 2 == 1 {
            eprintln!("Error: You need to provide converted raw audio and the original file name, for example:\n\tolaf query audio.raw original_filename.mp3");
            runner.destroy();
            out::exit(-3);
        }
        let mut i = 2;
        while i + 1 < args.len() {
            jobs.push((Some(raw_paths[i].as_str()), args[i + 1].as_bytes()));
            i += 2;
        }
    }

    if mode != Mode::Delete && !from_stdin && threads > 1 && jobs.len() > 1 {
        run_parallel(runner, &jobs, threads);
    }
    for (raw, orig) in jobs {
        match process(&mut runner, raw, orig) {
            Err(e) => {
                perror("Olaf stream processor", &e);
                runner.destroy();
                out::exit(1);
            }
            Ok(Err(())) => {
                eprintln!("Error reading FFT features");
                runner.abort();
                out::exit(1);
            }
            Ok(Ok(_)) => {}
        }
    }
    runner.destroy();
    out::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_warning_drops_only_results_full_lines() {
        let stderr = format!("{RESULTS_FULL} expected less than 2500\nMatched 10 fp's\n");
        assert_eq!(without_warning(&stderr), "Matched 10 fp's\n");
    }
}
