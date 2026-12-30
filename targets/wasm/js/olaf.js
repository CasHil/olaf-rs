// Creates the Olaf AudioWorklet node. The wasm module is fetched here, on the
// main thread (worklets cannot fetch), and handed to the processor. With
// visualize the node also posts spectra and event points (see olaf_processor.js).
// wasm names another module next to this file with the same exports, such as
// olaf-next.wasm on the demo site (rust/wasm-next).
export function createOlafNode(audioContext, { visualize = false, wasm = "olaf.wasm" } = {}) {
	return createNode(audioContext, "olaf-processor", wasm, { visualize });
}

// Creates a node that posts the same messages from olaf-live.wasm (rust/wasm-live), the
// matcher that reports as soon as it is sure.
export function createLiveNode(audioContext) {
	return createNode(audioContext, "olaf-live-processor", "olaf-live.wasm", {});
}

async function createNode(audioContext, processor, wasm, options) {
	const [wasmBytes] = await Promise.all([
		fetch(new URL(wasm, import.meta.url)).then((response) => {
			if (!response.ok) throw new Error("fetching " + wasm + " failed: " + response.status + " (run rust/wasm/build_site.sh)");
			return response.arrayBuffer();
		}),
		audioContext.audioWorklet.addModule(new URL("olaf_processor.js", import.meta.url).href),
	]);
	return new AudioWorkletNode(audioContext, processor, {
		numberOfInputs: 1,
		numberOfOutputs: 0,
		processorOptions: { wasmBytes, ...options },
	});
}
