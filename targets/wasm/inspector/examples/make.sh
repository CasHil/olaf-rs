#!/bin/sh
# Rebuilds the inspector's example audio from librosa/data (see CREDITS.md).
# Needs curl and ffmpeg.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL -o "$work/vibe-ace.ogg" \
	https://raw.githubusercontent.com/librosa/data/d151e0470d92f6bd3c8822e0f255e4376bdf6184/audio/Kevin_MacLeod_-_Vibe_Ace.hq.ogg
ff() { ffmpeg -nostdin -loglevel error -y "$@"; }
ff -i "$work/vibe-ace.ogg" -map 0:a -ac 1 -ar 44100 -b:a 96k "$here/vibe-ace.mp3"
ff -ss 20 -t 10 -i "$work/vibe-ace.ogg" -map 0:a -ac 1 "$work/clip.wav"
ff -f lavfi -i "anoisesrc=color=pink:amplitude=0.2:seed=7:sample_rate=44100:duration=10" "$work/noise.wav"
ff -i "$work/clip.wav" -i "$work/noise.wav" -filter_complex "amix=inputs=2:duration=first:normalize=0" \
	-b:a 96k "$here/vibe-ace-noisy.mp3"
ff -ss 35 -t 10.4 -i "$work/vibe-ace.ogg" \
	-af "pan=mono|c0=0.5*c0+0.5*c1,asetrate=44100*1.04,aresample=44100" -b:a 96k "$here/vibe-ace-faster.mp3"
