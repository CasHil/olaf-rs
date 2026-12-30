// The Olaf AudioWorklet: resamples the input to 16kHz and matches it against
// the fingerprints compiled into olaf.wasm. Create it with createOlafNode (olaf.js).
// With processorOptions.visualize it also posts the spectra and event points
// ({type: "spectrum"}) on Olaf's time-frequency grid ({type: "grid"}).
import { createResampler, instantiateOlaf } from "./olaf_wasm.js";

//The sample rate expected by Olaf
const targetSampleRate = 16000;

class OlafProcessor extends AudioWorkletProcessor {

	constructor(options) {
		super(options);

		const status = (message) => this.port.postMessage({ type: "status", message });
		//report through the port: worklet console output is not always visible
		const error = (message) => this.port.postMessage({ type: "status", error: message });

		this.resample = createResampler(sampleRate, targetSampleRate);
		if (sampleRate !== targetSampleRate) status("resampler ready (" + sampleRate + " -> " + targetSampleRate + "Hz)");

		const visualize = options.processorOptions.visualize === true;
		this.spectra = [];
		this.eventPoints = [];

		instantiateOlaf(options.processorOptions.wasmBytes, {
			onMatch: (match) => this.port.postMessage(match),
			onPrint: (text) => text.trim() && status(text.trim()),
			onSpectrum: visualize ? (blockIndex, magnitudes) => this.spectra.push({ blockIndex, magnitudes }) : null,
			onEventPoint: visualize ? (ep) => this.eventPoints.push(ep) : null,
		})
			.then((olaf) => {
				this.olaf = olaf;
				this.hop = new Float32Array(olaf.grid.stepSize);
				this.hopFilled = 0;
				this.audioBlockIndex = 0;
				this.addSample = (sample) => {
					this.hop[this.hopFilled++] = sample;
					if (this.hopFilled === this.hop.length) {
						this.audioBlockIndex = olaf.match(this.hop);
						this.hopFilled = 0;
					}
				};
				if (visualize) this.port.postMessage({ type: "grid", ...olaf.grid });
				status("olaf wasm ready");
			})
			.catch((err) => error("olaf wasm failed: " + err));

		this.processCalls = 0;
	}

	//Processes mono audio
	process(inputs) {
		//wait for the module to initialize, ignore when not ready
		if (this.olaf == null) {
			return true;
		}

		//mono first channel; inputs can be empty when the source has
		//ended or the microphone stream stopped
		const input = inputs.length > 0 && inputs[0].length > 0 ? inputs[0][0] : null;
		if (input == null || input.length === 0) {
			return true;
		}

		if (this.processCalls === 0) {
			//time: the audio context time of the first sample Olaf hears, stream time 0 of its matches
			this.port.postMessage({ type: "status", message: "processing audio", time: currentTime });
		}
		this.processCalls++;

		try {
			this.resample(input, this.addSample);
			//progress report roughly every 2.7s (128 samples per call at 48kHz)
			if (this.processCalls % 1000 === 0) {
				this.port.postMessage({ type: "status", message: "audio block index " + this.audioBlockIndex + " after " + this.processCalls + " calls" });
			}
		} catch (err) {
			if (!this.reportedError) {
				this.reportedError = true;
				this.port.postMessage({ type: "status", error: "wasm match call failed: " + err + (err && err.stack ? " | " + err.stack : "") });
			}
		}

		this.postSpectra();
		return true;
	}

	//Posts the spectra and event points of this render quantum in one message
	postSpectra() {
		if (this.spectra.length === 0 && this.eventPoints.length === 0) {
			return;
		}
		const bins = this.spectra.length > 0 ? this.spectra[0].magnitudes.length : 0;
		const magnitudes = new Float32Array(this.spectra.length * bins);
		this.spectra.forEach((spectrum, i) => magnitudes.set(spectrum.magnitudes, i * bins));
		this.port.postMessage({
			type: "spectrum",
			firstBlock: this.spectra.length > 0 ? this.spectra[0].blockIndex : -1,
			count: this.spectra.length,
			bins,
			magnitudes,
			eventPoints: this.eventPoints,
		}, [magnitudes.buffer]);
		this.spectra = [];
		this.eventPoints = [];
	}
}

// The same messages from olaf-live.wasm (rust/wasm-live), which resamples by itself.
class OlafLiveProcessor extends AudioWorkletProcessor {
	constructor(options) {
		super(options);
		const post = (message) => this.port.postMessage(message);
		const on_match = (match_count, query_time_start, query_time_stop, reference_time_start, reference_time_stop) =>
			post({ match_count, query_time_start, query_time_stop, match_name: "", match_id: 1, reference_time_start, reference_time_stop });
		WebAssembly.instantiate(options.processorOptions.wasmBytes, { env: { on_match } })
			.then(({ instance }) => {
				const { start, push, memory } = instance.exports;
				const input = start(sampleRate);
				if (input === 0) throw new Error("it can't resample " + sampleRate + "Hz");
				Object.assign(this, { push, memory, input, view: new Float32Array(memory.buffer) });
				post({ type: "status", message: "olaf wasm ready (" + sampleRate + " -> 16000Hz)" });
			})
			.catch((error) => post({ type: "status", error: "olaf wasm failed: " + error }));
		this.calls = 0;
	}

	process(inputs) {
		const samples = inputs[0]?.[0];
		if (!samples || !this.push) return true;
		if (this.calls === 0) this.port.postMessage({ type: "status", message: "processing audio", time: currentTime });
		this.calls++;
		if (this.view.buffer !== this.memory.buffer) this.view = new Float32Array(this.memory.buffer);
		this.view.set(samples, this.input / 4);
		const block = this.push(samples.length);
		if (this.calls % 1000 === 0) this.port.postMessage({ type: "status", message: "audio block index " + block + " after " + this.calls + " calls" });
		return true;
	}
}

registerProcessor("olaf-processor", OlafProcessor);
registerProcessor("olaf-live-processor", OlafLiveProcessor);

