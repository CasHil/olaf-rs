# An ESP32 can now recognise 12 hours of music, not one song

Olaf was made to be *overly lightweight*: the same fingerprinting on a
desktop, in a browser and on a microcontroller such as the ESP32. Upstream's
ESP32 build holds one recording of at most 17.5 minutes. This page tells
what we tried in December 2026 to push that goal further, what worked, what
didn't, and what each attempt measured.

**In one sentence:** on an ESP32-sized budget, the Rust port now finds 92%
of noisy 10-second clips in 12 hours of music, where upstream's settings
find 73%, and it got there mostly by spending bits where a small
microphone can hear them.

How it was measured: [`rust/bench/embedded`](bench/embedded/README.md)
plays 360 clips of 10 seconds (clean, with noise, with speech, through a
small speaker in a room) against an index of 12 recordings padded to the
size shown, and 192 clips of 4 recordings that are not in the index, which
must not match. Recall is the share of clips named correctly; a false alarm
is an unknown clip that matched anything. The figures are drawn by
[`make_figures.py`](bench/experiments/make_figures.py). Orange always means
what we kept, grey means upstream or not kept.

## 1. Upstream's ESP32 settings can't hold a library

![Pairs lose recall and outgrow the RAM as the index grows; the library settings stay flat](bench/experiments/figures/2-pairs-vs-library.svg)

Upstream fingerprints pairs of spectral peaks. A pair hash has about 20
useful bits, so in a large index every lookup drowns in look-alikes:
recall falls from 92% to 58%, and the matcher's table of candidates grows
past any ESP32's RAM. Fingerprinting three peaks at a time (triplets, as
Olaf's desktop mode does) gives 34 bits, and recall stays near 92% up to 16
hours. At 24 hours the library needs 237 KiB, more than the 192 KiB heap,
and more flash than a 4 MB board has, so 16 hours is the practical limit.

To store many recordings at all, the port got a packed index: sorted keys,
Rice-coded, 3 to 4.5 bytes per fingerprint instead of 8, for one recording
exactly what upstream's index returns.

## 2. How recall got from 73% to 92%

![Recall climbed from 73% to 92%; each dip bought fewer false alarms, RAM or flash](bench/experiments/figures/1-the-climb.svg)

A greedy climb: one change at a time, kept if recall rose without false
alarms and the result still fit the device. Three moves did most of the work:

- **Triplets instead of pairs** (+9 points): more bits per fingerprint,
  fewer false candidates.
- **Peaks only up to 3.5 kHz**, then spend the flash it frees. On its own
  it cost 7 points, but it halved the index, and the freed flash bought
  twice as many fingerprints in the band that small speakers and MEMS
  microphones share. Net: +3 points and less flash.
- **Dense queries against a leaner index.** The microphone side can afford
  90 fingerprints per frame; the index keeps 40. That got 92%, and a
  candidate table with fewer empty buckets brought the RAM back from 209 to
  152 KiB.

## 3. What didn't work: more matches came with false alarms

![Most ideas that found more clips also matched music that is not in the index](bench/experiments/figures/3-what-did-not-work.svg)

From the final settings, 14 more changes were measured. The ones that
found more clips did it by accepting weaker evidence (fewer matching
fingerprints, coarser hashes), and that also lets unknown music through.
The rest lost recall. The closest call was a search range of 2: half a
point of recall for 13% less CPU. The climb stops here: in this format,
the settings are at a plateau.

## 4. The index format has one free bit

![Only one bit of the index was free: storing time in steps of two hops](bench/experiments/figures/4-index-format.svg)

Changing how the index stores fingerprints is a step away from Olaf's
format, so it lives in a separate pre-release (olaf-next, `olaf-rs-v0.2.0-next.1`),
not in the exact releases. Storing each fingerprint's time in steps of two
hops (32 ms) saves 3% of flash at the same recall. Coarser time costs
recall. Dropping hash bits saves as much flash, but every bit dropped
multiplies the false alarms: the index is already close to what its bits
can say.

## 5. olaf-next: a day of music on a 4 MB board

This is about the pre-release of December 2026. The crate that has the name now,
[`rust/olaf-next`](olaf-next), works differently.

![24 hours of music fit a 4 MB ESP32 best when the index keeps each hash once and matches on less evidence](bench/experiments/figures/6-a-day-on-a-board.svg)

Once the fingerprint method could change too (olaf-next only), three ideas
were measured:

- **Leave out hashes the index stores more than 3 times** (kept). A hash
  that many recordings share matches all of them at once, so it fills the
  matcher's table and says little. At 12 hours: 13% less flash (with time
  in steps of two), 103 instead of 152 KiB of RAM, half a point of recall
  on the tuning clips and none on the held-out ones. At 24 hours it is
  what keeps the matcher well inside the heap.
- **Keep only fingerprints that survive noise** (not kept). The packer
  fingerprints two damaged copies of each recording (noise, a narrow band)
  and keeps the fingerprints that come out again. At the same flash it
  gained 3 points on the tuning clips but lost 2 on the held-out ones: the
  gain does not generalise well enough to justify a slower packer.
- **Even out the spectrum before picking peaks** (not kept). Dividing each
  frequency by its running average helps the small-speaker clips (83% to
  87%), but it lifts noise in quiet bands too: overall recall fell to
  89-91% at the same flash, and to 65% with full whitening.

Then the settings were tuned again on top of that:

- **Keep each hash once, and match on 3 fingerprints instead of 5** (kept
  as `olaf_pack store --compact`). Without look-alike hashes, a match
  count of 4 or even 3 no longer brings false alarms, so the evidence a
  match needs can drop. At 12 hours: 1.70 MB and 75 KiB for 90.3% recall
  (held-out 87.5%), against 2.48 MB, 103 KiB and 91.7% (89.7%). At 24
  hours it is the best fit for a 4 MB board: 2.42 MB, 70 KiB, 85.8%
  (83.9%), no false alarms.
- Stored hashes over 2 times with a match count of 4: 2.26 MB, 87 KiB,
  91.9% but 89.2% held-out. Not better than either mode.
- Search range 4, keeping candidates 5 s, time span 45 and spending the
  freed flash on more fingerprints: no gain.
- In compact mode, more query fingerprints (120 or 150 a block), peak
  reuse, the gap between answers and more index fingerprints: no gain.
  120 answered 0.8 s sooner on the tuning clips, but not on held-out clips
  or at 24 hours. A match count of 2 found 1 point more and raised 13
  false alarms in 192 clips.

Lesson: a 4 MB board holds a day of music only by storing less, and what
to leave out is the hashes that are common, not the ones that look
fragile. Once they are gone, a match needs less evidence.

## 6. Speed: removing work beat compiler tricks

![Removing work made the engine faster than C; compiler tricks gave a few percent and cost portability](bench/experiments/figures/5-speed.svg)

The rule here was stricter: the output must stay byte for byte the same as
C's. The big win was doing less: no copies of columns, stopping a scan at
the first larger value, caching lookups, no allocation per FFT. That took
the engine from 0.68x to 0.54x of C's time. Compiling the same code for
AVX2 and choosing it at run time gave 8% more. Every other trick gave a
few percent at best and either broke older CPUs, needed a nightly
compiler, or changed the output.

## What we learned

1. **Bits per fingerprint decide whether a library fits.** Pairs work for
   one song; triplets for hours.
2. **Put the budget where the microphone hears.** Cutting the band lost
   7 points alone and won back 10 once the flash it freed was spent.
3. **The query and the index don't have to match.** A dense query against
   a lean index gets most of the recall of a dense index.
4. **The false alarm is the wall.** Almost every rejected idea found more
   clips by trusting weaker evidence.
5. **Check the device, not just the benchmark.** The bench measured RAM,
   but only comparing it with the firmware's 128 KiB heap showed the
   12-hour library didn't fit (fixed: 192 KiB).
6. **To store less, leave out what is common.** Hashes many recordings
   share cost RAM and say little; fingerprints that merely look fragile
   were not worth predicting.
7. **For speed, remove work first.** Compiler flags are the last few
   percent, and they cost portability.

## Every experiment

The full list, for looking something up. "Kept" follows two rules: in
exact mode (everything upstream has) the output must stay byte for byte
the same as C; in library mode (`Config::esp_32_library`, not in upstream)
recall must rise with no false alarms and within the device's RAM and
flash.

### Speed, same output (PRs 23 and 25)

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

### Gabor presets, same output (hill climb of 29 December 2026)

One change at a time, scored by `node rust/bench/climb.ts OLD_DIR NEW_DIR`:
instructions counted by callgrind, which don't vary between runs, then time
against the noise of the old build timed twice. A change stayed if both halves
of the corpus, the one it was tuned on and the held-out one, needed at least 2%
less work with the same output and the FFT engine lost nothing.

| Tried | Instructions, `gabor-triplet` / `robust` | Kept |
|---|---|---|
| Skip the bands above 4 kHz and the block margins, which nothing reads | -41% / -38% | yes |
| Inverse FFT reads its input and writes its output without two extra copies | -7% / -6% | yes |
| Look up each band's time step once instead of every frame | -6% / -5% | yes |
| Input check and frequency maximum in loops that vectorize | -6% / -6% | yes |
| Reserve each band's coefficients once per block | -0.4% / -0.1% | no |
| Real inverse FFT without its copies | -0.7% / -0.7% | no |
| All four together | -52% / -48%, time 0.55-0.60x / 0.50x | yes |

### Embedded: many recordings on an ESP32 (PR 24)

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

### Library mode tuning (PR 26)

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

  index drowns each lookup in collisions. Triplets (34 bits) fix that.

### Index format (olaf-next pre-release)

| Tried | Flash (12 h) | Recall | False alarms | Kept |
|---|---:|---:|---:|---|
| Lossless (exact releases) | 2.85 MB | 92.2% (held-out 89.7%) | 0 | baseline |
| Time in steps of 2 hops | 2.77 MB | 92.2% (held-out 89.7%) | 0 | yes, in olaf-next |
| Steps of 4 hops | 2.69 MB | 91.4% (held-out 89.4%) | 0 | no |
| Steps of 8 hops | 2.60 MB | 89.7% | 0 | no |
| Drop 1, 2, 3 or 4 low hash bits | 2.77 to 2.52 MB | 92.2 to 92.5% | 1, 3, 6, 19 | no |
| Steps of 2, spending the saved flash on more index fingerprints | 2.89 to 3.05 MB | 91.9 to 92.2% | 0 | no gain |
| Steps of 2, and hashes stored over 3 times left out | 2.48 MB | 91.7% (held-out 89.7%), 103 KiB RAM | 0 | yes, in olaf-next |
| The same, hashes stored over 1, 2, 4, 6 or 10 times left out | 1.70 to 2.75 MB | 88.6 to 92.2%, 75 to 146 KiB | 0 | 3 is the knee |
| Only noise-proof fingerprints (2 damaged copies), 12 h | 1.30 to 2.91 MB | 87.8 to 91.7% | 0 to 1 | no: +3 points at equal flash on tuning clips, -2 held-out |
| Whitened spectrum (running average, power 0.3 to 1) | 2.81 to 4.56 MB | 54.7 to 90.8%, speaker case up to 86.7% | 0 | no |
| Compact: each hash once, match count 3, 12 h | 1.70 MB | 90.3% (held-out 87.5%), 75 KiB RAM | 0 | yes, `--compact` in olaf-next |
| Compact, 24 h | 2.42 MB | 85.8% (held-out 83.9%), 70 KiB RAM | 0 | yes |
| Hashes over 2 left out, match count 4, 12 h | 2.26 MB | 91.9% (held-out 89.2%), 87 KiB | 0 | no |
| Compact plus 120 or 150 query fingerprints, peak reuse 2 or 4, answer gap 0 to 3 s, 60 index fingerprints | 1.70 to 1.90 MB | 87.8 to 90.6% (held-out 87.8%) | 0 to 2 | no |
| Compact, match count 2 | 1.70 MB | 91.4% | 13 | no |
| 24 h: lossless / 20 per frame / over-3 left out / plus noise-proof | 5.65 / 2.98 / 2.99 / 2.50 MB | 90.0 / 82.5 / 83.1 / 85.3% (held-out 88.1 / 81.4 / 81.9 / 79.7%) | 0 | over-3 left out |
