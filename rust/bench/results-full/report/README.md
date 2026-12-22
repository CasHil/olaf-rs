# Olaf in Rust against the original

The Rust port of Olaf gives the same answers as upstream's C and Zig, byte for byte. Its fingerprinting engine needs 46% less time than C on one core and indexes 6.3× faster on four. The desktop CLI, which spends most of its time in FFmpeg, takes 0.93× upstream's time on one thread and indexes 1.9× faster on four. The Gabor presets take 0.75–0.83× C's time and the browser module 0.91×.

Before every timing, both programs ran on the same input and their output was compared: query results, index statistics, fingerprints and every browser match. No run differed, so every number below compares two programs that do exactly the same work. C is built the way upstream builds it (gcc -O2). Built with clang -O3 and link-time optimization it is faster: rust/bench/results-tuned-c/ compares Rust with that build.

Made by `rust/bench/full/full_bench.sh`; regenerate the figures with `make_report.py`.

Intel(R) Xeon(R) Processor @ 2.10GHz, 4 cores. cc (Ubuntu 13.3.0-6ubuntu2~24.04.1) 13.3.0; rustc 1.97.0 (2d8144b78 2026-07-07); zig 0.17.1; node v22.23.5. Corpus: 16 tracks, 12 min 9 s (librosa/data examples). Commit 59408b0, 2026-12-20.

## On one core, the Rust engine takes 0.54× C's time and the CLI 0.93× upstream's; Gabor and the browser module take 0.75–0.91×

![On one core, the Rust engine takes 0.54× C's time and the CLI 0.93× upstream's; Gabor and the browser module take 0.75–0.91×](1-like-for-like.svg)

Each bar is Rust's median wall time divided by the original's (olaf_c, the Zig CLI, or the C olaf.wasm). Both programs printed the same results before timing.

<details><summary>Numbers</summary>

- Fingerprint 12 min of audio · original 392 ms · Rust 211 ms · 0.54×
- Index 12 min of audio · original 379 ms · Rust 214 ms · 0.56×
- Query 16 excerpts · original 125 ms · Rust 67 ms · 0.54×
- Query 1 excerpt · original 13 ms · Rust 8 ms · 0.59×
- Index statistics · original 2 ms · Rust 2 ms · 1.08×
- Decode and index 16 tracks · original 1.56 s · Rust 1.45 s · 0.93×
- Decode and query 16 excerpts · original 529 ms · Rust 449 ms · 0.85×
- Query 1 excerpt · original 45 ms · Rust 49 ms · 1.10×
- Index statistics · original 2 ms · Rust 2 ms · 1.00×
- gabor-pair: index · original 1.15 s · Rust 868 ms · 0.75×
- gabor-triplet: index · original 1.13 s · Rust 843 ms · 0.75×
- robust: index · original 1.66 s · Rust 1.38 s · 0.83×
- robust: query 16 excerpts · original 635 ms · Rust 530 ms · 0.83×
- Match 12 min of audio live · original 509 ms · Rust 464 ms · 0.91×

</details>

## With all 4 cores, Rust indexes the corpus 6.3× faster than C

![With all 4 cores, Rust indexes the corpus 6.3× faster than C](2-all-cores.svg)

Median wall time, shorter is faster. Same results with any thread count.

<details><summary>Numbers</summary>

- Index 12 min of audio (engine) · C, 1 core 379 ms · Rust, 1 thread 214 ms · Rust, 4 threads 60 ms
- Query 16 excerpts (engine) · C, 1 core 125 ms · Rust, 1 thread 67 ms · Rust, 4 threads 26 ms
- Decode and index 16 Ogg tracks (CLI) · Zig, 4 threads 811 ms · Rust, 4 threads 420 ms
- Decode and query 16 excerpts (CLI) · Zig, 4 threads 262 ms · Rust, 4 threads 175 ms

</details>

## From 12 minutes to 4 hours of audio the lead holds: at 4 hours Rust indexes in 4.11 s on one core and 1.14 s on four, C in 7.88 s

![From 12 minutes to 4 hours of audio the lead holds: at 4 hours Rust indexes in 4.11 s on one core and 1.14 s on four, C in 7.88 s](3-scaling.svg)

The collection is the corpus plus resampled copies (tempo and pitch shifted a few percent, so each copy fingerprints as a new recording), up to 4.1 hours. Both programs built identical indexes.

<details><summary>Numbers</summary>

- 0.20 h · C store 366 ms · Rust, 1 thread store 201 ms · Rust, 4 threads store 64 ms · C query 130 ms · Rust, 1 thread query 70 ms · Rust, 4 threads query 20 ms
- 1.01 h · C store 1.88 s · Rust, 1 thread store 1.03 s · Rust, 4 threads store 264 ms · C query 134 ms · Rust, 1 thread query 77 ms · Rust, 4 threads query 24 ms
- 2.07 h · C store 3.80 s · Rust, 1 thread store 2.00 s · Rust, 4 threads store 493 ms · C query 130 ms · Rust, 1 thread query 73 ms · Rust, 4 threads query 23 ms
- 4.12 h · C store 7.88 s · Rust, 1 thread store 4.11 s · Rust, 4 threads store 1.14 s · C query 130 ms · Rust, 1 thread query 73 ms · Rust, 4 threads query 23 ms

</details>

## The two big gaps were not Rust: a C compiler and a missing SIMD unit

![The two big gaps were not Rust: a C compiler and a missing SIMD unit](4-slow-spots.svg)

Median wall time; the multiple is against the original (first bar). Outputs identical in every build.

<details><summary>Numbers</summary>

- Desktop CLI: decode and index 16 Ogg tracks, 1 thread · Zig (FFmpeg built by Zig's clang) 1.52 s · Rust, FFmpeg built by gcc 1.63 s · Rust, FFmpeg built by Zig's clang 1.40 s
- Browser module: match 12 min of audio in node · C olaf.wasm 509 ms · Rust, before the fix 766 ms · Rust, after the fix 464 ms

</details>

## The price is size in the small builds (2.7× the engine binary, 2.1× the browser module); memory is the same

![The price is size in the small builds (2.7× the engine binary, 2.1× the browser module); memory is the same](5-price.svg)

Sizes after strip; the CLI sizes include the same statically linked FFmpeg. Memory is hyperfine's peak resident set.

<details><summary>Numbers</summary>

- Engine CLI (olaf_c / olaf_rs) · original 230 KiB · Rust 619 KiB
- Desktop CLI with FFmpeg (olaf) · original 6,571 KiB · Rust 5,963 KiB
- Browser module (olaf.wasm) · original 69 KiB · Rust 148 KiB
- Index 12 min (engine) · original 3.2 MiB · Rust 3.6 MiB
- Index 16 Ogg tracks (CLI) · original 10.5 MiB · Rust 10.7 MiB

</details>

## What to do next

The bigger small binaries are the open cost of the port. The fixes in figure 4 and the later speed work (rust/CHANGELOG.md) came from this benchmark, so run it again after changes that touch speed.
