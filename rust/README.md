# Olaf in Rust

`rust/olaf` is a Rust port of Olaf's C core and of the standalone C command line
tool `olaf_c` (`src/olaf.c`, built as `bin/olaf_core` by `make compile_core`).
The Rust binary is `olaf_rs`. It takes the same commands and arguments, prints
the same bytes, returns the same exit codes and reads and writes the same LMDB
index files. `olaf_mem` is the same program built with the in-memory index
(`make mem`, `bin/olaf_mem`). Without its default features the crate is
`no_std`, for microcontrollers. The rest of upstream Olaf (the Zig desktop
CLI in `rust/cli`, the Gabor presets, ESP32 firmware, WASM, the Python
wrapper's library, Docker and `olaf.com`) is ported too; [PARITY.md](PARITY.md)
lists each part and how it is checked.

```
cd rust/olaf && cargo build --release
target/release/olaf_rs store audio.raw audio.mp3
target/release/olaf_rs query excerpt.raw excerpt.mp3
```

The one addition to the C interface is parallelism. `store`, `query` and
`print` process several recordings at once, on all cores by default.
`--threads N`, right after the command, sets the number of workers, and
`--threads 1` behaves exactly like `olaf_c`. The main thread writes each
recording's output and index entries in argument order. So stdout, stderr,
the index and the error handling are the same as a sequential run. Only the
reported CPU times differ.

For a few percent more, `rust/olaf/build_tuned.sh --avx2 --pgo` builds a
binary tuned for CPUs with AVX2, using profile-guided optimization. The
output is the same, but that binary won't start on older CPUs.

Like `olaf_c`, `olaf_rs` reads raw audio: 32-bit float, little endian, mono,
16 kHz. The index lives in `~/.olaf/db/`.

## In-memory index and `no_std`

Upstream's ESP32 sketches and browser demo match against one reference
recording compiled into the program as `src/olaf_fp_ref_mem.h`. `olaf_mem`
uses the embedded settings and prints such a header on `store`. `build.rs`
reads the header and compiles the same fingerprints into the Rust build, so
the workflow is upstream's, with `OLAF_FP_REF_MEM` pointing at the new header:

```
target/release/olaf_mem store audio.raw 1051039 > reference.h
OLAF_FP_REF_MEM=$PWD/reference.h cargo build --release --bin olaf_mem
target/release/olaf_mem query excerpt.raw excerpt
```

`cargo build --no-default-features` builds the core without the standard
library (it needs `alloc`): the FFT front end, the feature extractor, the
matcher and the in-memory index (`mem.rs`). It builds for
`thumbv7em-none-eabihf` and `riscv32imc-unknown-none-elf`. Messages the C code
prints to `stderr` go to a function set with `olaf::diag::set_sink`. Two
details keep it byte-identical to the desktop build:

- Without a platform `cosf`, the 1024-point FFT takes its twiddle factors
  from `pffft_tables.rs`, glibc's values (`libm`'s are one ulp off for a few).
  A test checks the tables against the platform.
- PFFFT's 4-lane arithmetic is kept on every target. Upstream's ESP32 build
  runs PFFFT's scalar path instead, whose rounding differs slightly from the
  desktop's; the Rust build gives the desktop's results everywhere, so a
  reference made on a desktop matches the same way on the device.

The ESP32 firmware (the matcher and the Wi-Fi microphone sketches, for the
ESP32 and the ESP32-C3) is in `rust/esp32/`; see its README.

## `libolaf.so` for the Python wrapper

Upstream's `make lib` builds the C core as `bin/libolaf.so`, and the Python
wrapper in `targets/python-wrapper` compiles a CFFI extension against the C
headers and links that library. `rust/olaf-ffi` builds a `libolaf.so` from the
Rust port with the same 63 functions and the same structures, so the wrapper
runs on it unchanged:

```
cd rust/olaf-ffi && cargo build --release
cp target/release/libolaf.so ../../bin/libolaf.so
cd ../../targets/python-wrapper && uv sync --locked && uv run python ../../support/test/python_wrapper_smoke.py
```

See `rust/olaf-ffi/README.md`.

## What was ported

| C | Rust |
|---|---|
| `olaf.c` command dispatch | `main.rs` |
| `olaf_config.c` | `config.rs` |
| `olaf_reader_stream.c` | `reader.rs` |
| `olaf_spectral_frontend.c` (the default `GABOR=true` path) | `spectral.rs` |
| `vendored/pffft` (SSE) | `pffft.rs`, SSE intrinsics on x86_64 with a portable fallback (also byte-identical) |
| `olaf_max_filter_perceptual_van_herk.c` | `max_filter.rs` |
| `olaf_ep_extractor.c` | `ep_extractor.rs` |
| `olaf_fp_extractor.c` | `fp_extractor.rs` |
| `olaf_fp_matcher.c` | `matcher.rs` |
| `vendored/c-algorithms` hash table | `hash_table.rs` |
| `olaf_fp_db_writer.c`, `_cache.c`, `olaf_fp_file_writer.c` | `writers.rs` |
| `olaf_stream_processor.c`, `olaf_runner.c` | `processor.rs` |
| `olaf_db.c` | `db.rs` |
| `olaf_db_id.c`, `olaf_resource_meta_data.h` | `meta.rs` |
| `olaf_db.h` (the interface both indexes implement) | `index.rs` |
| `olaf_db_mem.c`, `olaf_fp_db_writer_mem.c`, `olaf_db_mem_pack.h`, `olaf_fp_ref_mem.h` | `mem.rs`, `build.rs` |
| `olaf.c` built with `-Dmem` | `bin/olaf_mem.rs` |

About 9.5k lines of C (everything `make compile_core` builds except LMDB)
became 4.5k lines of Rust.

**LMDB stays C.** `build.rs` compiles the vendored `mdb.c` and `midl.c` with
the `cc` crate and `db.rs` calls it through a small FFI layer. Keeping the real
LMDB is what keeps index files compatible in both directions: `olaf_rs` can
query an index built by `olaf_c` and the other way round. It is the only C
left.

### Why the output is byte-identical

Olaf's fingerprints come from comparing spectral peaks, and the CLI prints
magnitudes with two to six decimals. A different FFT changes the last bits
of those magnitudes. That flips a peak now and then and changes printed values.
So the port does not swap in a Rust FFT crate. `pffft.rs` reproduces PFFFT
operation by operation, including its 4-lane SSE layout, so every float comes
out the same. The same goes for the hash table (its iteration order decides
the order of query results), for the stable sort that glibc's `qsort` uses on
these sizes, and for glibc's `printf` rounding and `inf`/`-nan` spelling.

## How it was checked

1. **rust-anything app replay.** The C binary was recorded with
   [rust-anything](https://github.com/erkamyaman/rust-anything) 6.1.0
   (`app record`). That gave 63 cases: the 26 command examples from the README
   and 37 more in `rust/app-inputs.jsonl`. They cover every command, argument
   errors, missing and empty files, odd-length audio, unicode and very long
   paths, stdin streaming, deleting, `store_cached` and running without `HOME`.
   The recorded stdout, stderr and exit codes are in `rust/app-cases/`. The Rust
   build passes all 63:

   ```
   rust-anything app replay . --build "sh rust/olaf_session.sh rust/olaf/target/release/olaf_rs"
   ```

   `rust/olaf_session.sh` runs each case in a temporary `HOME`. It decodes the
   short clips in `rust/fixtures/` with ffmpeg first (see
   `rust/fixtures/ATTRIBUTION.md`).

2. **Full-length tracks.** `rust/bench/bench.sh` runs `print`, `store`,
   `query` and `stats` on 12 minutes of audio with both binaries and stops if
   any output differs.

3. **Edge cases.** `rust/bench/edge_check.sh` generates 24 awkward inputs
   (silence, negative zero, noise, huge, overflowing, tiny and denormal
   levels, NaN and ±Inf samples, very short files, odd lengths) and compares
   `print`, `store`, `query` and `stats` between both binaries.

4. **Cross-compatibility.** An index built by one binary was queried by the
   other, with the same results.

5. **In-memory index and `no_std`.** `rust/bench/mem_check.sh` builds C's
   `olaf_mem` and the Rust one and compares 514 cases: every command and
   argument error, standard input, `print`/`store`/`query`/`delete` on the
   corpus and the edge-case audio, and, for four corpus tracks, the generated
   reference header and queries of every track against it (both programs
   rebuilt with that header). `rust/nostd-check` runs the `no_std` build of
   the crate on the host and must print the same fingerprints and matches.

6. **ESP32.** `rust/bench/esp32_check.sh` compares the ESP32 sketch's audio
   path, compiled from C for the host, with the Rust listener: 160 cases,
   identical. `rust/bench/esp32_qemu_check.sh` runs the firmware
   of one chip (`CHIP=esp32` or `CHIP=esp32c3`) in Espressif's QEMU, and both
   chips give the host's output byte for byte.

7. **The Python wrapper.** `rust/bench/python_check.sh` builds the wrapper's
   CFFI extension once and runs `rust/bench/python_cases.py` with the C
   `libolaf.so` and with the Rust one: the wrapper's store, query and the
   three extraction commands on the corpus, then every one of the 63
   functions directly, including invalid settings, verbose output, the
   feature stream's edge cases, the index's profile, range, visit, statistics,
   import and abort calls, interim results with a header, and the exit when
   the index folder is missing. stdout (about 470 lines), stderr (about 510),
   the exit status and every record of the three indexes written (12,851) are
   identical.

## Benchmark

```
rust/bench/fetch_corpus.sh   # librosa/data examples, decoded with ffmpeg
rust/bench/bench.sh 20       # needs hyperfine
```

Results from one run are in `rust/bench/results/summary.md`, with the raw
hyperfine JSON next to it. `rust/bench/results-tuned/` has the same run for
the AVX2 + PGO build (`OLAF_RS=... OLAF_RS_LABEL=... rust/bench/bench.sh`).

The full benchmark, `rust/bench/full/full_bench.sh <upstream olaf>`, times
every program against its upstream counterpart (the engine, the index growing
to four hours of audio, the desktop CLI, the Gabor presets and the browser
module) and draws the results as figures with a short write-up:
[`rust/bench/results-full/report`](bench/results-full/report/README.md).

[EXPERIMENTS.md](EXPERIMENTS.md) lists every speed and embedded experiment,
including the ones that did not work, and what each one measured.

## Guardrails

The `Rust port` workflow (`.github/workflows/rust.yml`) runs on every pull
request that touches `rust/`, on the Rust version pinned in
`rust/olaf/rust-toolchain.toml`:

- `rustfmt --check` on every Rust file the change touches (older files get
  formatted when they are next edited) and `cargo clippy -- -D warnings`.
  Every `unsafe` block needs a `// SAFETY:` comment (`[lints]` in `Cargo.toml`).
- `rust/ci/clippy_ratchet.py`: `clippy::pedantic` findings and blocks nested more
  than four deep (`rust/ci/clippy.toml`) per file and lint may never
  go up, and when they go down the baseline must be lowered with `--update`. Fix
  a new finding instead of raising the baseline.
- `cargo test`, which includes `tests/golden.rs`: all 63 cases recorded from the
  C binary, byte for byte. Needs `ffmpeg`.
- `cargo deny check` (`deny.toml`): known vulnerabilities, licences, sources.
  Dependencies may use any permissive licence that combines with the AGPL
  (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode and similar), as
  upstream Olaf's own vendored code does. Copyleft licences need a check first.
- Once a week, not on pull requests: `cargo mutants --in-diff` on the lines
  changed since the last weekly run that passed
  (`.github/workflows/mutants.yml`). Every mutant on a changed line must make a
  test fail; the ones that don't go into one GitHub issue, which a green run
  closes. The mutants are split over 12 jobs, and mutants that earlier runs
  caught are skipped while the mutated file and the tests are unchanged
  (`rust/ci/mutants_cache.py`, kept in the Actions cache).

`rust/olaf-ffi` gets the same formatting, clippy and `cargo deny` checks,
and the Python wrapper comparison above (the `python-wrapper` job).

Changes to the workflow, `deny.toml`, the `[lints]` table or
`rust/ci/` lower the bar for everything else, so only Casper merges those.
