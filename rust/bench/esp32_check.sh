#!/bin/bash
# Compare the ESP32 matcher sketch with the Rust Listener on the host.
#
#   rust/bench/esp32_check.sh [features]
#
# The features pick the engine: `lean` is the one the ESP32 runs, `lean,soft`
# the ESP32-C3's, `""` the desktop's. Without an argument all three are checked.
#
# rust/esp32/host/sketch_host.c is the sketch's audio path (setup, block
# processing, the sample loop with its gain) compiled for the host, reading
# 16-bit samples from standard input. rust/nostd-check `listen` runs the same
# loop with the no_std build of the olaf crate. Both print the matcher's
# results and diagnostics on standard output, as the sketch does on Serial.
# For several references made with olaf_mem, every corpus track (whole and an
# excerpt), quieted to a microphone-like level, must give identical output.
#
# Needs gcc, cargo, python3 and the corpus (rust/bench/fetch_corpus.sh).
set -uo pipefail
engines=(lean lean,soft "")
[ $# -gt 0 ] && engines=("$1")
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
corpus="$here/corpus/raw"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
cases=0

# 16-bit microphone-like input: 1/40 of full scale, so the sketch's gain of
# 40 brings it back (louder parts wrap around, as on the device).
python3 - "$corpus" "$work/s16" <<'EOF'
import array, os, sys
src, dst = sys.argv[1], sys.argv[2]
os.makedirs(dst)
for name in sorted(os.listdir(src)):
    a = array.array('f')
    with open(os.path.join(src, name), 'rb') as f:
        a.frombytes(f.read())
    s = array.array('h', (max(-32768, min(32767, round(x * 32768 / 40))) for x in a))
    base = name[:-4]
    with open(os.path.join(dst, base + '.s16'), 'wb') as f:
        s.tofile(f)
    with open(os.path.join(dst, base + '.excerpt.s16'), 'wb') as f:
        s[16000 * 4:16000 * 16].tofile(f)
EOF

build() { # header n
	local dir="$work/c-$2"
	mkdir -p "$dir/src"
	cp -r "$root/src/." "$dir/src/"
	cp "$1" "$dir/src/olaf_fp_ref_mem.h"
	(
		cd "$dir" || exit 1
		inc="-Isrc -Isrc/vendored/pffft -Isrc/vendored/c-algorithms"
		for f in src/vendored/pffft/pffft.c src/vendored/c-algorithms/hash-table.c src/olaf_config.c \
			src/olaf_db_mem.c src/olaf_features.c src/olaf_ep_extractor.c src/olaf_fp_extractor.c \
			src/olaf_fp_matcher.c src/olaf_max_filter_perceptual_van_herk.c "$root/rust/esp32/host/sketch_host.c"; do
			case $f in
			*config.c) std="-std=c11 -D_POSIX_C_SOURCE=200809L" ;;
			*) std="-std=gnu11" ;;
			esac
			gcc -c $inc $std -O2 -w "$f" || exit 1
		done
		gcc -o sketch ./*.o -lm
	) || { echo "C build failed"; exit 2; }
	for features in "${engines[@]}"; do
		OLAF_FP_REF_MEM="$1" CARGO_TARGET_DIR="$work/n-$2-$features" \
			cargo build -q --release --features "$features" --manifest-path "$root/rust/nostd-check/Cargo.toml" ||
			{ echo "Rust build failed"; exit 2; }
	done
}

i=0
cp "$root/src/olaf_fp_ref_mem.h" "$work/ref0.h"
for ref in "" drese-midi Kevin_MacLeod_-_Vibe_Ace 198-209-0000 Hungarian_Dance_number_5_-_Allegro_in_F_; do
	if [ -n "$ref" ]; then
		i=$((i + 1))
		(cd "$work" && HOME="$work" "$root/bin/olaf_mem" store "$corpus/$ref.raw" "$ref" > "$work/ref$i.h" 2> /dev/null)
	fi
	build "$work/ref$i.h" "$i"
	for f in "$work"/s16/*.s16; do
		n=$(basename "$f" .s16)
		env -u HOME "$work/c-$i/sketch" < "$f" > "$work/c.out" # no HOME, as on the device
		cases=$((cases + 1))
		for features in "${engines[@]}"; do
			"$work/n-$i-$features/release/olaf-nostd-check" listen < "$f" > "$work/r.out"
			if ! cmp -s "$work/c.out" "$work/r.out"; then
				echo "DIFF ref$i $n, engine '${features:-desktop}'"
				diff "$work/c.out" "$work/r.out" | head -6
				fail=1
			fi
		done
		[ "$n" = "$ref.excerpt" ] && matched=$(grep -c "^[1-9]" "$work/c.out") && echo "ref$i $ref: excerpt reported $matched times"
	done
done

[ $fail = 0 ] && echo "esp32 sketch: all $cases cases identical, with ${#engines[@]} engine(s)"
exit $fail
