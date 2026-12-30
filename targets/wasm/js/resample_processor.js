import { createResampler } from "./olaf_wasm.js";

const TARGET_RATE = 16000;

class ResampleProcessor extends AudioWorkletProcessor {
	constructor(options) {
		super(options);
		this.resample = createResampler(sampleRate, TARGET_RATE);
		this.samplesIn = 0;
		this.samplesOut = 0;
	}

	process(inputs) {
		const input = inputs[0]?.[0];
		if (!input) return true;
		this.samplesIn += input.length;
		this.resample(input, () => this.samplesOut++);
		if (this.samplesIn % 12800 === 0) this.port.postMessage(this.samplesOut / this.samplesIn);
		return true;
	}
}

registerProcessor("resample-processor", ResampleProcessor);
