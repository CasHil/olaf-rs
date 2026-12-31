import { LENGTH, Listening, type Phase } from "./listening.ts";

const ENOUGH_TONES = 20;
const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

type Message = [headline: string, why: string];
export interface Words { idle: Message; comparing: Message; found: string }

const seconds = (value: number) => `${value.toFixed(1)} seconds`;

const NOISY = 0.3;

export function openPage(words: Words, draw: (listening: Listening, now: number) => void): Listening {
	const log = $("log"), toggle = $("toggle"), status = $("status"), found = $("found");
	const player = $<HTMLAudioElement>("player"), play = $("play"), noise = $<HTMLInputElement>("noise");
	const message: Record<Phase, () => Message> = {
		idle: () => player.paused ? words.idle : ["Now press Start listening", "Olaf hears the song once you do."],
		listening: () => listening.heard.length > ENOUGH_TONES ? words.comparing : player.paused ? ["Now play the song out loud", "Headphones won’t work."] : ["Listening to the song", "Headphones won’t work."],
		found: () => [`${seconds(listening.position ?? LENGTH)} into the song`, listening.active.length > 1 ? after() : Number(noise.value) > NOISY ? "Noise hides some tones, but enough are left." : words.found],
		blocked: () => ["Olaf can’t hear anything", "Allow the microphone and try again."],
	};

	const say = (element: HTMLElement, text: string) => { if (element.textContent !== text) element.textContent = text; };
	const after = () => listening.active.map((matcher) => {
		const { after } = listening.reading(matcher);
		return `${matcher.name} ${after === null ? "is still listening" : `took ${after.toFixed(1)} s`}`;
	}).join(", ");

	const update = () => {
		document.body.dataset.phase = listening.phase;
		document.body.toggleAttribute("data-next-is-play", listening.phase === "listening" && player.paused);
		noise.disabled = !listening.sound;
		say(toggle, listening.active.length ? "Stop" : "Start listening");
		say(play, player.paused ? "Play the song" : "Pause the song");
		const [headline, why] = message[listening.phase]();
		say(status, headline);
		say(found, why);
	};

	const listening = new Listening(update, (line) => {
		const row = document.createElement("p");
		row.textContent = line;
		log.append(row);
		log.scrollTop = log.scrollHeight;
	});

	const tick = (now: number) => {
		update();
		listening.noise = Number(noise.value);
		listening.mixNoise();
		draw(listening, now);
		requestAnimationFrame(tick);
	};

	toggle.addEventListener("click", () => { if (listening.active.length) { player.pause(); noise.value = "0"; listening.stop(); } else void listening.start(); });
	for (const choice of document.querySelectorAll<HTMLInputElement>("[name=matcher]")) {
		choice.addEventListener("change", () => { void listening.choose(choice.value); });
	}
	play.addEventListener("click", () => { void (player.paused ? player.play() : player.pause()); });
	$("reports").addEventListener("click", ({ currentTarget }) => {
		log.hidden = !log.hidden;
		say(currentTarget as HTMLElement, log.hidden ? "Show every report" : "Hide the reports");
	});
	void fetch(player.src).then((r) => r.blob()).then((clip) => { if (player.paused) player.src = URL.createObjectURL(clip); });

	tick(performance.now());
	return listening;
}

export interface Sheet { pen: CanvasRenderingContext2D; width: number; height: number }

export function sheet(id: string): () => Sheet {
	const canvas = $<HTMLCanvasElement>(id), pen = canvas.getContext("2d")!;
	let width = 0, height = 0;
	const fit = () => {
		({ clientWidth: width, clientHeight: height } = canvas);
		canvas.width = Math.round(width * devicePixelRatio);
		canvas.height = Math.round(height * devicePixelRatio);
	};
	new ResizeObserver(fit).observe(canvas);
	fit();
	return () => {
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
