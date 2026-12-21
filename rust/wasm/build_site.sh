#!/bin/bash
# Assembles the browser demo site (olaf.cashil.dev) with the Rust modules:
#
#   rust/wasm/build_site.sh OUT_DIR
#
# Copies the public pages of targets/wasm and puts the Rust olaf.wasm and inspector
# module in place of upstream's. Serve OUT_DIR over HTTP (the pages fetch
# their modules) and open index.html. Needs what build.sh needs.
set -euo pipefail
out=${1:?usage: build_site.sh OUT_DIR}
mkdir -p "$out"
out=$(cd "$out" && pwd)  # absolute; macOS realpath has no -m
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
web=$root/targets/wasm
rm -rf "$out"
mkdir -p "$out"
# The public pages: the developer checks (test.html, resample.html) stay out.
cp "$web"/index.html "$web"/basic.html "$web"/spectrogram.html "$web"/*.css "$web"/*.mp3 "$web"/*.webp "$out"/
cp -r "$web/js" "$web/inspector" "$web/fonts" "$out"/
rm "$out/inspector/examples/make.sh"
"$here/build.sh" "$out/js/olaf.wasm"
"$here/build.sh" "$out/inspector/olaf-inspector.wasm" "$root/rust/wasm-inspector"
