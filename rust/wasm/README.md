# olaf.wasm in Rust

The browser module of upstream's `targets/wasm` (`src/olaf_wasm.c`), built
from the `no_std` build of the `olaf` crate. It has the same exports and
imports as the C module, so `targets/wasm/js/olaf_wasm.js`, the demo pages
and `targets/wasm/olaf_wasm_test.mjs` use it unchanged.

| Export | Does |
|---|---|
| `memory`, `_initialize`, `malloc`, `free` | what the loader expects of a WASI reactor |
| `olaf_wasm_set_visualize(on)` | turns the spectrum and event point callbacks on or off |
| `olaf_wasm_describe(out)` | writes sample rate, block size, step size and event point latency |
| `olaf_fingerprint_match(samples, count)` | feeds mono 16 kHz audio, returns the audio block index |

It imports `env.olaf_fp_matcher_callback`, `env.olaf_spectrum_callback` and
`env.olaf_event_point_callback`, and none of the WASI calls the C library
makes. The reference it matches against is the one upstream compiles in,
`src/olaf_fp_ref_mem.h`; set `OLAF_FP_REF_MEM` to the path of another header
(as `olaf_mem store` prints it) to compile in that one.

## Building

```
cd rust/wasm
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/olaf_wasm.wasm ../../targets/wasm/js/olaf.wasm
```

The toolchain and the `wasm32-unknown-unknown` target are pinned in
`rust-toolchain.toml`. Then serve the repository root and open
`targets/wasm/basic.html`, or run `node targets/wasm/olaf_wasm_test.mjs`.

`rust/wasm/build_site.sh OUT_DIR` puts the pages of `targets/wasm` together with
the Rust modules (this one, `rust/wasm-live`, `rust/wasm-next` and `rust/wasm-inspector`). `rust/wasm/deploy_site.sh`
builds it into `rust/wasm/site` and deploys it with wrangler to the Cloudflare
Worker in `wrangler.jsonc`, served at https://olaf.cashil.dev/
(`--dry-run` checks it without deploying).
The site's `olaf.wasm` has its own built-in recording, Brahms's Hungarian Dance
No. 5 (`targets/wasm/listen`, public domain), compiled in with `OLAF_FP_REF_MEM`.
`targets/wasm/match_tracker_test.mjs` checks how well the Listen and spectrogram
pages follow it (`js/match_tracker.js`) on the module's own match reports.
The Listen page starts with `olaf-live.wasm` ([`rust/wasm-live`](../wasm-live)), which
answers sooner than the exact port. It can also run `olaf-next.wasm` (`rust/wasm-next`), on its own or
side by side with this module on the same microphone input. It takes the olaf
crate from the experimental `olaf-rs-v0.2.0-next.1` pre-release, so olaf-next
stays off master, and matches against that release's packed index of the same
recording (`targets/wasm/listen/reference-next.olafpk`).
`node targets/wasm/olaf_next_test.ts olaf-next.wasm` checks that it recognises
the recording through noise.

## Checking it against C

`rust/bench/wasm_check.sh` builds the C module with
`rust/wasm/build_c_wasm.sh` (zig 0.17, the sources and flags of
`zig build web`) and the Rust module, each with three references, and runs
`compare.mjs` over the corpus (`rust/bench/fetch_corpus.sh`), excerpts,
upstream's query excerpt, silence and noise, fed in pieces of several sizes.
Every match, spectrum and event point callback must have the same values in
the same order, and every call the same block index. Then upstream's test
runs on the Rust module.

The C module is built without SIMD: zig's default wasm32 CPU has no
`simd128`, so PFFFT takes its scalar path. The Rust module uses the same
scalar PFFFT on wasm32, since the 4-lane path rounds differently.

Zig's libc `qsort` is an unstable pattern-defeating quicksort
(`std.sort.pdqContext`), not glibc's stable merge sort. The C code sorts
event points by time and results by match count, both with ties, so on
wasm32 the Rust port sorts with a port of Zig's sort
(`rust/olaf/src/zig_sort.rs`) where C calls `qsort`.
