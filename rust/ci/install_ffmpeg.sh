#!/bin/bash
set -euo pipefail

install_within() {
	sudo timeout --kill-after=10 "$1" bash -ec '
		dpkg --configure -a
		apt-get update -q
		apt-get install -yq --no-install-recommends ffmpeg
	'
}

mirrors=/etc/apt/apt-mirrors.txt
if ! install_within 90; then
	echo "::warning::Installing FFmpeg failed or took over 90 seconds. Trying again without the runner's own package mirror."
	if [ -f "$mirrors" ]; then sudo sed -i /azure/d "$mirrors"; fi
	install_within 600
fi
