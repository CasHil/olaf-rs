import { createOlafNextNode, createOlafNode } from "./olaf.js";
import { MatchTracker } from "./match_tracker.js";

export const LENGTH = 30;
export const SECONDS_PER_HOP = 256 / 16000;
const BIN_BITS = 9, LOWEST = 9, HIGHEST = 470;
const KEEP_HOPS = Math.ceil(12 / SECONDS_PER_HOP);
const WHITE_NOISE_LOUDNESS = 1 / Math.sqrt(3);

export type Phase = "idle" | "listening" | "found" | "blocked";
export interface Peak { hop: number; bin: number }
export interface Reading { position: number | null; agree: number; after: number | null }
interface Report { peaks?: number[]; query_time_start: number; reference_time_start: number; match_count: number; time: number; type?: string; error?: string; message?: string }

class Matcher {
	name: string;
	create: (context: AudioContext) => Promise<AudioWorkletNode>;
	tracker: MatchTracker;
	node: AudioWorkletNode | null = null;
	offset: number | null = null;
	streamStart = 0;
	agree = 0;
	after: number | null = null;

	constructor(name: string, create: (context: AudioContext) => Promise<AudioWorkletNode>, minReports?: number) {
		this.name = name;
		this.create = create;
		this.tracker = new MatchTracker({ length: LENGTH, minReports });
	}

	reset() {
		this.tracker.reset();
		this.offset = null;
		this.agree = 0;
		this.after = null;
	}

	disconnect() {
		if (this.node) {
			this.node.port.onmessage = null;
			this.node.disconnect();
		}
		this.node = null;
		this.reset();
	}
}

const NEXT = new Matcher("olaf-next", createOlafNextNode, 1);
const MATCHERS: Record<string, Matcher> = {
	next: NEXT,
	olaf: new Matcher("Original", createOlafNode),
};

export class Listening {
	phase: Phase = "idle";
	choice = "next";
	active: Matcher[] = [];
	heard: Peak[] = [];
	noise = 0;
	sound: AnalyserNode | null = null;
	private music: AnalyserNode | null = null;
	private noiseGain: GainNode | null = null;
	private loudness = 0;
	private context: AudioContext | null = null;
	private source: MediaStreamAudioSourceNode | null = null;
	private startedAt = 0;
	private turn = 0;
	private changed: () => void;
	private log: (line: string) => void;

	constructor(changed: () => void, log: (line: string) => void) {
		this.changed = changed;
		this.log = log;
	}

	get chosen(): Matcher[] {
		return this.choice === "both" ? Object.values(MATCHERS) : [MATCHERS[this.choice]!];
	}

	reading(matcher: Matcher): Reading {
		const position = matcher.offset === null || !this.context ? null
			: Math.min(LENGTH, Math.max(0, this.context.currentTime - matcher.streamStart + matcher.offset));
		return { position, agree: matcher.agree, after: matcher.after };
	}

	get hop(): number {
		return this.context ? Math.max(0, (this.context.currentTime - NEXT.streamStart) / SECONDS_PER_HOP) : 0;
	}

	get shift(): number | null {
		const position = this.position;
		return position === null || position >= LENGTH ? null : Math.round(position / SECONDS_PER_HOP - this.hop);
	}

	mixNoise() {
		if (!this.music || !this.noiseGain) return;
		const samples = new Float32Array(this.music.fftSize);
		this.music.getFloatTimeDomainData(samples);
		const now = Math.sqrt(samples.reduce((sum, sample) => sum + sample * sample, 0) / samples.length);
		this.loudness += (now - this.loudness) * 0.02;
		this.noiseGain.gain.value = this.noise * this.loudness / WHITE_NOISE_LOUDNESS;
	}

	get position(): number | null {
		for (const matcher of this.active) {
			const { position } = this.reading(matcher);
			if (position !== null) return position;
		}
		return null;
	}

	async start() {
		const turn = ++this.turn;
		try {
			const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: false, noiseSuppression: false, autoGainControl: false } });
			if (turn !== this.turn) { stream.getTracks().forEach((track) => track.stop()); return; }
			this.context = new AudioContext();
			this.source = this.context.createMediaStreamSource(stream);
			this.mix(this.context, this.source);
		} catch (error) {
			this.log("No microphone: " + error);
			this.enter("blocked");
			return;
		}
		await this.connect();
	}

	private mix(context: AudioContext, source: AudioNode) {
		this.loudness = 0;
		this.music = context.createAnalyser();
		this.sound = new AnalyserNode(context, { fftSize: 4096, smoothingTimeConstant: 0 });
		this.noiseGain = new GainNode(context, { gain: 0 });
		const hiss = context.createBuffer(1, context.sampleRate * 2, context.sampleRate);
		hiss.copyToChannel(Float32Array.from({ length: hiss.length }, () => Math.random() * 2 - 1), 0);
		const noise = new AudioBufferSourceNode(context, { buffer: hiss, loop: true });
		source.connect(this.music);
		source.connect(this.sound);
		noise.connect(this.noiseGain).connect(this.sound);
		noise.start();
	}

	stop() {
		this.turn++;
		Object.values(MATCHERS).forEach((matcher) => matcher.disconnect());
		this.source?.mediaStream.getTracks().forEach((track) => track.stop());
		void this.context?.close();
		this.context = this.source = this.sound = this.music = this.noiseGain = null;
		this.active = [];
		this.heard = [];
		this.enter("idle");
	}

	async choose(choice: string) {
		this.choice = choice;
		if (this.context) await this.connect();
		else this.changed();
	}

	private enter(phase: Phase) {
		this.phase = phase;
		this.changed();
	}

	private async connect() {
		const context = this.context!, turn = ++this.turn;
		Object.values(MATCHERS).forEach((matcher) => matcher.disconnect());
		this.active = this.chosen;
		this.heard = [];
		this.startedAt = context.currentTime;
		this.enter("listening");
		try {
			for (const matcher of new Set([NEXT, ...this.active])) {
				const node = await matcher.create(context);
				if (turn !== this.turn) return;
				matcher.node = node;
				node.port.onmessage = ({ data }) => this.hear(matcher, data);
				this.sound!.connect(node);
			}
		} catch (error) {
			if (turn !== this.turn) return;
			this.stop();
			this.log("Olaf didn't load: " + error);
		}
	}

	private keep(peaks: number[]) {
		for (let i = 0; i < peaks.length; i += 2) this.heard.push({ hop: peaks[i]!, bin: peaks[i + 1]! });
		const oldest = this.heard.at(-1)!.hop - KEEP_HOPS;
		while (this.heard[0]!.hop < oldest) this.heard.shift();
	}

	private hear(matcher: Matcher, report: Report) {
		if (report.peaks) {
			this.keep(report.peaks);
			return;
		}
		if (report.type === "status") {
			if (report.time !== undefined) {
				matcher.streamStart = report.time;
				this.log(`${matcher.name}: processing audio`);
			}
			if (report.error) this.log(report.error);
			return;
		}
		if (!this.active.includes(matcher)) return;
		const now = this.context!.currentTime, seconds = now.toFixed(1);
		const followed = report.query_time_start ? matcher.tracker.add(report) : null;
		if (followed) {
			matcher.offset = followed.delta;
			matcher.agree = followed.match.match_count;
			matcher.after ??= now - this.startedAt;
			this.log(`${seconds} s: ${matcher.name} has ${matcher.agree} pairs of tones that fit`);
		} else if (!report.query_time_start) {
			matcher.offset = null;
			this.log(`${seconds} s: ${matcher.name} has no match`);
		}
		this.enter(this.active.some(({ offset }) => offset !== null) ? "found" : "listening");
	}
}

export const pitch = (bin: number) => Math.log(Math.max(LOWEST, bin) / LOWEST) / Math.log(HIGHEST / LOWEST);
export const binAt = (pitch: number) => LOWEST * (HIGHEST / LOWEST) ** pitch;

export async function loadPeaks(): Promise<Peak[]> {
	const bytes = await (await fetch("listen/reference-next.peaks")).arrayBuffer();
	return [...new Uint32Array(bytes)].map((packed) => ({ hop: packed >> BIN_BITS, bin: packed & ((1 << BIN_BITS) - 1) }));
}

export class Song {
	readonly peaks: Peak[];
	private at = new Map<number, number>();

	constructor(peaks: Peak[]) {
		this.peaks = peaks;
		peaks.forEach(({ hop, bin }, i) => this.at.set(hop * 1024 + bin, i));
	}

	twin({ hop, bin }: Peak, shift: number): number | undefined {
		for (const late of [0, -1, 1]) for (const high of [0, -1, 1]) {
			const found = this.at.get((hop + shift + late) * 1024 + bin + high);
			if (found !== undefined) return found;
		}
		return undefined;
	}
}
