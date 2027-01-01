# Browser demos

Open the [demo site](https://olaf.cashil.dev/) in a modern browser. It runs the
Rust modules of olaf-rs; upstream's C build is at
[jorensix.github.io/Olaf](https://jorensix.github.io/Olaf/). The audio stays on
your device.

- **Microphone match** listens for the compiled reference. Allow microphone access. Choose between olaf-next, which answers first, and the exact port of Olaf.
- **Live spectrogram** shows peaks from your microphone, a local file or the test excerpt.
- **Sample match** runs the known excerpt and a noise control.
- **Resampler test** compares the measured and expected sample rate ratios.

## Fingerprint inspector

The page shows a clip above the part of the song it comes from. Every dot is a loud tone, and the tones Olaf paired are light blue in both. The line at the bottom marks that part in the whole song.

Choose the noisy clip, the clip played 4% faster, or your own song and clip. A clip can also come from the microphone, up to 15 seconds. Files can be ten minutes long at most. Olaf analyzes the audio in WebAssembly in a worker with the Robust preset, which finds a clip that is faster, slower or higher too.

[Build the browser demos](webassembly.md)
