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
   of pairs, peaks up to 3.5 kHz, and two matching changes upstream does
   not have (votes of adjacent time offsets count together, and a candidate
   table with fewer buckets), tuned with this benchmark.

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
| 10 min | library | 42 KB | **92.2%** | 0 | **59 KiB** | 0.59 ms |
| 1 h | upstream pairs | 203 KB | 90.6% | 0 | 365 KiB | 0.55 ms |
| 1 h | library | 255 KB | **92.2%** | 0 | **65 KiB** | 0.60 ms |
| 4 h | upstream pairs | 804 KB | 83.3% | 0 | 452 KiB | 1.10 ms |
| 4 h | library | 968 KB | **92.2%** | 0 | **87 KiB** | **0.59 ms** |
| 12 h | upstream pairs | 2.4 MB | 72.5% | 0 | 733 KiB | 2.80 ms |
| 12 h | library | 2.9 MB | **92.2%** | 0 | **152 KiB** | **0.57 ms** |
| 24 h | upstream pairs | 4.7 MB | 57.5% | 0 | 881 KiB | 5.66 ms |
| 24 h | library | 5.6 MB | **90.0%** | 1 | **237 KiB** | **0.61 ms** |

On a second set of clips that no setting was chosen with (`SEED=7`), at
12 hours: library 89.7%, upstream pairs 66.4% with one false alarm.

Flash is the packed index. In upstream's format the same fingerprints take
2.7 times as much (6.5 MB for 12 hours of pairs), and the format holds one
recording of at most 17.5 minutes.

What this says:

- **Pairs do not scale.** A pair hash has about 20 useful bits, so in a
  big index every lookup returns dozens of candidates. Recall falls from 92%
  to 58%, and the candidate table outgrows the RAM of any ESP32: the
  firmware gives Olaf a 128 KiB heap, and pairs need more than that already
  for a 10-minute reference.
- **The library settings do.** Recall stays at 90 to 92% from 10 minutes
  to 24 hours, with one false alarm at 24 hours, the matcher stays at 59 to
  237 KiB of RAM and needs a fifth of the CPU time of pairs at 12 hours. 12 hours fit
  the 4 MB flash of the cheapest ESP32 modules. With the `packed` feature
  the firmware's heap grows to 192 KiB (the 64 KiB the bootloader leaves is
  added), enough for any index that fits 4 MB of flash (16 hours take
  3.7 MB and 180 KiB); 24 hours needs a bigger flash chip and more RAM than
  a classic ESP32 has free.
- **Every kind of damage gains.** At 12 hours (library against pairs):
  clean 96.7% against 90.0%, white noise at 0 dB SNR 93.3% against 60.0%,
  speech at 5 dB 90.0% against 78.3%, the speaker in a reverberant room
  83.3% against 46.7%. The right answer comes after 2.8 s of clean audio
  (median) and 4.5 s through the room. Most remaining misses are near-silent passages (one
  recording is mostly silence after 20 seconds) and the room.
- **Precision is the cost at 24 hours**: 2.5% of clips there name a wrong
  recording, the distractors being speed-changed copies of the right one,
  and one of the 192 clips of unknown music matches. Up to 12 hours it is
  0 to 0.3%, with no false alarms.

The RAM figures already include the chunked candidate table. Before it, the
same runs peaked at 1.6 to 1.8 times as much (1.3 MB for pairs at 12 hours,
211 KiB for 10 minutes).

## How the settings were chosen

A greedy hill climb on the 12-hour index, one change at a time, keeping a
change when recall rose without false alarms and within the RAM and flash
budget (12 hours in 4 MB):

| Step | Recall | False alarms | RAM | Flash |
|---|---:|---:|---:|---:|
| Upstream ESP32 settings (pairs) | 72.5% | 0 | 1.3 MB | 2.4 MB |
| Triplets (`number_of_eps_per_fp` 3) | 81.4% | 0 | 211 KiB | |
| + 60 fingerprints per frame, time span 33 hops (the desktop's) | 92.8% | 1.6% | 680 KiB | 6 MB |
| + at least 5 matching fingerprints | 91.9% | 0 | 680 KiB | |
| + candidates kept 4 s instead of 9, search range 3 | 89.2% | 0 | 159 KiB | |
| + index keeps 20 fingerprints per frame (queries 60) | 85.3% | 0 | 109 KiB | 3.1 MB |
| *(benchmark fixed to frame audio as `olaf_pack` does)* | 84.7% | 0 | 109 KiB | 3.1 MB |
| + votes of adjacent offset bins count together | 85.3% | 0 | 109 KiB | 3.1 MB |
| + queries pick peaks with a narrower time filter (10 hops, index 12) | 86.7% | 0 | 131 KiB | 3.1 MB |
| + peaks only up to 3.5 kHz | 79.4% | 0 | 97 KiB | 1.5 MB |
| + index keeps 40 fingerprints per frame | 90.0% | 0 | 140 KiB | 2.9 MB |
| + queries keep 90 fingerprints per frame | 92.2% | 0 | 209 KiB | 2.9 MB |
| + candidate table grows at one bucket per candidate, not three | 92.2% | 0 | 152 KiB | 2.9 MB |

Limiting peaks to 3.5 kHz looks like a loss on its own, but it halves the
index: the flash it frees buys more fingerprints per frame, all of them in
the band that small speakers and MEMS microphones share. Tried and not
kept: denser peaks for the index too (more flash for the same recall),
lower cut-offs (2.9 kHz, a 220 Hz floor), a match count of 4 or a search
range of 4 (false alarms), longer time spans (more flash), more triplets
per anchor (a third more CPU for half a point), a lower peak threshold (a
false alarm). Beyond 90 per frame, queries do not find more fingerprints.

## Running it

```bash
rust/bench/fetch_corpus.sh
cd rust/bench/embedded && cargo build --release
target/release/olaf-embedded-bench ../corpus/raw 12            # upstream settings, 12 h index
target/release/olaf-embedded-bench ../corpus/raw 12 library    # library settings
target/release/olaf-embedded-bench ../corpus/raw 12 eps=3 range=2 store_fps=30
target/release/olaf-embedded-bench ../corpus/raw 12 library clip=clip.raw   # one clip of your own
```

The keys after the hours override settings (see `apply` in
[src/main.rs](src/main.rs)). `CLIP=5` changes the clip length. A 12-hour run
takes about a minute on four cores. A recording of your own joins the index
when you put it in `../corpus/raw`, and `clip=` prints what the listener makes
of one clip (both 32-bit float, mono, 16 kHz).

Caveats: the corpus is small (16 recordings, 12 minutes), so distractors are
transformed copies of the indexed music, and each clip is about 0.3% of
recall. The microphone is simulated, and the RAM is measured on the desktop
build; a board test is still to do.
