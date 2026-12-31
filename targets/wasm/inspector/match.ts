import type { Track } from "./track.ts";

export interface Tone { time: number; pitch: number; power: number }
export interface Sound { name: string; url: string; duration: number; samples: Float32Array }
export interface Found { offset: number; stretch: number }
export interface Answer { song: Tone[]; clip: Tone[]; found: Found | null; pairs: [clip: number, song: number][] }

const RATE = 16000;
const LONGEST = 600;
const LOWEST = Math.log2(95), OCTAVES = Math.log2(4100) - LOWEST;
const FINDS_NOISY_AND_FASTER_CLIPS = 4;

export async function decode(file: Blob, name: string): Promise<Sound> {
	const audio = await new OfflineAudioContext(1, 1, RATE).decodeAudioData(await file.arrayBuffer());
	if (audio.duration > LONGEST) throw new Error("That’s longer than 10 minutes. Try a shorter one.");
	const samples = new Float32Array(audio.length);
	for (let channel = 0; channel < audio.numberOfChannels; channel++) {
		audio.getChannelData(channel).forEach((sample, i) => { samples[i]! += sample / audio.numberOfChannels; });
	}
	return { name, url: URL.createObjectURL(file), duration: audio.duration, samples };
}

const tones = ({ peaks, step, hz }: Track): Tone[] => peaks.map(({ frame, bin, power }) => ({ power, time: frame * step, pitch: (Math.log2(hz[bin]!) - LOWEST) / OCTAVES }));

export function findClip(song: Sound, clip: Sound): Promise<Answer> {
	const worker = new Worker(new URL("./analysis-worker.js", import.meta.url), { type: "module" });
	const tracks: Record<string, Track> = {};
	let answer: Pick<Answer, "found" | "pairs"> = { found: null, pairs: [] };
	return new Promise<Answer>((resolve, reject) => {
		worker.onerror = () => reject(new Error("Olaf couldn’t start in this browser."));
		worker.onmessage = ({ data }) => {
			if (data.type === "error") reject(new Error(data.message));
			if (data.type === "track") tracks[data.id] = data.visual;
			if (data.type === "match" && data.result) {
				const points = (id: string) => new Map(tracks[id]!.edges.map((edge) => [edge.id, edge.points]));
				const inClip = points("clip"), inSong = points("song"), pairs = new Map<string, [number, number]>();
				for (const [from, to] of data.edges) {
					inClip.get(from)?.forEach((point, i) => { const other = inSong.get(to)?.[i]; if (other !== undefined) pairs.set(`${point}:${other}`, [point, other]); });
				}
				answer = { found: { offset: data.result.offset, stretch: data.result.timeFactor }, pairs: [...pairs.values()] };
			}
			if (data.type === "finished") resolve({ song: tones(tracks.song!), clip: tones(tracks.clip!), ...answer });
		};
		for (const [id, { samples }] of Object.entries({ song, clip })) worker.postMessage({ type: "input", id, pcm: samples });
		worker.postMessage({ type: "analyse", revision: 0, strategy: FINDS_NOISY_AND_FASTER_CLIPS, reference: "song", ids: ["song", "clip"] });
	}).finally(() => worker.terminate());
}
