# On an ESP32, Olaf can now recognise 12 hours of music instead of one track

Olaf's stated purpose is to be an *overly lightweight* acoustic
fingerprinter: the same code identifies music on desktops, in browsers and
on microcontrollers such as the ESP32 ("at least 250 kB memory", in the
[paper](../../../paper.md)). Upstream's embedded build compiles one reference
recording into the firmware, at most 65,535 hops (17.5 minutes) and eight
bytes per fingerprint.

This benchmark asks how well Olaf does that embedded job, and the work it
measured changes three things in the port, all opt-in:

1. **A packed index** of many recordings
   ([`olaf::packed`](../../olaf/src/packed.rs), built by `olaf_pack`):
   3 to 4.5 bytes per fingerprint instead of 8, any number of recordings, and
   for one recording exactly the results of upstream's index.
2. **Half the matcher RAM, same output.** The matcher's candidate table now
   stores nodes in fixed chunks and without padding. Every recorded case still
   matches C byte for byte.
3. **Settings for libraries** (`Config::esp_32_library`): triplets instead
   of pairs, tuned with this benchmark.

## Results

12 recordings of the corpus are indexed, padded with distractors (the same
recordings faster, slower or backwards) to the size shown. 360 clips of 10
seconds from the indexed recordings are played through the ESP32 code path
([`Listener`](../../olaf/src/listener.rs)), clean, with white noise at 10, 5
and 0 dB SNR, with speech at 5 dB, and through a small speaker in a
reverberant room. 192 clips of the 4 recordings left out of the index must
not match. CPU time is on one x86-64 core; an ESP32 at 240 MHz is roughly
50 times slower.

| Index | Settings | Flash | Recall | False alarms | Matcher RAM | CPU per audio second |
|---|---|---:|---:|---:|---:|---:|
| 10 min | upstream pairs | 35 KB | 91.7% | 0 | 134 KiB | 0.50 ms |
| 10 min | library | 45 KB | 84.7% | 0 | **60 KiB** | 0.81 ms |
| 1 h | upstream pairs | 203 KB | 90.6% | 0 | 365 KiB | 0.55 ms |
| 1 h | library | 257 KB | 84.7% | 0 | **68 KiB** | 0.91 ms |
| 4 h | upstream pairs | 804 KB | 83.3% | 0 | 452 KiB | 1.10 ms |
| 4 h | library | 1.0 MB | **84.7%** | 0 | **78 KiB** | 0.85 ms |
| 12 h | upstream pairs | 2.4 MB | 72.5% | 0 | 733 KiB | 2.80 ms |
| 12 h | library | 3.1 MB | **84.7%** | 0 | **109 KiB** | **0.81 ms** |
| 24 h | upstream pairs | 4.7 MB | 57.5% | 0 | 881 KiB | 5.66 ms |
| 24 h | library | 6.1 MB | **83.3%** | 0 | **159 KiB** | **0.86 ms** |

Flash is the packed index. In upstream's format the same fingerprints take
2.7 times as much (6.5 MB for 12 hours of pairs), and the format holds one
recording of at most 17.5 minutes.

What this says:

- **Pairs do not scale.** A pair hash has about 20 useful bits, so in a
  big index every lookup returns dozens of candidates. Recall falls from 92%
  to 58%, and the candidate table outgrows the RAM of any ESP32: the
  firmware gives Olaf a 128 KiB heap, and pairs need more than that already
  for a 10-minute reference.
- **Triplets do.** With the library settings recall stays at 83 to 85% from
  10 minutes to 24 hours, with no false alarms, and the matcher stays under
  160 KiB of RAM. 12 hours fit the 4 MB flash of the cheapest ESP32 modules.
- **The cost** is a few points of recall on small references (85% against
  92% at 10 minutes). `olaf_pack store --pairs` keeps upstream's settings for
  those.
- **Noise is where triplets gain most.** At 12 hours, with white noise at
  0 dB SNR, the library settings find 90% of clips and pairs 60%; with
  speech at 5 dB, 85% against 78%. The speaker in a reverberant room is the
  hardest case for both (55% against 47%). Clean clips: 92% against 90%;
  some clips fall in near-silent passages (one recording is mostly silence
  after 20 seconds). The right answer comes after a median of 3.2 seconds of
  audio, against 3.6 to 6.7 seconds for pairs.

The RAM figures already include the chunked candidate table. Before it, the
same runs peaked at 1.6 to 1.8 times as much (1.3 MB for pairs at 12 hours,
211 KiB for 10 minutes).

## How the settings were chosen

A greedy hill climb on the 12-hour index, one change at a time, keeping a
change when recall rose without false alarms and within the RAM budget:

| Step | Recall | False alarms | RAM |
|---|---:|---:|---:|
| Upstream ESP32 settings (pairs) | 72.5% | 0 | 1.3 MB |
| Triplets (`number_of_eps_per_fp` 3) | 81.4% | 0 | 211 KiB |
| + 60 fingerprints per frame, time span 33 hops (the desktop's) | 92.8% | 1.6% | 680 KiB |
| + at least 5 matching fingerprints | 91.9% | 0 | 680 KiB |
| + candidates kept 4 s instead of 9, search range 3 | 89.2% | 0 | 159 KiB |
| + index keeps 20 fingerprints per frame (queries 60) | 85.3% | 0 | 109 KiB |

The last step trades four points of recall for a third less flash, so 12
hours fit 4 MB. (These steps ran before a fix to how the benchmark frames
audio, so they differ from the table above by a point or two.)

## Running it

```bash
rust/bench/fetch_corpus.sh
cd rust/bench/embedded && cargo build --release
target/release/olaf-embedded-bench ../corpus/raw 12            # upstream settings, 12 h index
target/release/olaf-embedded-bench ../corpus/raw 12 library    # library settings
target/release/olaf-embedded-bench ../corpus/raw 12 eps=3 range=2 store_fps=30
```

The keys after the hours override settings (see `apply` in
[src/main.rs](src/main.rs)). `CLIP=5` changes the clip length. A 12-hour run
takes about a minute on four cores.

Caveats: the corpus is small (16 recordings, 12 minutes), so distractors are
transformed copies of the indexed music, and each clip is about 0.3% of
recall. The microphone is simulated, and the RAM is measured on the desktop
build; a board test is still to do.
