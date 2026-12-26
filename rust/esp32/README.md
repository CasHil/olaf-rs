# Olaf on the ESP32, in Rust

The Rust ports of upstream's two Arduino sketches in `targets/ESP32/`, built
with [esp-hal](https://github.com/esp-rs/esp-hal) and the `no_std` build of the
`olaf` crate:

| Program | Port of | What it does |
|---|---|---|
| `firmware/src/bin/matcher.rs` | `esp32_inmp441_olaf` | Matches the INMP441 microphone against a reference compiled into the firmware, prints results on the serial port, blinks the LED while it matches |
| `firmware/src/bin/wifi_mic.rs` | `esp32_inmp441_wifi_mic` | Sends the microphone signal as 32-bit float samples over UDP |
| `firmware/src/bin/selftest.rs` | (none) | The matcher fed from audio compiled into the image, for QEMU or a board without a microphone |
| `firmware/src/bin/soft_float_check.rs` | (none) | Compares the ESP32-C3's float routines with the compiler's |
| `host/sketch_host.c` | `esp32_inmp441_olaf` | The sketch's audio path compiled for a PC, used by `rust/bench/esp32_check.sh` |

Both chips are supported: the original ESP32 (Xtensa, as in the sketches) and
the ESP32-C3 (RISC-V).

## Building

The ESP32 needs Espressif's Rust toolchain, installed with
[espup](https://github.com/esp-rs/espup) and used as `cargo +esp`. The
ESP32-C3 builds with stable Rust (1.100 or newer).

```
cd rust/esp32/firmware

# ESP32
cargo +esp build --release --bin matcher

# ESP32-C3
rustup target add riscv32imc-unknown-none-elf
cargo build --release --target riscv32imc-unknown-none-elf --no-default-features --features esp32c3 --bin matcher
```

`cargo run` with the same arguments flashes the board and opens the serial
monitor through [espflash](https://github.com/esp-rs/espflash).

### The reference

As with the sketch, the reference recording is compiled in. Make a header
with `olaf_mem` (Rust or C) and point `OLAF_FP_REF_MEM` at it:

```
rust/olaf/target/release/olaf_mem store song.raw song > song.h
OLAF_FP_REF_MEM=$PWD/song.h cargo +esp build --release --bin matcher
```

Without it, the firmware uses `src/olaf_fp_ref_mem.h` from this repository.

### Many recordings: the packed index

Upstream's reference holds one recording of at most 17.5 minutes. The
`packed` feature matches against a packed index of any number of
recordings instead (not in upstream Olaf), made by `olaf_pack`:

```
rust/olaf/target/release/olaf_pack store library.olafpk a.raw "Artist - A" b.raw "Artist - B" ...
rust/olaf/target/release/olaf_pack query library.olafpk clip.raw   # the firmware's code path, on the desktop
OLAF_FP_REF_PACK=$PWD/library.olafpk cargo +esp build --release --features packed --bin matcher
```

By default `olaf_pack` uses triplets (`Config::esp_32_library`), which keep
recall and RAM steady as the index grows: 12 hours of music take 2.9 MB of
flash and the matcher about 150 KiB of RAM. `--pairs` keeps upstream's
settings, better for a few minutes of reference. The index records which
settings it was made with and the firmware uses the same.
[`rust/bench/embedded`](../bench/embedded/README.md) has the measurements.
Large indexes need a partition table with a bigger app partition (for
example `espflash flash --partition-table`).

### The Wi-Fi microphone

The sketch has the network in its source; here it is set at build time:

```
OLAF_WIFI_SSID=mynet OLAF_WIFI_PASSWORD=secret OLAF_UDP_TARGET=192.168.88.253:3000 \
  cargo +esp build --release --features wifi --bin wifi_mic
```

On the receiving computer: `nc -l -u 3000 | ffplay -f f32le -ar 16000 -ac 1 -`.

## Wiring

For a first test on real boards, and why the SPH0645 microphone does not
work with this firmware, see [BOARD_TEST.md](BOARD_TEST.md).


| INMP441 | ESP32 | ESP32-C3 |
|---|---|---|
| WS | GPIO25 | GPIO4 |
| SD | GPIO33 | GPIO5 |
| SCK | GPIO32 | GPIO6 |
| L/R | GND | GND |
| LED | GPIO2 | GPIO8 |

The sketch sets the LED to pin 11. On ESP32 modules GPIO11 is wired to the
SPI flash, so the port uses GPIO2, the LED of most development boards.

## Differences from the sketches

- The matcher reads the microphone through DMA, 64 bytes at a time, and
  blinks the LED from the main loop instead of a FreeRTOS task. The audio
  path, gain, block handling and printed output are the sketch's.
- The Wi-Fi microphone gets its address by DHCP and sends from an embassy-net
  UDP socket, through esp-radio, where the sketch uses the Arduino Wi-Fi
  library. The packets carry the same bytes.
- The FFT keeps PFFFT's 4-lane arithmetic, as on desktops. Upstream's ESP32
  build runs PFFFT's scalar path, which rounds slightly differently, so the
  Rust firmware gives the desktop's results, and a reference made on a
  desktop matches the same way on the device.

## Speed

On these chips the crate uses its lean engine (`rust/olaf/build.rs` picks it;
`--features lean` or `soft` does so on a PC, to test it). Its output is the
same, bit for bit:

- `lane_fft.rs` runs PFFFT's four lanes one after the other, which suits 16
  float registers. The order of the additions stays PFFFT's.
- `lean_peaks.rs` keeps the loudest value of every 8 bins and runs the
  maximum filter only where a peak is possible.
- `asm/lane_fft_esp32.S`, written by `asm/generate.ts`, holds the ESP32's
  inner loops.
- `asm/soft_float_riscv32.S` adds and multiplies for the ESP32-C3, which has
  no float unit.

Instructions per second of audio, 12 seconds of `drese-midi` (14 matches):

| | ESP32 | ESP32-C3 |
|---|---:|---:|
| Before | 11.0 million | 134 million |
| Lean engine | **3.2 million** | **62 million** |

Counted in QEMU with `rust/bench/esp32_count.c`, starting up left out. This is
a count of instructions, not time: waits for flash and the float unit are not
in it, and only a board can show them.

## How it was checked

- `rust/bench/esp32_check.sh` compiles the sketch's audio path for the PC
  (`host/sketch_host.c` with upstream's C core) and compares it with
  `rust/nostd-check listen`, the same loop on the `no_std` Rust crate. Every
  corpus track, whole and as an excerpt, against five references: 160 cases,
  all identical, including diagnostics.
- `CHIP=esp32 rust/bench/esp32_qemu_check.sh` (or `CHIP=esp32c3`) runs the
  `selftest` firmware in
  [Espressif's QEMU](https://github.com/espressif/qemu) and compares the
  serial output with the host: identical for ten seconds of every corpus
  track on both chips, and against a packed index of all of them
  (`LIBRARY=1`). QEMU starts as revision 0 of the ESP32, which the bootloader
  refuses; the script gives it the eFuses of revision 3. The matcher peaks at
  about 80 KB of heap; the firmware reserves 128 KB, plus 64 KB with the
  `packed` feature for a library's candidates.
- QEMU shows that the results are right, not how long they take: neither chip
  has run on a real board yet.
- The Wi-Fi microphone builds for both chips. QEMU has no Wi-Fi, so it needs
  a board too.
