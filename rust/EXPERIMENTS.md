# What we tried, and what it did

A plain log of the experiments behind olaf-rs's speed and embedded work
(December 2026), kept so the next attempt starts from what is known. Each
line says what was tried, what it measured, and whether it stayed.

Two rules decided "kept":

- **Exact mode** (everything upstream has): output must stay byte for byte
  the same as C. Only speed or size can change.
- **Library mode** (`Config::esp_32_library`, opt-in, not in upstream): recall
  may change, but a change stays only if recall rises without false alarms
  and within the RAM and flash budget, on `rust/bench/embedded`.

Numbers: CPU time is measured on one x86-64 core (valgrind instruction
counts where wall time was too noisy). Recall is the share of 360 noisy
10-second clips that the 12-hour library index names correctly.

## Speed, same output (PRs 23 and 25)

| Tried | Result | Kept |
|---|---|---|
| Branchless NaN/-0 scan in the max filter | faster, same bits | yes |
| SSE movemask peak mask (x86 only) | faster | yes |
| Portable 4-lane SIMD for the peak mask | slow on wasm at `opt-level = "s"` | no |
| Skip the sign fix-up when the input has no NaN/-0 | faster | yes |
| Time-max without a column copy, with early exit | faster | yes |
| Cached perceptual lookups; sliding FFT window buffer | faster | yes |
| Engine total | 4.30G to 3.11G instructions, 0.54x C time | yes |
| Gabor: no Vec per inverse FFT, vectorizable kernel loops, reused coefficients | 4-7% slower than C to 17-25% faster | yes |
| wasm at `opt-level = 3` with LTO instead of `"s"` | smaller (152 vs 177 KB) and faster | yes |
| `wasm-opt -Oz` | olaf.wasm 152 to 116 KB, inspector 244 to 221 KB | yes |
| Run-time AVX2 dispatch of peak picking and spectrum | 0.92x time, same bits | yes |
| FMA | changes the bits | no |
| AVX without run-time dispatch | breaks older CPUs | no |
| wasm simd128 | C's wasm build is scalar, so bits differ | no |
| `target-cpu=x86-64-v3` | 0.93x, but not portable | no |
| PGO | 0.98x | no |
| PGO plus v3 | 0.89x, not portable | no |
| BOLT | 0.98x | no |
| Gabor with AVX2 | 0.98x | no |
| `build-std` with `panic=immediate-abort` | engine 636 to 327 KB, but needs nightly | no (stable builds only) |
| A faster PFFFT `radf4` | already matches C's instruction count | nothing to gain |

Lesson: the big wins were removing work (allocations, copies, scans of
values that cannot matter). Compiler tricks gave a few percent at most, and
mostly cost portability or exactness.

## Embedded: many recordings on an ESP32 (PR 24)

Upstream's ESP32 build holds one recording of at most 17.5 minutes, at
8 bytes per fingerprint.

| Tried | Result | Kept |
|---|---|---|
| Packed index: Rice-coded sorted keys in blocks of 64 | 3 to 4.5 B per fingerprint, any number of recordings, lossless | yes (`olaf::packed`) |
| Candidate table in fixed 64-node chunks, key split in halves | about half the matcher RAM, same output | yes |
| Upstream pair settings on a big index | recall 92% (10 min) down to 58% (24 h), RAM 134 to 881 KiB | baseline only |
| Triplets instead of pairs | 72.5% to 81.4%, RAM 1.3 MB to 211 KiB | yes |
| 60 fingerprints per frame, time span 33 hops | 92.8%, but false alarms and 680 KiB | partly |
| At least 5 matching fingerprints | 91.9%, no false alarms | yes |
| Candidates kept 4 s instead of 9, search range 3 | 89.2%, RAM down to 159 KiB | yes |
| Index keeps 20 fingerprints per frame, queries 60 | 85.3%, 109 KiB, 3.1 MB | yes |

## Library mode tuning (PR 26)

| Tried | Result | Kept |
|---|---|---|
| Votes of adjacent time offsets count together | +0.6 points | yes (`ext.merge_adjacent_offsets`) |
| Queries pick peaks with a time filter of 10 (index 12) | +1.4 points | yes |
| Peaks only up to 3.5 kHz | -7 points alone, but halves the index | yes, with the next line |
| Index keeps 40 fingerprints per frame | 90.0%, 2.9 MB | yes |
| Queries keep 90 fingerprints per frame | 92.2%, speaker in a room 75% to 83%, but 209 KiB | yes, with the next line |
| Candidate table grows at 1 bucket per entry instead of 3 | 209 to 152 KiB, same recall | yes (`ext.lean_candidate_table`) |
| Firmware heap 128 KiB | too small for a 12-hour library (about 150 KiB) | raised to 192 KiB |
| Match count 4 | +0.3 points, 3 false alarms | no |
| Search range 4 | false alarms | no |
| Search range 2 | -0.5 points, 13% less CPU | no (close call) |
| Time span 25 or 45 hops | less recall, or more flash | no |
| Keep candidates 3 s, 5 s or 6 s | less recall, or more RAM | no |
| Frequency span 64, 80 or 96 bins | smaller index, but less recall or false alarms | no |
| Minimum frequency distance 3, minimum time distance 2 | less recall | no |
| Peak threshold 20 | +1.9 points, a false alarm and 208 KiB | no |
| Peak threshold 25 or 40 | less recall | no |
| 6 or 8 triplets per anchor in queries | +0.3 points for a third more CPU | no |
| 3 triplets per anchor in the index | same recall, slower answers | no |
| Index keeps 30, 35 or 45 fingerprints per frame | less recall, or false alarms | no |
| Cut-offs at 3.0 or 4.7 kHz, a floor of 220 or 310 Hz | less recall | no |
| Denser peaks in the index | more flash for the same recall | no |
| Lower peak magnitude floor, more event points, more uses per peak | no real change | no |
| More database collisions per lookup | no change | no |

Lessons:

- **Pairs do not scale.** A pair hash has about 20 useful bits, so a big
  index drowns each lookup in collisions. Triplets (34 bits) fix that.
- **Spend flash where the microphone hears.** Dropping peaks above 3.5 kHz
  lost recall on its own, but the flash it saved bought more fingerprints
  in the band that small speakers and MEMS microphones share.
- **The query and the index can differ.** A dense query against a leaner
  index gives most of the recall of a dense index, at a fraction of the flash.
- **RAM is the candidate table.** Every RAM win came from holding fewer or
  smaller candidates, not from the signal path.
- **The false alarm is the wall.** Most rejected changes found more clips,
  but they also matched music that is not in the index.
- **Check the device budget, not only the benchmark.** The bench measured
  RAM, but only comparing it with the firmware's heap showed the 12-hour
  library did not fit.

## Format changes (experimental, branch `olaf-next`)

Changes to how the index stores fingerprints are kept out of the exact
releases, in the `olaf-rs-v0.2.0-next.1` pre-release. Measured on the
12-hour library index (lossless: 2.85 MB, 92.2%, no false alarms):

| Tried | Flash | Recall | False alarms | Kept |
|---|---:|---:|---:|---|
| Hops stored in units of 2 | 2.77 MB (-3%) | 92.2% (held-out 89.7%) | 0 | yes, in next |
| Hops in units of 4 | 2.69 MB (-6%) | 91.4% (held-out 89.4%) | 0 | no |
| Hops in units of 8 | 2.60 MB (-9%) | 89.7% | 0 | no |
| Drop 1 low hash bit | 2.77 MB | 92.2% | 1 | no |
| Drop 2 | 2.69 MB | 92.5% | 3 | no |
| Drop 3 | 2.60 MB | 92.2% | 6 | no |
| Drop 4 | 2.52 MB | 92.2% | 19 | no |
| Units of 2, flash saved spent on more index fingerprints | 2.89 to 3.05 MB | 91.9 to 92.2% | 0 | no gain |

Lesson: the index is already near what its bits can say. The time of each
fingerprint is close to random, so it compresses no further than its
precision; dropping hash bits turns straight into collisions, and those
become false alarms. One bit of time precision was the only free bit.
