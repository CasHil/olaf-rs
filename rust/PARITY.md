# Parity with upstream Olaf

This file tracks what upstream Olaf (`src/` and `targets/` in this repository,
v4.1.2) supports and how far the Rust port in `rust/` has come. The bar for
every item is the same as for the first port: same bytes out, same exit codes,
same files on disk, checked against the C or Zig build.

## Status

| Area | Upstream | Rust | Phase |
|---|---|---|---|
| FFT core: reader, spectral front end, max filter, event points, fingerprints, matcher | `src/*.c` | done | 0 |
| LMDB index, CSV cache, `olaf_c` CLI | `olaf_db.c`, `olaf.c` | done (LMDB stays C) | 0 |
| `no_std` + `alloc` core that builds for microcontrollers | n/a (C builds everywhere) | done | 1 |
| In-memory index, compiled-in reference headers, `olaf_mem` | `olaf_db_mem.c`, `olaf_fp_db_writer_mem.c`, `olaf_fp_ref_mem.h`, `make mem` | done | 1 |
| ESP32 and memory configurations | `olaf_config_esp_32`, `olaf_config_mem` | done | 1 |
| ESP32 firmware: INMP441 matcher with LED, UDP microphone streamer | `targets/ESP32/*` (Arduino) | done for ESP32 and ESP32-C3 (both matchers run in QEMU; Wi-Fi needs a board) | 2 |
| Browser module `olaf.wasm` (same exports, so the demos and `olaf_wasm_test.mjs` run unchanged) | `olaf_wasm.c`, `targets/wasm` | done (`rust/wasm`) | 3 |
| Gabor backend: constant-Q grid, log peaks, geometry, triplets, invariant triplets, affine matcher, diagnostics | `vendored/gbr`, `olaf_spectral_frontend.c` (Gabor path), `olaf_log_peaks.c`, `olaf_geometry.c`, `olaf_gabor.c`, `olaf_diagnostics.c` | done (`rust/olaf/src/gbr*`, `gabor*`, `log_peaks.rs`, `geometry.rs`) | 4 |
| Offline inspector WASM (same exports, so `analysis-worker.js` and `olaf_inspector_wasm_test.mjs` run unchanged) | `olaf_wasm_inspector.c`, `targets/wasm/inspector` | done (`rust/wasm-inspector`) | 4 |
| C ABI shared library for the Python wrapper | `make lib`, `olaf_fft.c`, `targets/python-wrapper` | done: `rust/olaf-ffi` (the wrapper runs unchanged; `rust/bench/python_check.sh`) | 5 |
| Desktop CLI `olaf`: store, query, print, delete, has, dedup, stats, cache, store_cached, clear, config, to_raw, to_wav, folders, lists, `--with-ids`, fragments, JSON/CSV/human output, JSON config with presets | `targets/cli` (Zig) | done in `rust/cli`, checked against cases recorded from upstream's build (`rust/cli-cases`, 77 sessions, all replayed), including `print` for every preset and store, query, has, delete, cache, dedup, stdin and threads with the Gabor presets (`gabor-pair`, `gabor-triplet`, `robust` and its lookups); the REST API with `robust` is in `rust/rest-cases` | 6 |
| Audio decoding for the desktop CLI | vendored FFmpeg n9.1 audio subset (LGPL) | done: the same FFmpeg source and flags, linked into the Rust binary like LMDB; Zig's own `sin`/`cos`/`exp`/`log` are reproduced so cache files match to the last digit | 6 |
| REST server, load balancer, REST client commands, browser UI (upload, results, live microphone) | `targets/cli/rest`, `targets/cli/ui` | done in `rust/cli/src/rest` and `rust/cli/src/ui` (the web pages are upstream's HTML, included as is); checked by replaying HTTP sessions recorded from upstream's build (`rust/rest-cases`, 12 sessions: API, rejections, several instances, clients, load balancer, failover, web page, https, the robust preset). `https://` endpoints and backends use rustls (ring) with the certificate authorities Zig's `std.crypto.Certificate.Bundle` reads (the same system files, keychains or Windows store); the https session runs behind a TLS proxy with a test CA in place of the system bundle | 7 |
| Terminal browser (run `olaf` without arguments) | `targets/cli/tui` | done in `rust/cli/src/tui`, with the parts of the zigzag library it uses (file picker, key decoding, start-up terminal probes, width tables, diff renderer); checked by replaying terminal sessions recorded from upstream's build in a pseudo-terminal (`rust/tui-cases`, 15 sessions: browsing, store and queries, errors, Ctrl keys, paste, scrolling, small windows, terminal probes). One difference: upstream crashes in folders with about a thousand entries; the port lists them | 7 |
| Docker image and compose file, Actually Portable Executable | `targets/docker`, `targets/ape` | done in `rust/docker` (same distroless layout; `rust/bench/docker_check.sh` compares the image with upstream's: settings, files and container output, on amd64 and arm64) and `rust/ape` (upstream's launcher with a native Rust build for each of its 9 systems and CPUs, Windows console support included; `rust/bench/ape_check.sh` and `ape_compare.sh` compare with upstream's olaf.com on Linux, macOS and Windows, plus upstream's OpenBSD checks). Upstream's cosmocc-built C library (`ape-core`) has no Rust counterpart, as Rust has no Cosmopolitan target | 8 |

## Final audit (0.1.0)

Upstream has not changed since `a2238e7`, the commit the port follows. Every
row above is done. Beyond the cases recorded per phase,
`rust/ci/upstream_tests.sh` (the `upstream-tests` CI job) runs upstream's
own Zig test suite with its functional tests pointed at the Rust `olaf`:
store, query, has, stats, cache, dedup, delete, paths, threads, errors, the
REST server and load balancer, the web UI and the live page, over the Panako
test dataset. 66 of the 68 tests pass; the other two skip, as they do for
upstream's build on Linux (the output snapshot was recorded on macOS). What
is left needs hardware: the ESP32, ESP32-C3 and Wi-Fi firmware on a real
board (`rust/esp32/README.md`).

## Phases

1. **Embedded-ready core.** Split the crate so the core is `no_std` with
   `alloc`. `std`, LMDB and printing move behind features. Port the memory
   index and the memory writer that prints a reference header. Add an
   `olaf_mem` binary. Check: `rust/bench/mem_check.sh`, byte-identical output
   against `make mem` for every command, including the generated header and
   queries against it; the `no_std` build run on the host
   (`rust/nostd-check`) gives the same output; the core builds for
   `thumbv7em-none-eabihf` and `riscv32imc-unknown-none-elf`.
2. **ESP32 firmware in Rust.** `esp-hal` firmware for the two sketches,
   for the original Xtensa ESP32 (espup toolchain) and the RISC-V
   ESP32-C3. Check: `rust/bench/esp32_check.sh` runs the sketch's audio path
   (C) and the Rust listener on the host for 160 cases, all identical;
   `rust/bench/esp32_qemu_check.sh` runs one chip's firmware (`CHIP=esp32` or
   `CHIP=esp32c3`) in Espressif's QEMU, and both chips give the same serial
   output as the host. QEMU has no Wi-Fi, so that
   needs a real board.
   See `rust/esp32/README.md`.
3. **WASM.** A `wasm32-unknown-unknown` build with the exports and imports of
   `olaf_wasm.c`. Check: `node targets/wasm/olaf_wasm_test.mjs` and the same
   callbacks, in the same order and with the same values, as the C module.
   `rust/bench/wasm_check.sh` builds C's module with zig and compares every
   callback for three references over the corpus, excerpts, silence and
   noise, fed in pieces of several sizes. Byte-exact needed two things the
   desktop builds don't: PFFFT's scalar path (zig's wasm32 has no SIMD) and
   Zig's libc `qsort`, an unstable pdqsort that orders tied event points and
   results its own way (`rust/olaf/src/zig_sort.rs`). See `rust/wasm/README.md`.
4. **Gabor.** Port gbr and the Gabor pipeline. Check: byte-identical output
   against the C build for every preset over the test corpus. Done:
   `rust/bench/gabor/gabor_check.sh` compares the diagnostics (every
   spectrum, peak and fingerprint), cache files and store, query (file and
   live) and delete runs on excerpts and 4% faster excerpts for gabor-pair,
   gabor-triplet and robust: 123 of 123 outputs identical.
   `rust/wasm-inspector/check.sh` compares the inspector module with the C
   one import call for import call, for all five presets: 240 of 240 runs
   identical. gbr's resampler, coefficient visitor and Olaf FFT adapter are
   not ported because Olaf never calls them. gbr's PFFFT needed complex and
   backward transforms and, on wasm32, the scalar path
   (`rust/bench/gabor/pffft_check.sh`). The CLI wires the presets in phase 6
   (`olaf::gabor::GaborConfig::apply_preset`, `gabor::run`,
   `gabor::diagnostics`).
5. **C ABI.** A `cdylib` exporting the functions the Python wrapper uses.
   Check: the wrapper's example produces the same output with either library.
   Done: `rust/olaf-ffi` exports all 63 functions the wrapper's CFFI build
   declares (every function of the nine headers it parses).
   `rust/bench/python_check.sh` runs the wrapper and every function with both
   libraries and compares stdout, stderr, exit status and the index records.
   See `rust/olaf-ffi/README.md`.
6. **Desktop CLI.** Port the Zig CLI command by command. Check: record the Zig
   binary (`rust/bench/record_cli_cases.sh`, sandboxed by
   `rust/cli/cli_session.sh`) and replay against the Rust binary
   (`rust/cli/tests/cases.rs`).
7. **Servers and interfaces.** REST API, load balancer and the UIs. Check:
   HTTP sessions recorded from the Zig binary (`rust/bench/record_rest_cases.sh`,
   driven by `rust/cli/rest_session.py`) and terminal sessions recorded in a
   pseudo-terminal (`rust/bench/record_tui_cases.sh`, driven by
   `rust/cli/tui_session.py`), replayed against the Rust binary
   (`rust/cli/tests/rest_cases.rs`, `rust/cli/tests/tui_cases.rs`).
8. **Packaging.** Docker and APE equivalents. Check: the image against one
   built from upstream's Dockerfile (`rust/bench/docker_check.sh`, recording in
   `rust/docker-cases`), and olaf.com against upstream's (`rust/bench/ape_check.sh`,
   `rust/bench/ape_compare.sh`).
