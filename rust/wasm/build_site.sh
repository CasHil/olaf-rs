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
cp "$web"/index.html "$web"/basic.html "$web"/spectrogram.html "$web"/*.css "$web"/*.webp "$out"/
cp -r "$web/js" "$web/inspector" "$web/fonts" "$out"/
mkdir "$out/listen"
cp "$web/listen/hungarian-dance-5.mp3" "$web/listen/reference-next.peaks" "$web/listen/sound.webp" "$web/listen/CREDITS.md" "$out/listen"/
rm "$out/inspector/examples/make.sh"
# The microphone pages match against the site's own recording (targets/wasm/listen), not
# upstream's built-in excerpt. Its own target dir, so cargo never mixes the two references.
OLAF_FP_REF_MEM="$web/listen/reference.h" CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}/site" \
	"$here/build.sh" "$out/js/olaf.wasm"
"$here/build.sh" "$out/js/olaf-next.wasm" "$root/rust/wasm-next"
node --disable-warning=ExperimentalWarning --input-type=module - "$out/js" "$out/inspector" <<'JS'
import { globSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
for (const source of process.argv.slice(2).flatMap((folder) => globSync(folder + "/*.ts"))) {
	const script = stripTypeScriptTypes(readFileSync(source, "utf8")).replace(/(from "\.\/\w+)\.ts"/g, '$1.js"');
	writeFileSync(source.replace(/\.ts$/, ".js"), script);
	rmSync(source);
}
JS
"$here/build.sh" "$out/inspector/olaf-inspector.wasm" "$root/rust/wasm-inspector"
