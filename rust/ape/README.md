# Portable binary (olaf.com)

The Rust `olaf` as upstream ships its Zig CLI in [targets/ape](../../targets/ape):
one `olaf.com` that runs on Linux, macOS, Windows, FreeBSD, OpenBSD and
NetBSD. It is upstream's Cosmopolitan launcher, unchanged
(`targets/ape/launcher.c` and `package.py`), carrying a native build of
[rust/cli](../cli) for each system and CPU upstream carries:

| Payload | Rust target |
| --- | --- |
| linux-x86_64, linux-aarch64 | `*-unknown-linux-musl` (static) |
| macos-x86_64, macos-aarch64 | `*-apple-darwin` |
| windows-x86_64 | `x86_64-pc-windows-gnu` |
| freebsd-x86_64, freebsd-aarch64 | `*-unknown-freebsd` |
| openbsd-x86_64 | `x86_64-unknown-openbsd` |
| netbsd-x86_64 | `x86_64-unknown-netbsd` |

The launcher picks the payload for the running system, checks its SHA-256,
caches it in `~/.olaf-ape/` and runs it with `OLAF_APE_PATH` pointing at
`olaf.com`, exactly as upstream's does. See upstream's README for how the
launcher and the OpenBSD shell bootstrap work.

## Build

Needs Zig 0.17.1 and [cosmocc 4.0.2](https://cosmo.zip/pub/cosmocc/cosmocc-4.0.2.zip)
on PATH, and [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild),
which compiles and links each target (Rust, FFmpeg, LMDB) with Zig's C
toolchain:

```bash
cargo install --locked cargo-zigbuild@0.25.0
rust/ape/build.sh out
HOME=/tmp/olaf-home out/olaf.com help
```

`payloads.txt` lists the payloads in upstream's order. ARM64 FreeBSD and
OpenBSD come without a ready-made Rust standard library, so theirs is built
from source (`build-std`). `payloads.sh <folder> [name ...]` installs the
missing Rust targets and builds only the named payloads; `build.sh out <folder>`
packs payloads that are already built. CI builds them in three groups side by
side, each from a checkout with only the files it names, and keeps the result
until one of those files changes. Zig's own cache isn't kept: at over 250 MB
a run it pushed the finished builds out of the 10 GB GitHub allows.

## Checks

- `rust/bench/ape_check.sh out/olaf.com [upstream olaf.com]`: the launcher
  checks of upstream's `smoke.sh` (one cached payload after parallel first
  runs, reuse, repair of a damaged cache, a configuration beside `olaf.com`,
  exit status 2 for an unknown command), the cached payload against the
  archive, every recorded CLI case (`rust/cli-cases`) through the launcher,
  and the payload list against upstream's.
- `rust/bench/ape_compare.sh out/olaf.com <upstream olaf.com> rust/fixtures`:
  the same session through both files on the machine at hand. CI runs it on
  Linux x86-64 and ARM64, macOS ARM64 and x86-64 and Windows, and runs
  upstream's OpenBSD 7.8 and 8.0 checks.

Upstream's `ape-core` (the C library and raw-audio CLI built by cosmocc) has
no Rust counterpart: Rust has no Cosmopolitan target. The raw-audio CLI of
this port is `olaf_rs` (rust/olaf).
