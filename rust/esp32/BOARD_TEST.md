# Testing the firmware on real boards

The ESP32 firmware has only run in an emulator (ESP32-C3) or not at all
(classic ESP32, Wi-Fi). This is the checklist for the first test on real
hardware: an **ESP32-DevKitC-32E** (classic ESP32, Xtensa) and an
**ESP32-C3-DevKitM-1** (RISC-V).

## Which microphone

Use an **INMP441** breakout, the microphone upstream's sketches and this
firmware are written for. Breakouts cost a few dollars and are sold by many
shops, often in packs of two or three, which covers both boards.

The **SPH0645LM4H** (Adafruit 3421) does not work with this firmware as it
is:

- It needs a bit clock of 1.024 to 4.096 MHz with 64 clocks per frame
  (32-bit slots). The firmware reads 16-bit slots at 16 kHz, so the clock is
  far below that minimum and the microphone stays silent.
- On the classic ESP32 it changes its data on the clock edge the ESP32
  samples on, so every sample arrives shifted by one bit (the sign bit is
  lost) unless the I2S timing registers are adjusted by hand.
- It gives 18 bits, MSB first, in a 32-bit slot, so the sample conversion
  differs too.

Supporting it would mean a firmware option with 32-bit slots, a different
sample conversion and, on the classic ESP32, a register tweak that can only
be checked on hardware. The INMP441 needs none of that.

## Wiring (INMP441)

| INMP441 | ESP32-DevKitC-32E | ESP32-C3-DevKitM-1 |
|---|---|---|
| VDD | 3V3 | 3V3 |
| GND | GND | GND |
| L/R | GND (left channel) | GND |
| WS | GPIO25 | GPIO4 |
| SCK | GPIO32 | GPIO6 |
| SD | GPIO33 | GPIO5 |

Keep the wires short (under 10 cm). Neither board has a plain LED where the
firmware blinks it: the DevKitC-32E has only a power LED, and the C3's
LED on GPIO8 is an addressable RGB LED that a plain pin toggle does not
light. Watch the serial output instead.

## Software

```bash
cargo install espflash espup
espup install                     # the Xtensa toolchain, used as `cargo +esp`
rustup toolchain install 1.100 --target riscv32imc-unknown-none-elf   # for the C3
cd rust/esp32/firmware
```

Commands below are for the C3; for the DevKitC-32E replace
`cargo +1.100 ... --target riscv32imc-unknown-none-elf --no-default-features --features esp32c3`
with `cargo +esp`.

## Tests, in order

Each step needs only what the step before it showed working.

### 1. Board and toolchain, without the microphone

The selftest runs the matcher on audio compiled into the image:

```bash
ffmpeg -i song.mp3 -ss 30 -t 10 -ac 1 -ar 16000 -f s16le -af volume=0.025 clip.s16
OLAF_SELFTEST_AUDIO=$PWD/clip.s16 cargo +1.100 run --release \
  --target riscv32imc-unknown-none-elf --no-default-features --features esp32c3,selftest --bin selftest
```

The volume is low because the firmware amplifies like the sketch (gain 40).
Expected: `[OLAF] selftest start`, result lines, `[OLAF] selftest done`. The
default reference is upstream's 20-second header, so result lines with a
count of 0 are fine here; this step checks that it boots and runs in time.

### 2. The microphone (upstream's sketch, ported)

Make a reference from a song you can play, and play the song from a phone
or speaker about 30 cm from the microphone:

```bash
ffmpeg -i song.mp3 -ac 1 -ar 16000 -f f32le song.raw
../../olaf/target/release/olaf_mem store song.raw song > song.h
OLAF_FP_REF_MEM=$PWD/song.h cargo +1.100 run --release \
  --target riscv32imc-unknown-none-elf --no-default-features --features esp32c3 --bin matcher
```

Expected: `Free after init: ... bytes`, then once a second a result line.
While the song plays: lines like `12, 3.20, 7.84, song, <id>, 63.10, 67.74`
(count, query time, name, id, time in the reference). In silence there are
few or no lines, or lines with a count of 0. If counts stay 0 during the song, check the wiring and that L/R is on
GND.

Note `olaf_mem store` holds at most 17.5 minutes of one recording; keep
the reference to one song.

### 3. Many recordings (the packed index)

```bash
../../olaf/target/release/olaf_pack store lib.olafpk a.raw "Song A" b.raw "Song B" c.raw "Song C"
OLAF_FP_REF_PACK=$PWD/lib.olafpk cargo +1.100 run --release \
  --target riscv32imc-unknown-none-elf --no-default-features --features esp32c3,packed --bin matcher
```

Expected: `[OLAF] Packed index: 3 recordings, ...` and result lines naming
the song that plays. An index of a few songs fits the default partition;
for hours of music the app partition must be enlarged (each hour is about
260 KB).

### 4. The Wi-Fi microphone

```bash
OLAF_WIFI_SSID=... OLAF_WIFI_PASSWORD=... OLAF_UDP_TARGET=<computer ip>:3000 \
  cargo +1.100 run --release --target riscv32imc-unknown-none-elf \
  --no-default-features --features esp32c3,wifi --bin wifi_mic
# on the computer:
nc -l -u 3000 | ffplay -f f32le -ar 16000 -ac 1 -
```

Expected: you hear the room through the computer.

## What to report

For each board and step: whether it worked, the serial output (the first
lines and a few result lines), and the `Free after init` number. For step 2
and 3, roughly how many seconds of music it took before the right song
appeared.
