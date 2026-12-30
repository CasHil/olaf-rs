declare const sampleRate: number;
declare const currentTime: number;
declare class AudioWorkletProcessor {
	readonly port: MessagePort;
}
declare function registerProcessor(name: string, processor: typeof AudioWorkletProcessor): void;

type Exports = { start(sampleRate: number): number; push(length: number): number; memory: WebAssembly.Memory };

class OlafNextProcessor extends AudioWorkletProcessor {
	olaf: Exports | null = null;
	input = 0;
	view = new Float32Array(0);
	calls = 0;
	peaks: number[] = [];

	constructor(options: { processorOptions: { wasmBytes: ArrayBuffer } }) {
		super();
		const on_match = (match_count: number, query_time_start: number, query_time_stop: number, reference_time_start: number, reference_time_stop: number) =>
			this.port.postMessage({ match_count, query_time_start, query_time_stop, match_name: "", match_id: 1, reference_time_start, reference_time_stop });
		WebAssembly.instantiate(options.processorOptions.wasmBytes, { env: { on_match, on_peak: (hop: number, bin: number) => { this.peaks.push(hop, bin); } } })
			.then(({ instance }) => {
				const olaf = instance.exports as Exports;
				this.input = olaf.start(sampleRate);
				if (this.input === 0) throw new Error("it can't resample " + sampleRate + "Hz");
				this.olaf = olaf;
				this.port.postMessage({ type: "status", message: "olaf wasm ready (" + sampleRate + " -> 16000Hz)" });
			})
			.catch((error) => this.port.postMessage({ type: "status", error: "olaf wasm failed: " + error }));
	}

	process(inputs: Float32Array[][]): boolean {
		const samples = inputs[0]?.[0];
		if (!samples || !this.olaf) return true;
		const { memory, push } = this.olaf;
		if (this.calls === 0) this.port.postMessage({ type: "status", message: "processing audio", time: currentTime });
		this.calls++;
		if (this.view.buffer !== memory.buffer) this.view = new Float32Array(memory.buffer);
		this.view.set(samples, this.input / 4);
		const block = push(samples.length);
		if (this.peaks.length) this.port.postMessage({ type: "peaks", peaks: this.peaks.splice(0) });
		if (this.calls % 1000 === 0) this.port.postMessage({ type: "status", message: "audio block index " + block + " after " + this.calls + " calls" });
		return true;
	}
}

registerProcessor("olaf-next-processor", OlafNextProcessor);
