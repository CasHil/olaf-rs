# olaf-rs

A Rust port of [Olaf](https://github.com/JorenSix/Olaf) (Overly Lightweight
Acoustic Fingerprinting) by Joren Six. Olaf identifies recordings from short
audio excerpts.

olaf-rs is an **experiment**: can an AI coding agent rewrite all of Olaf in
Rust so that it behaves byte for byte like the original, and what does the
rewrite change? It covers the C core and `olaf_c`, the desktop CLI (with its
REST server, load balancer, web pages and terminal browser), the Gabor
backend, the browser modules, the ESP32 firmware, the C library behind the
Python wrapper, the Docker image and the portable `olaf.com`. See
[How this was built](#how-this-was-built).

**Status.** All eight parity phases are done. The latest release is
[0.2.0](https://github.com/CasHil/olaf-rs/releases/latest), and
[rust/CHANGELOG.md](rust/CHANGELOG.md) lists what each release changed.
Upstream's own test suite runs against the Rust `olaf` in CI (66 of 68 pass,
the other two skip as they do for upstream on Linux). The one open item needs
hardware: neither the classic ESP32 nor the ESP32-C3 firmware, nor Wi-Fi, has run on a real board yet.
[rust/PARITY.md](rust/PARITY.md) lists every part and how it is checked.

For Olaf's own documentation and paper, go to the
[original project](https://github.com/JorenSix/Olaf). Its README is kept here
as [README.upstream.md](README.upstream.md).

## Usage

The desktop CLI is a drop-in for upstream's `olaf`. Download `olaf.com` from
the [releases page](https://github.com/CasHil/olaf-rs/releases) (it runs on
Linux, macOS, Windows and the BSDs), or build it:

```bash
git clone --recurse-submodules https://github.com/CasHil/olaf-rs && cd olaf-rs
cd rust/cli && cargo build --release
target/release/olaf store song.mp3
target/release/olaf query clip.mp3
target/release/olaf help
```

`olaf_rs`, the drop-in for the minimal C tool `olaf_c`, reads raw 16 kHz mono
f32 audio:

```bash
cd rust/olaf && cargo build --release
ffmpeg -i song.mp3 -ac 1 -ar 16000 -f f32le song.raw
target/release/olaf_rs store song.raw song.mp3
ffmpeg -i clip.mp3 -ac 1 -ar 16000 -f f32le clip.raw
target/release/olaf_rs query clip.raw clip.mp3
```

The index lives in `~/.olaf/db/`. Only open index files you trust. `store`,
`query` and `print` use all cores by default; `--threads 1` behaves exactly
like the original. More on the port is in [rust/README.md](rust/README.md).

## What is ported

| | Olaf | olaf-rs |
|---|---|---|
| Fingerprinting core | C | Rust ([`rust/olaf`](rust/olaf)), also `no_std` for microcontrollers |
| Desktop CLI `olaf` | Zig: every command, preset and output format, REST server and load balancer, web pages, terminal browser | Rust ([`rust/cli`](rust/cli)), all of it, decoding with the same vendored FFmpeg |
| Minimal CLI | `olaf_c`, `olaf_mem` | `olaf_rs`, `olaf_mem`: same commands, same output |
| Gabor backend (`gabor-pair`, `gabor-triplet`, `robust`) | C, with the vendored gbr | Rust, gbr translated too |
| Index | LMDB | The same vendored LMDB (C), built from Rust's build script. Index files work with both. |
| Threads | One | `store`, `query` and `print` use all cores (`--threads N`) |
| Browser (WASM) | `olaf.wasm` and the offline inspector | The same exports from Rust ([`rust/wasm`](rust/wasm), [`rust/wasm-inspector`](rust/wasm-inspector)), so upstream's pages and tests run unchanged. The demo site also runs [olaf-next](rust/olaf-next), a separate port that gives up the same output for speed |
| ESP32 | Arduino sketches (matcher, Wi-Fi microphone) | `esp-hal` firmware ([`rust/esp32`](rust/esp32)) for ESP32 and ESP32-C3 |
| Python wrapper | `libolaf.so` from C | `libolaf.so` from Rust ([`rust/olaf-ffi`](rust/olaf-ffi)); the wrapper runs unchanged |
| Packaging | Docker image, portable `olaf.com` | The same image layout ([`rust/docker`](rust/docker)) and `olaf.com` around native Rust builds ([`rust/ape`](rust/ape)) |

The original C, Zig, WASM and ESP32 code is still in the tree (`src/`,
`targets/`). The checks and the benchmark build the originals from it.

## Benchmark

The full benchmark times every program a user runs against the original on
the same machine (4-core x86-64 VM, 16 recordings, 12 min 9 s of audio from
[librosa/data](https://github.com/librosa/data)). Before each timing both
programs ran on the same input and their outputs were compared; none
differed. The times were measured just before the AVX2 step below, the two
binary sizes on 0.2.0. C is built the way upstream builds it, with
`gcc -O2`. The write-up with all five figures is in
[rust/bench/results-full/report](rust/bench/results-full/report/README.md).

![On one core, the Rust engine takes 0.54x C's time and the CLI 0.93x upstream's; Gabor and the browser module take 0.75x to 0.91x](rust/bench/results-full/report/1-like-for-like.svg)

| | Original | Rust, 1 thread | Rust, 4 threads |
|---|---:|---:|---:|
| Engine: index 12 min of audio (`olaf_c` vs `olaf_rs`) | 379 ms | 214 ms (0.56x) | 60 ms |
| Engine: query 16 excerpts | 125 ms | 67 ms (0.54x) | 26 ms |
| Desktop CLI: decode and index 16 tracks (Zig vs Rust) | 1.56 s | 1.45 s (0.93x) | 420 ms (Zig, 4 threads: 811 ms) |
| Desktop CLI: decode and query 16 excerpts | 529 ms | 449 ms (0.85x) | 175 ms (Zig, 4 threads: 262 ms) |
| Gabor presets: index (all three), query (`robust`) | 0.64 to 1.66 s | 0.75x to 0.83x | |
| Browser module: match 12 min live, in node | 509 ms | 464 ms (0.91x) | |
| Engine binary, stripped | 230 KiB | 631 KiB | |
| Browser module | 69 KiB | 115 KiB | |

In short: against C as upstream builds it, the engine needs 44 to 46% less
time on one core and indexes 6.3x faster on four, where C uses one. That lead
holds up to 4 hours of audio. The desktop CLI indexes 1.9x faster with both on
four threads. On one thread it queries in 0.85x the time and indexes in 0.93x,
a lead smaller than the spread between runs. A single short query (49 ms
against 45 ms) shows no measurable difference. The browser module takes 0.91x C's time.
The cost is bigger small binaries, since Rust links its standard library
statically. Memory use is about the same.

**Part of the lead is compiler settings.** Rust is built with LLVM at full
optimization. With C built the same way (`clang -O3 -flto`), the Rust engine
takes 0.51x to 0.52x C's time instead of 0.44x to 0.45x, and the Gabor presets
take 0.48x to 0.49x instead of 0.37x to 0.38x
([measurements](rust/bench/results-tuned-c/README.md), 25 interleaved runs
on 29 December 2026, after 0.2.0).

### Where the speed came from

1. **Straight port: 1.46x slower than C,** and not byte-identical, because a
   Rust FFT crate rounded differently.
2. **PFFFT ported exactly**, including its SSE lane layout: byte-identical, at
   1.3x slower.
3. **Hot loops tuned** (FFT kernels, max filter): on par with C as upstream
   builds it, and 1.2x to 1.3x the time of C built with `clang -O3 -flto`.
4. **Parallel `store`, `query` and `print`**: workers fingerprint, one thread
   writes in argument order, so the output does not change.
5. **Vectorized peak detection**: a branch-free peak mask and order-free
   max-filter tables, with a fallback to the original code for NaN and -0.
   About a third faster than C on one core.
6. **Peak picking with SSE**, and less allocation and copying in the Gabor
   presets and the FFT window (0.2.0): 0.54x C's time on one core.
7. **AVX2 at run time** where the CPU has it (0.2.0): about 8% less CPU time
   on top.

Rust was not faster by itself: a faithful port of well-optimized C landed at
the same speed, and behind C once C got the same compiler settings. The gains came from changes the port made easier, safe
multi-threading and loops the compiler can vectorize. The benchmark also
found two gaps that were not about Rust: the CLI was 18% slower while gcc
built its FFmpeg (upstream uses Zig's clang, now so does the port), and the
browser module was 1.9x slower until its max filter stopped relying on SIMD
that WASM lacks.

### Reproduce

```bash
rust/bench/fetch_corpus.sh                     # needs git and ffmpeg
rust/bench/full/full_bench.sh <upstream olaf>  # see the script's header for tools
```

`node rust/bench/tuned_c.ts 25` compares the engine and the Gabor presets with
C built by `clang -O3 -flto`. `rust/bench/bench.sh 20` runs only the engine comparison (`olaf_c` against
`olaf_rs`). An opt-in build for AVX2 CPUs with profile-guided optimization
(`rust/olaf/build_tuned.sh --avx2 --pgo`) was another 5 to 10%
faster on 0.1.0, before the normal build used AVX2 at run time.

## How equivalence is checked

- **Recorded sessions.** The original builds were recorded with
  [rust-anything](https://github.com/erkamyaman/rust-anything) and similar
  scripts, and CI replays every recording against the Rust build: 63 cases for
  `olaf_c`, 77 for the desktop CLI (every command, output format, config and
  preset), 12 REST sessions, 15 terminal-browser sessions in a
  pseudo-terminal, and cases for the in-memory index, ESP32, Gabor and Docker
  (`rust/*-cases`).
- **Upstream's own tests.** `rust/ci/upstream_tests.sh` runs upstream's Zig
  test suite with its 68 functional tests pointed at the Rust `olaf`.
- **Full recordings and edge cases.** The benchmarks refuse to time anything
  unless the outputs match. `rust/bench/edge_check.sh` compares 24 odd inputs:
  silence, -0, NaN, ±Inf, denormals, huge levels, very short files.
- **Index compatibility.** An index built by either tool is queried by the
  other.
- **The other targets.** The browser modules, `libolaf.so`, the Docker image
  and `olaf.com` are each compared with the original build;
  [rust/PARITY.md](rust/PARITY.md) lists how.
- **CI guardrails.** Clippy with no warnings, `cargo-deny` for licences, and
  weekly mutation testing (`cargo-mutants`) on every line that changed.

## How this was built

The Rust code, tests, benchmark scripts and documentation in `rust/` were
written by [Claude Code](https://www.anthropic.com/claude-code), Anthropic's AI
coding agent (model Claude Opus 5.5), on 18 December 2026, across several
agent sessions working in parallel. The repository owner chose the scope and
the next steps and decided what to merge. The agent:

1. Read the C sources and translated them to Rust, module by module.
2. Recorded the original tool's behaviour with rust-anything (`app record`)
   and replayed it against every Rust build (`app replay`). rust-anything
   checked the port; it did not generate the Rust code.
3. Compared the two tools on full recordings and edge-case inputs after
   every change, and kept only changes that left the output byte-identical.
4. Profiled with callgrind and timed with hyperfine to find and measure each
   speedup.
5. Widened the port to the rest of Olaf in eight phases
   ([rust/PARITY.md](rust/PARITY.md)). For each, it built the original (C,
   Zig, WASM, Docker, `olaf.com`), recorded what it does, and replayed those
   recordings against the Rust build in CI.

The correctness evidence is the automated comparison above, not a
line-by-line human review. Treat olaf-rs as an experiment and a case study,
not as a maintained replacement for Olaf. Bugs found here are bugs in the
port, not in Olaf.

## Credits

**Olaf** was designed and written by [Joren Six](https://github.com/JorenSix)
at IPEM, Ghent University, with contributions from
[the Olaf contributors](https://github.com/JorenSix/Olaf/graphs/contributors).
The algorithms here are theirs: the spectral front end, peak extraction,
fingerprint design, matching and index layout. The port translates them to
Rust and adds multi-threading and restructured loops, but it computes exactly
the same results. If you use Olaf in research, cite the
original:

> Joren Six. *Olaf: a lightweight, portable audio search system.*
> Journal of Open Source Software
> ([paper](https://joss.theoj.org/papers/f5b4572fd51939c2ab8363e561bdb2b7)).

Citation metadata is in [CITATION.cff](CITATION.cff).

**The Rust port** uses ported or vendored code from:

- [PFFFT](https://github.com/bungee-audio-stretch/pffft) by Julien Pommier,
  based on FFTPACK by Paul N. Swarztrauber (NCAR/UCAR). It is under the
  FFTPACK license, a BSD-style license. `rust/olaf/src/pffft.rs` is a
  translation of it and carries its full copyright and license notice.
- [C Algorithms](https://github.com/fragglet/c-algorithms) by Simon Howard,
  under the ISC license. `rust/olaf/src/hash_table.rs` follows its hash table
  and carries its notice.
- [LMDB](https://symas.com/lmdb/) by Howard Chu and Symas Corporation, under
  the OpenLDAP Public License. It is used unchanged as vendored C, with its
  [license](src/vendored/lmdb/LMDB-LICENSE) and
  [copyright](src/vendored/lmdb/LMDB-COPYRIGHT) files.
- [gbr](src/vendored/gbr/UPSTREAM.md), Joren Six's C port of the
  [Gaborator](https://gaborator.com/) by Andreas Gustafsson, under the AGPL,
  version 3 only. `rust/olaf/src/gbr.rs` and `rust/olaf/src/gbr/` translate
  it and carry its notice ([LICENSE](src/vendored/gbr/LICENSE),
  [NOTICE](src/vendored/gbr/NOTICE)).

The test clips in `rust/fixtures/` and the benchmark corpus come from
[librosa/data](https://github.com/librosa/data). Their licenses are listed in
[rust/fixtures/ATTRIBUTION.md](rust/fixtures/ATTRIBUTION.md).

The original project's other third-party components (FFmpeg,
libsamplerate-js) are credited in [README.upstream.md](README.upstream.md).

## License

olaf-rs is available under the
[GNU Affero General Public License, version 3 or later](LICENSE), the same
license as Olaf. That is the most permissive choice open to it. The Rust code
is a translation of Olaf's AGPL-licensed C, so it is a derivative work and
must stay under the AGPL. A more permissive license would need permission
from Olaf's copyright holder, Joren Six.

It is a modified version of Olaf. The Rust port in `rust/` was added in
December 2026, and the rest of the tree is Olaf as of upstream commit
`a2238e7`. Each Rust source file carries the AGPL notice with Joren Six's
copyright.

| Part | License |
|---|---|
| Everything derived from Olaf, including the Rust port in `rust/olaf/` | AGPL-3.0-or-later |
| `rust/olaf/src/pffft.rs`, translated from PFFFT | FFTPACK license (BSD-style), notice kept in the file. As part of the program it is distributed under the AGPL too. |
| `rust/olaf/src/hash_table.rs`, following C Algorithms | ISC, notice kept in the file. Also distributed under the AGPL as part of the program. |
| `rust/olaf/src/gbr.rs` and `rust/olaf/src/gbr/`, translated from gbr (the Gaborator) | AGPL-3.0-only, as gbr is. A build with them is distributed under AGPL version 3. |
| `src/vendored/lmdb/` | OpenLDAP Public License, unchanged |
| `targets/cli/vendored/ffmpeg/` (FFmpeg n9.1, a submodule), linked into `rust/cli` | LGPL-2.1-or-later, unchanged |
| Benchmark and test scripts (`rust/bench/*.sh`, `rust/bench/*.py`, `rust/olaf_session.sh`, `rust/cli/cli_session.sh`) | Contain no Olaf code. Available under the [MIT license](rust/bench/LICENSE-MIT) as well as the AGPL. |
| Test clips in `rust/fixtures/` | CC BY 3.0, CC BY 4.0 or public domain, see [ATTRIBUTION.md](rust/fixtures/ATTRIBUTION.md) |

Other third-party components of the original tree keep their own licenses, as
listed in [README.upstream.md](README.upstream.md).

## Patent advisory

Please be aware of the patents US7627477 B2 and US6990453, and perhaps
others. They describe techniques used in algorithms implemented within Olaf
and this port. These patents limit the use of Olaf under various conditions
and in several regions. If you are in doubt about these restrictions, consult
your intellectual property rights specialist. If these restrictions apply,
please **respect the patent holders' rights**.
