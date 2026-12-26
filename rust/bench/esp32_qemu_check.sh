#!/bin/bash
# Run the ESP32 or ESP32-C3 firmware in Espressif's QEMU and compare it with the host.
#
#   CHIP=esp32c3 rust/bench/esp32_qemu_check.sh [track] [start_s] [duration_s]
#
# Builds the `selftest` firmware (the matcher's audio path, fed from audio
# compiled into the image instead of the microphone) for one chip (CHIP=esp32c3,
# the default, or esp32) with a reference made by olaf_mem from one corpus
# track, runs it in QEMU and compares what it prints on the serial port with
# rust/nostd-check `listen` on the host for the same 16-bit input.
#
# LIBRARY=1 matches against a packed index of every corpus track (olaf_pack)
# instead of that one reference.
#
# COUNT=esp32_count.so also prints how many instructions the chip ran from
# reset, without the idle loop at the end. Subtract a run with a duration of 0
# to leave out starting up. Build it for a QEMU made with --enable-plugins:
#   gcc -shared -fPIC -O2 -I<qemu>/include/qemu $(pkg-config --cflags glib-2.0) \
#     rust/bench/esp32_count.c -o esp32_count.so
#
# Defaults: track drese-midi, excerpt from 4 s, 12 s long.
#
# Needs: bin/olaf_mem (make mem), for LIBRARY=1 olaf_pack (cargo build
# --release in rust/olaf), the corpus (rust/bench/fetch_corpus.sh),
# the esp Rust toolchain (espup, used as `cargo +esp`), for the ESP32 also the
# xtensa-esp-elf GCC on PATH, espflash, and Espressif's QEMU build
# (https://github.com/espressif/qemu/releases) on PATH or in $QEMU.
#
# QEMU's ESP32 starts as chip revision 0, which the bootloader refuses, so the
# script gives it the eFuses of a revision 3 chip.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
track=${1:-drese-midi}
start=${2:-4}
duration=${3:-12}
chip=${CHIP:-esp32c3}
case $chip in
esp32)
	qemu=${QEMU:-qemu-system-xtensa}
	target=xtensa-esp32-none-elf
	;;
esp32c3)
	qemu=${QEMU:-qemu-system-riscv32}
	target=riscv32imc-unknown-none-elf
	;;
*)
	echo "CHIP must be esp32 or esp32c3"
	exit 2
	;;
esac
fw="$root/rust/esp32/firmware"
work=$(mktemp -d)
trap 'rm -rf "$work"; [ -n "${pid:-}" ] && kill "$pid" 2> /dev/null' EXIT

raw="$here/corpus/raw/$track.raw"
[ -f "$raw" ] || { echo "missing $raw: run rust/bench/fetch_corpus.sh"; exit 2; }
(cd "$work" && HOME="$work" "$root/bin/olaf_mem" store "$raw" "$track" > "$work/ref.h" 2> /dev/null) ||
	{ echo "olaf_mem store failed: run make mem"; exit 2; }

features=selftest
library=()
if [ -n "${LIBRARY:-}" ]; then
	recordings=()
	for f in "$here"/corpus/raw/*.raw; do
		recordings+=("$f" "$(basename "$f" .raw)")
	done
	"$root/rust/olaf/target/release/olaf_pack" store "$work/library.olafpk" "${recordings[@]}" > /dev/null ||
		{ echo "olaf_pack store failed"; exit 2; }
	features=selftest,packed
	library=("$work/library.olafpk")
fi

# The same microphone-like level as esp32_check.sh: 1/40 of full scale.
python3 - "$raw" "$work/audio.s16" "$start" "$duration" <<'EOF'
import array, sys
a = array.array('f')
with open(sys.argv[1], 'rb') as f:
    a.frombytes(f.read())
start, length = int(sys.argv[3]) * 16000, int(sys.argv[4]) * 16000
s = array.array('h', (max(-32768, min(32767, round(x * 32768 / 40))) for x in a[start:start + length]))
with open(sys.argv[2], 'wb') as f:
    s.tofile(f)
EOF

OLAF_FP_REF_MEM="$work/ref.h" CARGO_TARGET_DIR="$work/host" \
	cargo build -q --release --manifest-path "$root/rust/nostd-check/Cargo.toml" || { echo "host build failed"; exit 2; }
"$work/host/release/olaf-nostd-check" listen ${library[@]+"${library[@]}"} < "$work/audio.s16" > "$work/host.out"

(cd "$fw" && OLAF_FP_REF_MEM="$work/ref.h" OLAF_SELFTEST_AUDIO="$work/audio.s16" \
	OLAF_FP_REF_PACK="$work/library.olafpk" CARGO_TARGET_DIR="$work/fw" \
	cargo +esp build -q --release --target "$target" --no-default-features \
	--features "$chip,$features" --bin selftest) || { echo "firmware build failed"; exit 2; }
count=()
[ -n "${COUNT:-}" ] && count=(-plugin "$(realpath "$COUNT")")
run() {
	local firmware=$1
	espflash save-image --chip "$chip" --merge --flash-size 4mb \
		"$firmware" "$work/flash.bin" > /dev/null 2>&1 || { echo "espflash save-image failed"; exit 2; }
	rm -f "$work/serial.out"
	"$qemu" -nographic -machine "$chip" ${fuses[@]+"${fuses[@]}"} ${count[@]+"${count[@]}"} -drive file="$work/flash.bin",if=mtd,format=raw \
		-serial file:"$work/serial.out" -monitor none > "$work/qemu.log" 2>&1 &
	pid=$!
	for _ in $(seq 1 1800); do
		sleep 1
		grep -q "selftest done\|panicked\|PANIC" "$work/serial.out" 2> /dev/null && break
		kill -0 "$pid" 2> /dev/null || break
	done
	kill "$pid" 2> /dev/null
	wait "$pid" 2> /dev/null
	pid=
	tr -d '\r' < "$work/serial.out" | sed -n '/\[OLAF\] selftest start/,/\[OLAF\] selftest done/p' |
		sed '1d;$d' > "$work/device.out"
	grep -q "selftest done" "$work/serial.out" || { echo "QEMU run did not finish"; tail -20 "$work/serial.out"; tail -20 "$work/qemu.log"; exit 1; }
}

fuses=()
if [ "$chip" = esp32 ]; then
	python3 -c 'import sys
fuses = bytearray(124)
fuses[13] = 0x80
fuses[22] = 0x10
sys.stdout.buffer.write(fuses)' > "$work/efuse.bin"
	fuses=(-drive "file=$work/efuse.bin,if=none,format=raw,id=efuse"
		-global driver=nvram.esp32.efuse,property=drive,value=efuse)
fi

run "$work/fw/$target/release/selftest"
grep "^instructions" "$work/qemu.log"
if cmp -s "$work/host.out" "$work/device.out"; then
	echo "$chip in QEMU: identical to the host ($(grep -c '^[1-9]' "$work/host.out") match lines, $(wc -l < "$work/host.out") lines)"
else
	echo "$chip in QEMU: DIFFERENT from the host"
	diff "$work/host.out" "$work/device.out" | head -20
	exit 1
fi

if [ "$chip" = esp32c3 ]; then
	(cd "$fw" && OLAF_FP_REF_MEM="$work/ref.h" CARGO_TARGET_DIR="$work/fw" \
		cargo +esp build -q --release --target "$target" --no-default-features \
		--features "$chip" --bin soft_float_check) || { echo "firmware build failed"; exit 2; }
	run "$work/fw/$target/release/soft_float_check"
	echo "$chip in QEMU, $(tail -1 "$work/device.out")"
	grep -q "^soft float: 0 differences" "$work/device.out"
fi
