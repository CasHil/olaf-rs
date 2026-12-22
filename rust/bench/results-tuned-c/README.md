# The Rust port against C built with stronger flags

Made by `node rust/bench/tuned_c.ts 25` on 2026-12-22, commit e8775fc.
Intel(R) Xeon(R) Processor @ 2.10GHz, 4 cores, load 0.90 at the start.
gcc (Ubuntu 13.3.0-6ubuntu2~24.04.2) 13.3.0; Ubuntu clang version 18.1.3 (1ubuntu1); rustc 1.97.0 (2d8144b78 2026-07-07).

One core, 25 runs of each program, interleaved in random order. Every program
gave the same output, and no run failed. The limiter is one core's speed: CPU
time is within 5% of wall time, and the audio is already in the page cache.

| Workload | Program | Median ms | Range | Against upstream's build | Against tuned C |
|---|---|---:|---:|---:|---:|
| Fingerprint 12 min of audio | C, gcc -O2 (upstream) | 493 | 434 to 665 | 1.00x | 1.30x |
| Fingerprint 12 min of audio | C, clang -O3 -flto | 378 | 360 to 556 | 0.77x | 1.00x |
| Fingerprint 12 min of audio | Rust | 241 | 227 to 376 | 0.49x | 0.64x |
| Fingerprint 12 min of audio | Rust, first port (f1c5922) | 475 | 440 to 680 | 0.96x | 1.26x |
| Index 12 min of audio | C, gcc -O2 (upstream) | 440 | 422 to 496 | 1.00x | 1.22x |
| Index 12 min of audio | C, clang -O3 -flto | 362 | 337 to 494 | 0.82x | 1.00x |
| Index 12 min of audio | Rust | 232 | 219 to 300 | 0.53x | 0.64x |
| Index 12 min of audio | Rust, first port (f1c5922) | 443 | 423 to 534 | 1.01x | 1.22x |
| Query 16 excerpts | C, gcc -O2 (upstream) | 150 | 140 to 201 | 1.00x | 1.19x |
| Query 16 excerpts | C, clang -O3 -flto | 126 | 115 to 178 | 0.84x | 1.00x |
| Query 16 excerpts | Rust | 79 | 71 to 127 | 0.53x | 0.63x |
| Query 16 excerpts | Rust, first port (f1c5922) | 155 | 142 to 250 | 1.03x | 1.22x |
| Gabor index, gabor-pair | C, gcc -O2 (upstream) | 1267 | 1063 to 2271 | 1.00x | 1.36x |
| Gabor index, gabor-pair | C, clang -O3 -flto | 928 | 807 to 1589 | 0.73x | 1.00x |
| Gabor index, gabor-pair | Rust | 924 | 811 to 1488 | 0.73x | 1.00x |
| Gabor index, gabor-triplet | C, gcc -O2 (upstream) | 1240 | 1043 to 1910 | 1.00x | 1.34x |
| Gabor index, gabor-triplet | C, clang -O3 -flto | 928 | 839 to 1528 | 0.75x | 1.00x |
| Gabor index, gabor-triplet | Rust | 904 | 817 to 1363 | 0.73x | 0.97x |
| Gabor index, robust | C, gcc -O2 (upstream) | 1980 | 1701 to 2693 | 1.00x | 1.28x |
| Gabor index, robust | C, clang -O3 -flto | 1551 | 1292 to 2204 | 0.78x | 1.00x |
| Gabor index, robust | Rust | 1574 | 1312 to 2416 | 0.80x | 1.02x |
