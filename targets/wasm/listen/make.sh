#!/bin/sh
# Rebuilds the demo site's built-in recording and its fingerprints (see CREDITS.md):
# the first 30 s of Brahms's Hungarian Dance No. 5 from librosa/data, as MP3 for the pages and
# as an olaf_mem reference header, which rust/wasm/build_site.sh compiles into olaf.wasm, as
# peaks, which rust/wasm-live compiles into olaf-live.wasm, and as
# an olaf-next packed index (olaf_pack from the olaf-rs-v0.2.0-next.1 pre-release), which
# rust/wasm-next compiles into olaf-next.wasm. Needs curl, ffmpeg and cargo.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL -o "$work/source.ogg" \
	"https://raw.githubusercontent.com/librosa/data/d151e0470d92f6bd3c8822e0f255e4376bdf6184/audio/Hungarian_Dance_number_5_-_Allegro_in_F_sharp_minor_(string_orchestra).hq.ogg"
ffmpeg -nostdin -loglevel error -y -t 30 -i "$work/source.ogg" -map 0:a -ac 1 -ar 44100 -b:a 112k "$here/hungarian-dance-5.mp3"
ffmpeg -nostdin -loglevel error -y -i "$here/hungarian-dance-5.mp3" -ac 1 -ar 16000 -f f32le "$work/recording.raw"
(cd "$root/rust/olaf" && cargo build -q --release --bin olaf_mem)
"$root/rust/olaf/target/release/olaf_mem" store "$work/recording.raw" hungarian-dance-5 > "$here/reference.h"
cargo run -q --release --manifest-path "$root/rust/bench/live/Cargo.toml" -- peaks "$work/recording.raw" "$here/reference-live.peaks"
cargo install -q --locked --git https://github.com/CasHil/olaf-rs --tag olaf-rs-v0.2.0-next.1 \
	--no-default-features --features std --bin olaf_pack --root "$work/next" olaf
"$work/next/bin/olaf_pack" store "$here/reference-next.olafpk" "$work/recording.raw" hungarian-dance-5
