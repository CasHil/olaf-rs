#!/bin/bash
# The full benchmark of the finished port against upstream: every program a
# user runs, timed on the same machine, after a check that both give the
# same output. Results go to rust/bench/results-full/, the charts and the
# write-up to rust/bench/results-full/report/ (make_report.py).
#
#   rust/bench/full/full_bench.sh <upstream olaf binary> [runs]
#
# Upstream's desktop CLI is the Zig build of targets/cli:
#   zig build -Doptimize=ReleaseFast -Dcpu=baseline
# Run rust/bench/fetch_corpus.sh first. Needs hyperfine, ffmpeg, node,
# cargo, make, gcc and zig 0.17 for the C browser module and the CLI's
# FFmpeg (ZIG and OLAF_ZIG="python3 -m ziglang" work too).
#
# Parts (each skipped when PARTS doesn't name it; default all):
#   core     olaf_c vs olaf_rs on the corpus (rust/bench/bench.sh)
#   scaling  store and query as the index grows to about 4 hours of audio
#   cli      the desktop CLI on the corpus's Ogg files: store, query, stats
#   cli-gcc  the same CLI with FFmpeg built by gcc instead of Zig's clang
#   gabor    the Gabor presets (gabor-pair, gabor-triplet, robust), library
#            drivers, since the CLI doesn't wire them yet
#   wasm     the browser module in node, fed like an AudioWorklet
set -euo pipefail
zig_olaf=$(realpath "${1:?usage: full_bench.sh <upstream olaf binary> [runs]}")
runs=${2:-10}
parts=${PARTS:-core scaling cli cli-gcc gabor wasm}
here=$(cd "$(dirname "$0")" && pwd)
bench=$(dirname "$here")
root=$(cd "$bench/../.." && pwd)
raw="$bench/corpus/raw"
ogg="$bench/corpus/librosa-data/audio"
out="$bench/results-full"
work="$bench/work-full"
C="$root/bin/olaf_core"
R="$root/rust/olaf/target/release/olaf_rs"
RCLI="$root/rust/cli/target/release/olaf"
mkdir -p "$out" "$work"
has() { [[ " $parts " == *" $1 "* ]]; }

ls "$raw"/*.raw > /dev/null 2>&1 || { echo "No corpus. Run rust/bench/fetch_corpus.sh first." >&2; exit 1; }

echo "== build"
(cd "$root" && make -s compile_core > /dev/null && rm -f ./*.o)
(cd "$root/rust/olaf" && cargo build --release --quiet)
(cd "$root/rust/cli" && cargo build --release --quiet)

hf() { # name runs hyperfine-args...
	local name=$1 n=$2
	shift 2
	echo "== $name"
	hyperfine -N --warmup 2 --runs "$n" --style basic --export-json "$out/$name.json" "$@"
}

# --- core: the existing before/after benchmark -------------------------------
if has core; then
	"$bench/bench.sh" "$runs"
	mkdir -p "$out/core"
	cp "$bench/results"/*.json "$bench/results/env.txt" "$out/core/"
fi

# --- scaling: the index grows from 12 minutes to about 4 hours ---------------
# Copies of every track, resampled by a few percent (tempo and pitch change
# together), are new recordings to the fingerprinter: different peaks,
# different hashes. Copy 0 is the track itself.
if has scaling; then
	var="$work/variants"
	mkdir -p "$var"
	factors=(1.00 0.97 1.03 0.94 1.06 0.91 1.09 0.88 1.12 0.85 1.15 0.96 1.04 0.93 1.07 0.90 1.10 0.87 1.13 0.84)
	for i in "${!factors[@]}"; do
		for f in "$raw"/*.raw; do
			o="$var/$(basename "$f" .raw)-v$i.raw"
			[ -s "$o" ] && continue
			if [ "$i" = 0 ]; then cp "$f" "$o"; else
				ffmpeg -nostdin -loglevel error -y -f f32le -ar 16000 -ac 1 -i "$f" \
					-af "asetrate=16000*${factors[$i]},aresample=16000" -f f32le "$o"
			fi
		done
	done
	queries=()
	mkdir -p "$work/scaling-q"
	for f in "$raw"/*.raw; do
		q="$work/scaling-q/$(basename "$f")"
		dd if="$f" of="$q" bs=64000 skip=10 count=20 status=none
		[ -s "$q" ] || cp "$f" "$q"
		queries+=("$q" "$(basename "$f" .raw)-q")
	done
	: > "$out/scaling.tsv"
	for copies in 1 5 10 20; do
		args=()
		for ((i = 0; i < copies; i++)); do
			for f in "$var"/*-v$i.raw; do args+=("$f" "$(basename "$f" .raw)"); done
		done
		secs=$(for ((i = 0; i < copies; i++)); do cat "$var"/*-v$i.raw; done | wc -c | awk '{printf "%.0f", $1 / 64000}')
		echo -e "$copies\t$secs" >> "$out/scaling.tsv"
		h="$work/home-scale"
		# Same index from both programs, or the comparison means nothing.
		for t in c rust; do
			[ $t = c ] && b=$C || b=$R
			rm -rf "$h-$t"; mkdir -p "$h-$t/.olaf/db"
			HOME="$h-$t" $b store "${args[@]}" > /dev/null 2>&1
			HOME="$h-$t" $b query "${queries[@]}" > "$work/scale-$t.query" 2> /dev/null
			HOME="$h-$t" $b stats > "$work/scale-$t.stats" 2> /dev/null
		done
		cmp -s "$work/scale-c.query" "$work/scale-rust.query" && cmp -s "$work/scale-c.stats" "$work/scale-rust.stats" ||
			{ echo "scaling x$copies: outputs differ" >&2; exit 1; }
		n=$((copies > 5 ? 3 : runs / 2 + 1))
		hf "scaling-store-x$copies" "$n" \
			--prepare "rm -rf $h; mkdir -p $h/.olaf/db" \
			-n C "env HOME=$h $C store ${args[*]}" \
			-n "Rust 1 thread" "env HOME=$h $R store --threads 1 ${args[*]}" \
			-n Rust "env HOME=$h $R store ${args[*]}"
		hf "scaling-query-x$copies" "$runs" \
			-n C "env HOME=$h-c $C query ${queries[*]}" \
			-n "Rust 1 thread" "env HOME=$h-c $R query --threads 1 ${queries[*]}" \
			-n Rust "env HOME=$h-c $R query ${queries[*]}"
	done
fi

# --- cli: the desktop program people install ---------------------------------
# Upstream's Zig `olaf` and the Rust `olaf`, both decoding Ogg Vorbis with
# the same vendored FFmpeg. Recording identifiers hash the full path, so both
# run on the same files in the same folder.
cli_home() { # program config-preset
	local h="$work/cli-home-$1"
	rm -rf "$h"; mkdir -p "$h/.olaf"
	printf '{"preset": "%s"}\n' "$2" > "$h/.olaf/olaf_config.json"
	echo "$h"
}
cli_files=()
cli_queries=()
if has cli || has cli-gcc; then
	# The corpus's 16 tracks under plain names (hyperfine splits commands on
	# spaces and quotes).
	mkdir -p "$work/cli-audio"
	for f in "$raw"/*.raw; do
		name=$(basename "$f" .raw)
		src=$(ls "$ogg/$name"*.hq.ogg | head -1)
		cp -n "$src" "$work/cli-audio/$name.ogg"
		cli_files+=("$work/cli-audio/$name.ogg")
	done
	mkdir -p "$work/cli-q"
	for f in "${cli_files[@]}"; do
		q="$work/cli-q/$(basename "$f" .ogg)-excerpt.ogg"
		[ -s "$q" ] || ffmpeg -nostdin -loglevel error -y -ss 10 -t 20 -i "$f" -c:a libvorbis -q:a 5 "$q" 2> /dev/null ||
			ffmpeg -nostdin -loglevel error -y -i "$f" -t 20 -c:a libvorbis -q:a 5 "$q"
		cli_queries+=("$q")
	done
fi

cli_compare() { # preset label: same query results and stats from both programs
	local preset=$1 t b h
	for t in zig rust; do
		[ $t = zig ] && b=$zig_olaf || b=$RCLI
		h=$(cli_home "$t" "$preset")
		HOME=$h $b store --threads 1 "${cli_files[@]}" > /dev/null 2>&1
		HOME=$h $b query --threads 1 --format csv "${cli_queries[@]}" > "$work/cli-$preset-$t.query" 2> /dev/null || true
		HOME=$h $b stats --format csv 2> /dev/null | sed "s|$h|HOME|" > "$work/cli-$preset-$t.stats"
	done
	for o in query stats; do
		cmp -s "$work/cli-$preset-zig.$o" "$work/cli-$preset-rust.$o" ||
			{ echo "cli $preset $o: outputs differ" >&2; diff "$work/cli-$preset-zig.$o" "$work/cli-$preset-rust.$o" | head; exit 1; }
	done
	echo "  $preset: same query results ($(wc -l < "$work/cli-$preset-zig.query") lines) and stats"
}

cli_bench() { # preset
	local preset=$1 hz hr
	hz=$(cli_home zig "$preset"); hr=$(cli_home rust "$preset")
	for threads in 1 4; do
		hf "cli-$preset-store-t$threads" "$runs" \
			--prepare "rm -rf $hz/.olaf/db $hr/.olaf/db" \
			-n Zig "env HOME=$hz $zig_olaf store --threads $threads ${cli_files[*]}" \
			-n Rust "env HOME=$hr $RCLI store --threads $threads ${cli_files[*]}"
	done
	for threads in 1 4; do
		hf "cli-$preset-query-t$threads" "$runs" \
			-i -n Zig "env HOME=$hz $zig_olaf query --threads $threads ${cli_queries[*]}" \
			-n Rust "env HOME=$hr $RCLI query --threads $threads ${cli_queries[*]}"
	done
}

if has cli; then
	echo "== cli"
	cli_compare olaf
	cli_bench olaf
	hz=$(cli_home zig olaf); hr=$(cli_home rust olaf)
	HOME=$hz $zig_olaf store "${cli_files[@]}" > /dev/null 2>&1
	HOME=$hr $RCLI store "${cli_files[@]}" > /dev/null 2>&1
	hf cli-olaf-stats $((runs * 5)) \
		-n Zig "env HOME=$hz $zig_olaf stats" \
		-n Rust "env HOME=$hr $RCLI stats"
	hf cli-olaf-query-single $((runs * 5)) -i \
		-n Zig "env HOME=$hz $zig_olaf query ${cli_queries[0]}" \
		-n Rust "env HOME=$hr $RCLI query ${cli_queries[0]}"
	hf cli-help $((runs * 5)) \
		-n Zig "$zig_olaf help" \
		-n Rust "$RCLI help"
fi

# The Rust CLI with its FFmpeg built by gcc instead of Zig's clang, to show
# what the compiler is worth (rust/cli/build.rs picks Zig when it can).
if has cli-gcc; then
	echo "== cli with FFmpeg built by gcc"
	(cd "$root/rust/cli" && CC=gcc CARGO_TARGET_DIR="$work/cli-gcc" cargo build --release --quiet)
	saved=$RCLI
	RCLI="$work/cli-gcc/release/olaf"
	cli_compare olaf
	RCLI=$saved
	hz=$(cli_home zig olaf); hr=$(cli_home rust olaf)
	hf cli-gcc-store-t1 "$runs" \
		--prepare "rm -rf $hz/.olaf/db $hr/.olaf/db" \
		-n Zig "env HOME=$hz $zig_olaf store --threads 1 ${cli_files[*]}" \
		-n "Rust (gcc)" "env HOME=$hr $work/cli-gcc/release/olaf store --threads 1 ${cli_files[*]}" \
		-n Rust "env HOME=$hr $RCLI store --threads 1 ${cli_files[*]}"
fi

# --- gabor: the constant-Q backend, C library against the Rust one -----------
# The desktop CLI doesn't wire the Gabor presets yet, so this times the
# drivers rust/bench/gabor/gabor_check.sh compares: store the corpus, then
# query the 16 excerpts, single-threaded.
if has gabor; then
	echo "== gabor"
	S="$root/src"; V="$S/vendored"
	gcc -O2 -std=gnu11 -DOLAF_GABOR -I"$S" -I"$V/gbr/src" -I"$V/pffft" -I"$V/c-algorithms" -I"$V/lmdb" \
		"$bench/gabor/gabor_c.c" "$S"/olaf_{config,db,db_id,diagnostics,ep_extractor,features,fp_extractor,gabor,geometry,log_peaks,max_filter_perceptual_van_herk,spectral_frontend}.c \
		"$V"/gbr/src/*.c "$V/pffft/pffft.c" "$V/c-algorithms/hash-table.c" "$V/lmdb/mdb.c" "$V/lmdb/midl.c" \
		-lm -lpthread -o "$work/gabor_c"
	(cd "$root/rust/olaf" && cargo build -q --release --example gabor_run)
	GC="$work/gabor_c"
	GR="$root/rust/olaf/target/release/examples/gabor_run"
	gfiles=("$raw"/*.raw)
	gq=()
	mkdir -p "$work/gabor-q"
	for f in "${gfiles[@]}"; do
		q="$work/gabor-q/$(basename "$f")"
		dd if="$f" of="$q" bs=64000 skip=10 count=20 status=none
		[ -s "$q" ] || cp "$f" "$q"
		gq+=("$q")
	done
	for preset in gabor-pair gabor-triplet robust; do
		for side in c r; do
			b=$GC; [ $side = r ] && b=$GR
			rm -rf "$work/gdb-$side"; mkdir -p "$work/gdb-$side"
			{ "$b" store $preset "$work/gdb-$side/" "${gfiles[@]}"; "$b" query $preset "$work/gdb-$side/" "${gq[@]}"; } \
				> "$work/gabor-$preset-$side.out" 2>&1
		done
		cmp -s "$work/gabor-$preset-c.out" "$work/gabor-$preset-r.out" ||
			{ echo "gabor $preset: outputs differ" >&2; exit 1; }
		echo "  $preset: same output ($(grep -c '^match' "$work/gabor-$preset-c.out") matches)"
		hf "gabor-$preset-store" "$runs" \
			--prepare "rm -rf $work/gdb; mkdir -p $work/gdb" \
			-n C "$GC store $preset $work/gdb/ ${gfiles[*]}" \
			-n Rust "$GR store $preset $work/gdb/ ${gfiles[*]}"
		hf "gabor-$preset-query" "$runs" \
			-n C "$GC query $preset $work/gdb-c/ ${gq[*]}" \
			-n Rust "$GR query $preset $work/gdb-c/ ${gq[*]}"
	done
fi

# --- wasm: the browser module ---------------------------------------------------
if has wasm; then
	echo "== wasm"
	"$root/rust/wasm/build_c_wasm.sh" "$work/c.wasm"
	CARGO_TARGET_DIR="$work/wasm-target" "$root/rust/wasm/build.sh" "$work/rust.wasm"
	node "$here/wasm_bench.mjs" "$work/c.wasm" "$work/rust.wasm" "$runs" "$raw"/*.raw > "$out/wasm.json"
	# WASM_BEFORE=<olaf.wasm> times an older Rust build too, for figure 4.
	if [ -n "${WASM_BEFORE:-}" ]; then
		node "$here/wasm_bench.mjs" "$work/c.wasm" "$WASM_BEFORE" "$runs" "$raw"/*.raw > "$out/wasm-before.json"
	fi
fi

# --- sizes and environment ------------------------------------------------------
size() { stat -c %s "$1"; }
stripped() { strip -o "$work/stripped" "$1" && size "$work/stripped"; }
{
	echo "olaf_c_bytes=$(size "$C")"
	echo "olaf_c_stripped_bytes=$(stripped "$C")"
	echo "olaf_rs_bytes=$(size "$R")"
	echo "olaf_rs_stripped_bytes=$(stripped "$R")"
	echo "cli_zig_bytes=$(size "$zig_olaf")"
	echo "cli_zig_stripped_bytes=$(stripped "$zig_olaf")"
	echo "cli_rust_bytes=$(size "$RCLI")"
	echo "cli_rust_stripped_bytes=$(stripped "$RCLI")"
	[ -f "$work/c.wasm" ] && echo "wasm_c_bytes=$(size "$work/c.wasm")"
	[ -f "$work/rust.wasm" ] && echo "wasm_rust_bytes=$(size "$work/rust.wasm")"
	echo "corpus_tracks=$(ls "$raw"/*.raw | wc -l)"
	echo "corpus_seconds=$(cat "$raw"/*.raw | wc -c | awk '{printf "%.0f", $1 / 64000}')"
	echo "cores=$(nproc)"
	echo "cpu=$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //')"
	echo "cc=$(cc --version | head -1)"
	echo "rustc=$(cd "$root/rust/olaf" && rustc --version)"
	echo "zig=$(${ZIG:-zig} version 2> /dev/null || echo unknown)"
	echo "node=$(node --version)"
	echo "commit=$(git -C "$root" rev-parse --short HEAD)"
	echo "date=$(date -u +%Y-%m-%d)"
} > "$out/env.txt"
python3 "$here/make_report.py" "$out"
