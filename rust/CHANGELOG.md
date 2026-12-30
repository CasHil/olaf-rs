# olaf-rs changelog

Releases of the Rust port. Tags are `olaf-rs-v<version>`; upstream Olaf's
own `v*` tags and CHANGELOG.md are left alone.

## Unreleased

- `olaf::live` and `olaf-live.wasm` (`rust/wasm-live`): a matcher for one
  recording that reports as soon as the evidence allows. On the demo site's
  Listen page the first match comes 0.32 s after the click, was 4.9 s, and
  Olaf adds 0.8 MiB to the browser's memory, was 9.7 MiB
  ([how it was measured](https://github.com/CasHil/olaf-rs/blob/master/rust/wasm-live/README.md)).
  `Listener` and `olaf.wasm` still follow the C code exactly.
- The browser pages resample with 60 lines of their own JavaScript instead
  of a 2 MB build of libsamplerate.

## 0.2.0

Faster, with the same output byte for byte (every comparison suite against
the C and Zig builds passes unchanged):

- The fingerprinting engine needs about a fifth less time: the peak picker
  compares eight bins per SSE instruction and stops scanning a column at the
  first larger value, the max filter's NaN scan vectorizes and its lookups
  are cached, and the FFT window slides without moving samples. On one core
  `olaf_rs` now takes 0.54× `olaf_c`'s time (was 0.68×).
- The Gabor presets went from 4–7% slower than C to 17–25% faster: no
  allocation per inverse FFT, kernel products that vectorize, and
  coefficient storage reused between blocks.
- `olaf.wasm` is built with `opt-level = 3`, which with LTO is both smaller
  (152 KB, was 177 KB) and faster: 0.91× the C module's time (was 1.10×).
- On x86-64 CPUs with AVX2, the peak picker and the spectrum switch at run
  time to a copy compiled for AVX2 (eight-lane loops, the same IEEE
  operations): about 8% less CPU time, same bits. Other CPUs keep the
  baseline code.
- The browser modules are shrunk with Binaryen's `wasm-opt -Oz`
  (`rust/wasm/build.sh`): `olaf.wasm` 116 KB (was 152 KB), and slightly
  faster; the inspector 221 KB (was 244 KB). The comparison jobs check the
  shrunk modules.

Beyond upstream, toward Olaf's embedded goal
([measurements](https://github.com/CasHil/olaf-rs/blob/master/rust/bench/embedded/README.md)):

- `olaf::packed` and `olaf_pack`: an index of many recordings for
  microcontrollers, 3 to 4.5 bytes per fingerprint instead of 8. For one
  recording it returns exactly what upstream's in-memory index returns. The
  ESP32 firmware uses it with the `packed` feature.
- `Config::esp_32_library`: triplet settings for big indexes, with peaks up
  to 3.5 kHz, a denser index than query, and one matching extension
  (`Config::ext.merge_adjacent_offsets`, off by default: votes of adjacent
  time offsets count together) and a leaner candidate table
  (`Config::ext.lean_candidate_table`). On 12 hours of music: 92% of noisy
  10-second clips found against 73% with upstream's ESP32 settings, no false
  alarms, a fifth of the RAM and of the CPU time, 2.9 MB of flash.
- The ESP32 firmware's `packed` build adds the 64 KiB the bootloader leaves
  to the heap (192 KiB), for a library's candidates.
- The matcher's candidate table needs about half the RAM, with the same
  output.
- `rust/bench/embedded`: the recognition benchmark behind these numbers.

## 0.1.0

First release. A Rust port of all of upstream Olaf as of commit `a2238e7`
(4.1.2), checked byte for byte against the original builds
(see [PARITY.md](https://github.com/CasHil/olaf-rs/blob/master/rust/PARITY.md)):

- `olaf`, the desktop CLI: every command (store, query, print, has, delete,
  dedup, stats, cache, store_cached, clear, config, to_raw, to_wav), all five
  presets including the Gabor ones, the REST server and load balancer with
  http and https, the web pages and the terminal browser. Audio is decoded by
  the same vendored FFmpeg.
- `olaf_rs` and `olaf_mem`, drop-ins for `olaf_c` and `make mem`.
- `olaf.wasm` and the offline inspector module, with the same exports.
- ESP32 and ESP32-C3 firmware (matcher and Wi-Fi microphone). The classic
  ESP32 and Wi-Fi builds are not yet tested on a real board.
- `libolaf.so` for the Python wrapper.
- The Docker image layout and the portable `olaf.com`.

Assets: `olaf_cli-cosmopolitan.tar.gz` (`olaf.com`, for Linux, macOS,
Windows and the BSDs, with the licences), `olaf_cli-openbsd-x86_64.tar.gz`,
`olaf.wasm` and `olaf_inspector.wasm`.
