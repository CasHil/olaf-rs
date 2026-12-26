#!/bin/bash
set -euo pipefail
trees=()
while read -r path; do
	[[ -z $path ]] || trees+=("$(git rev-parse --verify "HEAD:${path#/}")")
done
echo "key=$(printf '%s\n' "${trees[@]}" | sha256sum | cut -c1-32)"
