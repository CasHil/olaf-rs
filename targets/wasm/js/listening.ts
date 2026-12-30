import { createOlafNextNode, createOlafNode } from "./olaf.js";
import { MatchTracker } from "./match_tracker.js";

export const LENGTH = 30;
const SECONDS_PER_HOP = 256 / 16000;
const BIN_BITS = 9;

export type Phase = "idle" | "listening" | "found" | "blocked";
export interface Peak { time: number; pitch: number }
export interface Reading { position: number | null; agree: number; after: number | null }
interface Report { query_time_start: number; reference_time_start: number; match_count: number; time: number; type?: string; error?: string; message?: string }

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

const MATCHERS: Record<string, Matcher> = {
	next: new Matcher("olaf-next", createOlafNextNode, 1),
	olaf: new Matcher("Original", createOlafNode),
};

export class Listening {
	phase: Phase = "idle";
	choice = "next";
	active: Matcher[] = [];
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
		} catch (error) {
			this.log("No microphone: " + error);
			this.enter("blocked");
			return;
		}
		await this.connect();
	}

	stop() {
		this.turn++;
		Object.values(MATCHERS).forEach((matcher) => matcher.disconnect());
		this.source?.mediaStream.getTracks().forEach((track) => track.stop());
		void this.context?.close();
		this.context = this.source = null;
		this.active = [];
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
		this.startedAt = context.currentTime;
		this.enter("listening");
		try {
			for (const matcher of this.active) {
				const node = await matcher.create(context);
				if (turn !== this.turn) return;
				matcher.node = node;
				node.port.onmessage = ({ data }) => this.hear(matcher, data);
				this.source!.connect(node);
			}
		} catch (error) {
			if (turn !== this.turn) return;
			this.stop();
			this.log("Olaf didn't load: " + error);
		}
	}

	private hear(matcher: Matcher, report: Report) {
		if (report.type === "status") {
			if (report.time !== undefined) matcher.streamStart = report.time;
			if (report.error) this.log(report.error);
			return;
		}
		const now = this.context!.currentTime, seconds = now.toFixed(1);
		const followed = report.query_time_start ? matcher.tracker.add(report) : null;
		if (followed) {
			matcher.offset = followed.delta;
			matcher.agree = followed.match.match_count;
			matcher.after ??= now - this.startedAt;
			this.log(`${seconds} s: ${matcher.name} has ${matcher.agree} fingerprints that agree`);
		} else if (!report.query_time_start) {
			matcher.offset = null;
			this.log(`${seconds} s: ${matcher.name} has no match`);
		}
		this.enter(this.active.some(({ offset }) => offset !== null) ? "found" : "listening");
	}
}

export async function loadPeaks(): Promise<Peak[]> {
	const bytes = await (await fetch("listen/reference-next.peaks")).arrayBuffer();
	return [...new Uint32Array(bytes)].map((packed) => ({
		time: (packed >> BIN_BITS) * SECONDS_PER_HOP,
		pitch: Math.log2((packed & ((1 << BIN_BITS) - 1)) / 9) / Math.log2(470 / 9),
	}));
}
