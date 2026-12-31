import { decode, findClip, type Answer, type Sound } from "./match.ts";

export interface Scene { song: Sound; clip: Sound; answer: Answer }
export interface Head { sound: "song" | "clip" | null; time: number }
export interface Picture { wait(): void; show(scene: Scene): void; draw(scene: Scene, head: Head): void }

export const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
export const say = (id: string, text: string) => { const element = $(id); if (element.textContent !== text) element.textContent = text; };
export const clock = (time: number) => `${Math.floor(Math.round(time) / 60)}:${String(Math.round(time) % 60).padStart(2, "0")}`;
export const inSong = ({ answer: { found } }: Scene, time: number) => (found?.offset ?? 0) + time * (found?.stretch ?? 1);

const EXAMPLES: Record<string, string> = { noisy: "vibe-ace-noisy.mp3", faster: "vibe-ace-faster.mp3" };
const SONG = "vibe-ace.mp3";
const REASON: Record<string, string> = { noisy: "The noise can’t hide the song’s loudest tones.", faster: "4% faster, but the same pattern of tones.", own: "The loudest tones there are the same." };
export const reason = () => REASON[document.body.dataset.choice!]!;
const LONGEST_RECORDING = 15_000;

export function openPage(picture: Picture) {
	const player = new Audio();
	const answers = new Map<string, Promise<Scene>>();
	const own: { song: Sound | null; clip: Sound | null } = { song: null, clip: null };
	let scene: Scene | null = null, playing: Head["sound"] = null, choice = "";

	const example = async (file: string) => decode(await (await fetch(new URL(`./examples/${file}`, import.meta.url))).blob(), "Vibe Ace");
	let song: Promise<Sound> | null = null;
	const open = (key: string) => {
		if (!answers.has(key)) answers.set(key, Promise.all([song ??= example(SONG), example(EXAMPLES[key]!)]).then(async ([song, clip]) => ({ song, clip, answer: await findClip(song, clip) })));
		return answers.get(key)!;
	};

	const stop = () => { player.pause(); playing = null; };
	const problem = (error: unknown) => { document.body.dataset.state = "problem"; say("problem", error instanceof Error ? error.message : String(error)); };
	const present = async (coming: Promise<Scene>) => {
		const mine = choice;
		stop();
		scene = null;
		document.body.dataset.state = "searching";
		picture.wait();
		try {
			const ready = await coming;
			if (mine !== choice) return;
			scene = ready;
			document.body.dataset.state = ready.answer.found ? "found" : "lost";
			picture.show(ready);
			for (const key of Object.keys(EXAMPLES)) void open(key);
		} catch (error) { if (mine === choice) problem(error); }
	};

	const choose = (next: string) => {
		choice = next;
		document.body.dataset.choice = next;
		if (next !== "own") { void present(open(next)); return; }
		stop();
		scene = null;
		document.body.dataset.state = "asking";
		tryOwn();
	};
	const tryOwn = () => {
		say("own-song-name", own.song?.name ?? "The whole song");
		say("own-clip-name", own.clip?.name ?? "A few seconds of it, up to 15");
		say("own-next", own.song ? "Now choose a clip" : "Choose a song first");
		const { song, clip } = own;
		if (song && clip) void present(findClip(song, clip).then((answer) => ({ song, clip, answer })));
	};
	const take = async (which: "song" | "clip", file: Blob, name: string) => {
		say(`own-${which}-name`, "Reading…");
		try { own[which] = await decode(file, name); tryOwn(); }
		catch (error) { say(`own-${which}-name`, error instanceof Error && error.message.startsWith("That’s") ? error.message : "This browser can’t read that file."); }
	};
	for (const which of ["song", "clip"] as const) {
		$<HTMLInputElement>(`own-${which}`).addEventListener("change", ({ currentTarget }) => {
			const file = (currentTarget as HTMLInputElement).files?.[0];
			if (file) void take(which, file, file.name);
		});
	}

	let recorder: MediaRecorder | null = null;
	$("record").addEventListener("click", async () => {
		if (recorder) { recorder.stop(); return; }
		try {
			const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false } });
			const chunks: Blob[] = [], recording = recorder = new MediaRecorder(stream);
			const limit = setTimeout(() => recording.stop(), LONGEST_RECORDING);
			recording.ondataavailable = ({ data }) => { chunks.push(data); };
			recording.onstop = () => {
				clearTimeout(limit);
				recorder = null;
				stream.getTracks().forEach((track) => track.stop());
				say("record", "Record");
				void take("clip", new Blob(chunks, { type: recording.mimeType }), "Your recording");
			};
			recording.start();
			say("record", "Stop");
		} catch { say("own-clip-name", "Allow the microphone and try again."); }
	});

	for (const input of document.querySelectorAll<HTMLInputElement>("[name=clip]")) input.addEventListener("change", () => choose(input.value));

	for (const button of document.querySelectorAll<HTMLButtonElement>("[data-play]")) {
		button.addEventListener("click", () => {
			if (!scene) return;
			const which = button.dataset.play as "song" | "clip";
			if (playing === which && !player.paused) { stop(); return; }
			playing = which;
			player.src = scene[which].url;
			player.dataset.until = String(Number(button.dataset.from ?? 0) + scene.clip.duration * (scene.answer.found?.stretch ?? 1));
			player.currentTime = which === "song" ? Number(button.dataset.from ?? 0) : 0;
			void player.play();
		});
	}
	player.addEventListener("ended", stop);

	const frame = () => {
		for (const button of document.querySelectorAll<HTMLButtonElement>("[data-play]")) button.toggleAttribute("data-on", button.dataset.play === playing && !player.paused);
		if (scene?.answer.found && playing === "song" && player.currentTime > Number(player.dataset.until)) stop();
		if (scene) picture.draw(scene, { sound: playing, time: player.currentTime });
		requestAnimationFrame(frame);
	};
	document.querySelector<HTMLInputElement>("[value=noisy]")!.checked = true;
	choose("noisy");
	frame();
}

export interface Sheet { pen: CanvasRenderingContext2D; width: number; height: number }
export function sheet(id: string): () => Sheet {
	const canvas = $<HTMLCanvasElement>(id), pen = canvas.getContext("2d")!;
	return () => {
		const { clientWidth: width, clientHeight: height } = canvas;
		const across = Math.round(width * devicePixelRatio), down = Math.round(height * devicePixelRatio);
		if (canvas.width !== across || canvas.height !== down) { canvas.width = across; canvas.height = down; }
		pen.setTransform(devicePixelRatio, 0, 0, devicePixelRatio, 0, 0);
		pen.clearRect(0, 0, width, height);
		return { pen, width, height };
	};
}
export function dot(pen: CanvasRenderingContext2D, x: number, y: number, radius: number) {
	pen.beginPath();
	pen.arc(x, y, radius, 0, Math.PI * 2);
	pen.fill();
}
export const colour = (name: string) => getComputedStyle(document.body).getPropertyValue(name).trim();
