#!/bin/bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
ape=$here/../../targets/ape
mkdir -p "$1"
out=$(cd "$1" && pwd)
payloads=${2:-}
if [[ -z $payloads ]]; then
	payloads=$out/payloads
	"$here/payloads.sh" "$payloads"
fi

args=()
while read -r name _; do
	args+=("$name" "$payloads/$name")
done < "$here/payloads.txt"
python3 "$ape/package.py" "$(command -v zig)" "$ape/launcher.c" "$ape/digest.zig" "$out/olaf.com" "${args[@]}"
echo "$out/olaf.com"
