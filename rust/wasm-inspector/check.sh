#!/bin/bash
# Compares the Rust inspector module with upstream's C build, import call
# for import call, over the benchmark corpus (rust/bench/fetch_corpus.sh):
# every file is the reference for its own excerpt, its 4% faster excerpt and
# the next file's excerpt, under all five presets. Also runs upstream's
# inspector test (support/test/olaf_inspector_wasm_test.mjs) on both.
#
#   rust/wasm-inspector/check.sh [corpus-dir]
#
# Needs zig 0.17 (see build_c_wasm.sh), node and the wasm32-unknown-unknown
# target.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
corpus=${1:-$root/rust/bench/corpus/raw}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
"$here/build_c_wasm.sh" "$work/c.wasm"
rust="$work/rust.wasm"
"$root/rust/wasm/build.sh" "$rust" "$here"  # as released: cargo, then wasm-opt
for wasm in "$work/c.wasm" "$rust"; do node "$root/support/test/olaf_inspector_wasm_test.mjs" "$wasm" >/dev/null; done
echo "upstream inspector test: passes on both"
files=("$corpus"/*.raw)
mkdir -p "$work/q"
for f in "${files[@]}"; do python3 -I "$root/rust/bench/gabor/make_queries.py" "$f" "$work/q"; done
fail=0
for i in "${!files[@]}"; do
	f=${files[$i]} b=$(basename "${files[$i]}" .raw)
	next=$(basename "${files[$(((i + 1) % ${#files[@]}))]}" .raw)
	node "$here/compare.mjs" "$work/c.wasm" "$rust" "$f" "$work/q/$b.clip.raw" "$work/q/$b.fast.raw" "$work/q/$next.clip.raw" >"$work/out" || fail=1
	grep -v "^same" "$work/out" | sed "s|^|$b: |"
done
[ $fail -eq 0 ] && echo "all identical" || { echo "DIFFERENCES"; exit 1; }
