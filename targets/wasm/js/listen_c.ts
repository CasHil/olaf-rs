import { binAt, LENGTH, loadPeaks, pitch, SECONDS_PER_HOP, Song } from "./listening.ts";
import { colour, dot, openPage, sheet } from "./listen_page.ts";

const WHOLE = LENGTH / SECONDS_PER_HOP;
const SHOWN = 6 / SECONDS_PER_HOP;
const song = new Song(await loadPeaks());
const [paper, matched, kept] = [colour("--panel"), colour("--sunflower"), colour("--known")];
const slider = document.getElementById("noise") as HTMLInputElement;
const picture = document.createElement("canvas"), brush = picture.getContext("2d", { willReadFrequently: false })!;
const TALL = 160, WIDE = Math.round(SHOWN);
[picture.width, picture.height] = [WIDE, TALL];
const drawSound = sheet("sound"), drawKept = sheet("kept"), drawSong = sheet("whole");
let column = 0;
const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const [dark, light] = [rgb(paper), [255, 255, 255]];

const paint = (sound: AnalyserNode, hop: number) => {
	const levels = new Float32Array(sound.frequencyBinCount);
	sound.getFloatFrequencyData(levels);
	const perBin = 16000 / 1024 / (sound.context.sampleRate / sound.fftSize);
	const strip = brush.createImageData(1, TALL);
	for (let y = 0; y < TALL; y++) {
		const level = levels[Math.round(binAt(1 - y / TALL) * perBin)] ?? -120;
		const bright = Math.min(1, Math.max(0, (level + 100) / 72)) ** 2.6;
		for (let i = 0; i < 3; i++) strip.data[y * 4 + i] = dark[i]! + (light[i]! - dark[i]!) * bright;
		strip.data[y * 4 + 3] = 255;
	}
	for (; column <= hop; column++) brush.putImageData(strip, column % WIDE, 0);
};

const example = new Image();
example.src = "listen/sound.webp";
const NOISY = 0.3;

openPage({
	idle: ["Only the loudest tones stay", "Olaf forgets the rest, and still knows the song."],
	comparing: ["Are these tones in the song?", "Olaf looks up only the loudest ones."],
	found: () => Number(slider.value) > NOISY ? "Noise hides some tones, but enough are left." : "The yellow tones are at that spot in the song.",
}, (listening) => {
	listening.noise = Number(slider.value);
	listening.mixNoise();
	if (listening.phase === "idle" && column) slider.value = "0";
	const { sound, shift } = listening, idle = listening.phase === "idle" || !sound;
	const hop = idle ? SHOWN : listening.hop, from = Math.max(0, hop - SHOWN);
	const top = drawSound(), low = drawKept(), all = drawSong(), twins = new Set<number>();
	if (sound) paint(sound, Math.floor(hop));
	else if (column) { column = 0; brush.clearRect(0, 0, WIDE, TALL); }

	const seam = column % WIDE, cut = (WIDE - seam) / WIDE * top.width;
	if (!sound) { if (example.complete && example.naturalWidth) top.pen.drawImage(example, 0, 0, top.width, top.height); }
	else if (column <= WIDE) top.pen.drawImage(picture, 0, 0, top.width, top.height);
	else {
		top.pen.drawImage(picture, seam, 0, WIDE - seam, TALL, 0, 0, cut, top.height);
		if (seam) top.pen.drawImage(picture, 0, 0, seam, TALL, cut, 0, top.width - cut, top.height);
	}
	const height = (bin: number, { height }: { height: number }) => (1 - pitch(bin)) * (height - 12) + 6;
	for (const peak of idle ? song.peaks : listening.heard) {
		if (peak.hop < from || peak.hop > hop) continue;
		const twin = shift === null ? undefined : song.twin(peak, shift);
		if (twin !== undefined) twins.add(twin);
		low.pen.fillStyle = twin === undefined ? kept : matched;
		dot(low.pen, (peak.hop - from) / SHOWN * low.width, height(peak.bin, low), twin === undefined ? 2 : 3);
	}
	song.peaks.forEach((peak, i) => {
		all.pen.fillStyle = twins.has(i) ? matched : kept;
		dot(all.pen, peak.hop / WHOLE * all.width, height(peak.bin, all), twins.has(i) ? 1.7 : 1.1);
	});
	if (shift !== null) {
		all.pen.fillStyle = matched;
		all.pen.fillRect((hop + shift) / WHOLE * all.width, 0, 2, all.height);
	}
});
