#!/bin/bash
# Compare the Rust browser module (rust/wasm) with upstream's C olaf.wasm.
#
#   rust/bench/wasm_check.sh
#
# For the reference upstream compiles in (src/olaf_fp_ref_mem.h) and two
# references made with olaf_mem from the corpus, builds both modules with
# that reference: C with rust/wasm/build_c_wasm.sh (zig), Rust with cargo
# for wasm32-unknown-unknown. rust/wasm/compare.mjs then feeds both every
# corpus track, an excerpt of each, upstream's query excerpt, silence and
# noise, in pieces of several sizes, and every callback must be identical.
# Then upstream's own test, targets/wasm/olaf_wasm_test.mjs, runs on the
# Rust module.
#
# Needs zig 0.17 (or ZIG=...), cargo, node, ffmpeg, make, gcc and the corpus
# (rust/bench/fetch_corpus.sh).
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
corpus="$here/corpus/raw"
work=$(mktemp -d)
[ -n "${KEEP:-}" ] && echo "work: $work" || trap 'rm -rf "$work"' EXIT
fail=0

[ -x "$root/bin/olaf_mem" ] || (cd "$root" && make -s mem > /dev/null 2>&1) || { echo "make mem failed"; exit 2; }

mkdir -p "$work/in"
ffmpeg -nostdin -loglevel error -i "$root/targets/wasm/1051039_34s-54s.mp3" -ac 1 -ar 16000 -f f32le "$work/in/upstream-query.raw"
python3 - "$corpus" "$work/in" <<'PY'
import array, os, random, sys
src, dst = sys.argv[1], sys.argv[2]
for name in sorted(os.listdir(src)):
    data = open(os.path.join(src, name), "rb").read()
    open(os.path.join(dst, name), "wb").write(data)
    # 20 s from the middle, a query for that track's reference
    n = len(data) // 4
    start = max(0, n // 2 - 160000)
    open(os.path.join(dst, name[:-4] + ".excerpt.raw"), "wb").write(data[start * 4:(start + 320000) * 4])
open(os.path.join(dst, "silence.raw"), "wb").write(bytes(4 * 16000 * 5))
rng = random.Random(7)
noise = array.array("f", (rng.uniform(-0.3, 0.3) for _ in range(16000 * 10)))
open(os.path.join(dst, "noise.raw"), "wb").write(noise.tobytes())
PY

cp "$root/src/olaf_fp_ref_mem.h" "$work/ref0.h"
i=0
for ref in "" drese-midi Kevin_MacLeod_-_Vibe_Ace; do
	if [ -n "$ref" ]; then
		i=$((i + 1))
		(cd "$work" && HOME="$work" "$root/bin/olaf_mem" store "$corpus/$ref.raw" "$ref" > "$work/ref$i.h" 2> /dev/null)
	fi
	"$root/rust/wasm/build_c_wasm.sh" "$work/c$i.wasm" "$work/ref$i.h" || { echo "C build failed"; exit 2; }
	# as released: cargo, then wasm-opt
	OLAF_FP_REF_MEM="$work/ref$i.h" CARGO_TARGET_DIR="$work/rust-target" \
		"$root/rust/wasm/build.sh" "$work/rust$i.wasm" ||
		{ echo "Rust build failed"; exit 2; }
	echo "reference ${ref:-upstream}:"
	node "$root/rust/wasm/compare.mjs" "$work/c$i.wasm" "$work/rust$i.wasm" "$work"/in/*.raw || fail=1
done

# olaf_wasm_test.mjs decodes its query with ffmpeg; give it the mp3.
node "$root/targets/wasm/olaf_wasm_test.mjs" "$work/rust0.wasm" "$root/targets/wasm/1051039_34s-54s.mp3" || fail=1

live=$root/rust/wasm-live
(cd "$live" && cargo fmt --check && cargo clippy -q --all-targets --locked -- -D warnings && cargo test -q --locked) || fail=1
CARGO_TARGET_DIR="$work/rust-target" "$root/rust/wasm/build.sh" "$work/olaf-live.wasm" "$live" || { echo "live build failed"; exit 2; }
node "$root/targets/wasm/olaf_live_test.ts" "$work/olaf-live.wasm" || fail=1
exit $fail
