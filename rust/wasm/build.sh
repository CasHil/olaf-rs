#!/bin/bash
# Builds a Rust browser module and shrinks it with Binaryen's wasm-opt:
#
#   rust/wasm/build.sh OUT.wasm [CRATE_DIR]
#
# CRATE_DIR defaults to rust/wasm (rust/wasm-inspector works too). Cargo's
# environment passes through (CARGO_TARGET_DIR, OLAF_FP_REF_MEM, ...).
#
# wasm-opt -Oz drops about a quarter of the module and runs no slower.
# It only rewrites code in ways that keep every result (no fast-math), and
# the comparisons with upstream's C module run on its output. It may use
# only the features Rust already emits for wasm32-unknown-unknown.
# Needs node (npx fetches the pinned binaryen once), or WASM_OPT=path.
set -euo pipefail
out=${1:?usage: build.sh OUT.wasm [CRATE_DIR]}
mkdir -p "$(dirname "$out")"
out=$(cd "$(dirname "$out")" && pwd)/$(basename "$out")  # absolute; macOS realpath has no -m
here=$(cd "$(dirname "$0")" && pwd)
crate=$(cd "${2:-$here}" && pwd)
name=$(sed -n 's/^name = "\(.*\)"/\1/p' "$crate/Cargo.toml" | head -1 | tr - _)
target=${CARGO_TARGET_DIR:-$crate/target}
(cd "$crate" && cargo build -q --release --locked --target wasm32-unknown-unknown)
features=(--enable-bulk-memory --enable-sign-ext --enable-mutable-globals
	--enable-nontrapping-float-to-int --enable-multivalue --enable-reference-types)
if [ -n "${WASM_OPT:-}" ]; then
	$WASM_OPT -Oz "${features[@]}" "$target/wasm32-unknown-unknown/release/$name.wasm" -o "$out"
else
	npx --yes -p binaryen@132.0.0 wasm-opt -Oz "${features[@]}" \
		"$target/wasm32-unknown-unknown/release/$name.wasm" -o "$out"
fi
