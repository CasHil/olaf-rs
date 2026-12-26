#!/bin/bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
shift
wanted=" $* "
cd "$here/../cli"

selected=() plain=() std_targets=()
while read -r name target std; do
	[[ $wanted == "  " || $wanted == *" $name "* ]] || continue
	selected+=("$name $target")
	if [[ ${std:-} == build-std ]]; then
		std_targets+=("$target")
	else
		plain+=("$target")
	fi
done < "$here/payloads.txt"
[[ $# == 0 || ${#selected[@]} == $# ]] || { echo "not all of these are in payloads.txt: $*" >&2; exit 1; }

if [[ ${#plain[@]} -gt 0 ]]; then
	rustup target add "${plain[@]}"
	cargo zigbuild --release --locked "${plain[@]/#/--target=}"
fi
if [[ ${#std_targets[@]} -gt 0 ]]; then
	rustup component add rust-src
	RUSTC_BOOTSTRAP=1 cargo zigbuild --release --locked -Zbuild-std=std,panic_abort "${std_targets[@]/#/--target=}"
fi

for entry in "${selected[@]}"; do
	read -r name target <<< "$entry"
	exe=target/$target/release/olaf
	[[ $target == *windows* ]] && exe+=.exe
	install -m 755 "$exe" "$out/$name"
done
