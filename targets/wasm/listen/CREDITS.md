# The built-in recording

`hungarian-dance-5.mp3` is the first 30 seconds of Johannes Brahms's Hungarian Dance No. 5,
played by the US Army Strings, from Musopen
(https://musopen.org/music/43805-hungarian-dance-no-5-in-f-sharp-minor-woo-1-string-orchestra-arr/).
The recording is in the public domain
(https://creativecommons.org/publicdomain/mark/1.0/). It comes from librosa/data
(`audio/Hungarian_Dance_number_5_-_Allegro_in_F_sharp_minor_(string_orchestra).hq.ogg` at
d151e04). `reference.h` holds its fingerprints, made by `olaf_mem store`, and `reference-next.olafpk` its
olaf-next packed index, made by `olaf_pack store` of the `olaf-rs-v0.2.0-next.1` pre-release.
`make.sh` rebuilds all three.

It replaced upstream's built-in excerpt on the demo site because that music repeats every four
seconds, so a microphone match started partway could follow the wrong repeat for a while.
`targets/wasm/match_tracker_test.mjs` finds no wrong offset on this one.
