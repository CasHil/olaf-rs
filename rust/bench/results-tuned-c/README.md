# The Rust port against C built with stronger flags

Made by `node rust/bench/tuned_c.ts 25` on 2026-12-29, commit f9a6a02.
Intel(R) Xeon(R) Processor @ 2.10GHz, 4 cores, load 0.76 at the start.
gcc (Ubuntu 13.3.0-6ubuntu2~24.04.2) 13.3.0; Ubuntu clang version 18.1.3 (1ubuntu1); rustc 1.97.0 (2d8144b78 2026-07-07).

One core, 25 runs of each program, interleaved in random order. Every program
gave the same output, and no run failed. The limiter is one core's speed: CPU
time is within 5% of wall time, and the audio is already in the page cache.

| Workload | Program | Median ms | Range | Against upstream's build | Against tuned C |
|---|---|---:|---:|---:|---:|
| Fingerprint 12 min of audio | C, gcc -O2 (upstream) | 419 | 405 to 658 | 1.00x | 1.17x |
| Fingerprint 12 min of audio | C, clang -O3 -flto | 360 | 325 to 537 | 0.86x | 1.00x |
| Fingerprint 12 min of audio | Rust | 188 | 173 to 315 | 0.45x | 0.52x |
| Fingerprint 12 min of audio | Rust, first port (f1c5922) | 397 | 382 to 623 | 0.95x | 1.10x |
| Index 12 min of audio | C, gcc -O2 (upstream) | 403 | 398 to 584 | 1.00x | 1.14x |
| Index 12 min of audio | C, clang -O3 -flto | 354 | 323 to 615 | 0.88x | 1.00x |
| Index 12 min of audio | Rust | 182 | 173 to 281 | 0.45x | 0.51x |
| Index 12 min of audio | Rust, first port (f1c5922) | 403 | 384 to 605 | 1.00x | 1.14x |
| Query 16 excerpts | C, gcc -O2 (upstream) | 146 | 133 to 219 | 1.00x | 1.19x |
| Query 16 excerpts | C, clang -O3 -flto | 123 | 108 to 212 | 0.84x | 1.00x |
| Query 16 excerpts | Rust | 64 | 58 to 134 | 0.44x | 0.52x |
| Query 16 excerpts | Rust, first port (f1c5922) | 140 | 129 to 207 | 0.96x | 1.13x |
| Gabor index, gabor-pair | C, gcc -O2 (upstream) | 1047 | 1011 to 1684 | 1.00x | 1.30x |
| Gabor index, gabor-pair | C, clang -O3 -flto | 806 | 775 to 1352 | 0.77x | 1.00x |
| Gabor index, gabor-pair | Rust | 392 | 385 to 506 | 0.37x | 0.49x |
| Gabor index, gabor-triplet | C, gcc -O2 (upstream) | 1169 | 1043 to 1868 | 1.00x | 1.29x |
| Gabor index, gabor-triplet | C, clang -O3 -flto | 907 | 806 to 1461 | 0.78x | 1.00x |
| Gabor index, gabor-triplet | Rust | 437 | 410 to 688 | 0.37x | 0.48x |
| Gabor index, robust | C, gcc -O2 (upstream) | 1663 | 1543 to 2409 | 1.00x | 1.27x |
| Gabor index, robust | C, clang -O3 -flto | 1314 | 1200 to 2660 | 0.79x | 1.00x |
| Gabor index, robust | Rust | 631 | 596 to 1049 | 0.38x | 0.48x |
