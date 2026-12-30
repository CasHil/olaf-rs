# olaf-next

The Olaf port that is optimized as far as it goes. It recognises one recording in live audio,
and may do anything differently from Olaf as long as it recognises music at least as well.
[`rust/olaf`](../olaf) is the other port: as close to the original as possible, with the same
output as the C code. olaf-next uses its FFT, peak picker and hash.

On the demo site's [Listen page](https://olaf.cashil.dev/basic.html) it runs as
`olaf-next.wasm` ([`rust/wasm-next`](../wasm-next)), which also resamples the microphone.
Choose **Original** there to compare.

| | `rust/olaf` | olaf-next |
|---|---|---|
| A peak is the loudest within | 0.19 s | 0.06 s |
| Combines peaks | after 30 of them | at once, each with those of the last 0.27 s |
| Fingerprints per batch | at most 30, the rest is dropped | all |
| A match needs | four fingerprints that agree over a second, and the page waits for a second report | enough evidence, where a hit on a rare hash counts for more |
| Reports | once a second | at the first audio block that is enough, then once a second |

## Measured

Listen page before olaf-next, which is still its choice Original, and with it, in headless
Chromium on a 4-core cloud machine, median, and the lowest and highest:

| | Before | After | |
|---|---:|---:|---:|
| Click to first match | 4.91 s (3.4 to 6.1) | 0.32 s (0.28 to 0.44) | 15x |
| Click to first processed sample | 75 ms | 38 ms | 2x |
| Memory Olaf adds, listening to silence | 9.6 MiB (9.0 to 11.5) | 1.0 MiB (0.6 to 1.5) | 10x |
| Memory Olaf adds, recording playing | 9.2 MiB (9.0 to 9.6) | 0.8 MiB (0.7 to 1.6) | 12x |
| The page's whole process, recording playing | 43 MiB | 40 MiB | |

On a MacBook with an M5 (Chrome 159, a busy machine on battery) the first match went from
5.00 s to 0.47 s, 11x, over 12 runs each; the first processed sample took 0.15 s in both.

The browser and the page take most of the process, with or without Olaf. "Olaf adds" is
the difference with the same page, running at the same time, whose worklet does nothing but
post the same messages at the same moments. Times: 12 runs each, three from
0, 5, 10 and 15 s into the recording, with the range of the four medians. A second round
of the old page gave 5.6 s. Memory: five runs each.

```sh
rust/wasm/build_site.sh new   # and the same from the commit to compare with, as old
node rust/bench/browser/browser_demo.ts old new --memory-runs 5
```

Recognition, clips of 6 s played from 24 places in each recording:

| 54 recordings the settings were not chosen on | `rust/olaf` | olaf-next |
|---|---:|---:|
| Clean: found, median time | 1,040 of 1,296, 4.54 s | 1,273, 0.34 s |
| Noise as loud as the music | 402, 5.10 s | 1,124, 1.06 s |
| Small speaker in a room | 391, 5.04 s | 1,174, 1.10 s |
| Named the wrong place | 85 of 3,888 | 37 |
| False alarms | 206 of 65,241 | 53 |

With noise or a room olaf-next is about five times as fast, not fifteen. The 54 are the
MP3s of at least 31 s in Tonejs/audio (`berklee`), goldfire/howler.js and
mdn/webaudio-examples: some music, many sound effects and loops, which resemble each other
more than songs do. On the eight recordings of the corpus, which the settings were chosen on,
neither had a false alarm in 1,741 trials ([`examples/bench.rs`](examples/bench.rs)).

## Limits

- One recording. Its index takes eight bytes per pair of peaks: 102 KiB for 30 s.
- The recording has to play at its own speed, as for the exact port.

## Building

```sh
rust/wasm/build.sh olaf-next.wasm rust/wasm-next
node targets/wasm/olaf_next_test.ts olaf-next.wasm
(cd rust/wasm-next && cargo run --release -p olaf-next --example bench -- eval)
```

The recording is `targets/wasm/listen/reference-next.peaks`, made by
`targets/wasm/listen/make.sh`: four bytes per peak.

The module exports:

| Export | Does |
|---|---|
| `start(sample_rate)` | starts a stream and returns where to write its samples, or 0 for a rate it can't resample |
| `push(count)` | matches that many samples, at most 4096, and returns how many blocks of 256 samples it matched so far |

It imports `env.on_match(count, query_start, query_stop, reference_start, reference_stop)`.

## The name

The pre-release `olaf-rs-v0.2.0-next.1` of December 2026 was also called olaf-next. That was an
experiment with a smaller index for microcontrollers ([EXPERIMENTS.md](../EXPERIMENTS.md)); this
crate starts at 0.3.0-next.1 and shares only the name.
