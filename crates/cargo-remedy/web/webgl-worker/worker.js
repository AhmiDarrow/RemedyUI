import init, { open } from './remedy-webgl-worker-wasm.js';

let started = false;
let renderer;

self.onmessage = async ({ data }) => {
  try {
    if (!Array.isArray(data)) throw new Error('Invalid WebGL worker message');
    if (data[0] === 'init') {
      if (started || !(data[1] instanceof OffscreenCanvas)) {
        throw new Error('Invalid WebGL worker initialization');
      }
      started = true;
      await init();
      renderer = await open(data[1]);
      self.postMessage(['ready']);
      return;
    }
    if (data[0] !== 'frame' || renderer === undefined ||
        !Number.isInteger(data[1]) || data[1] < 0 || data[1] > 0xffffffff ||
        !(data[2] instanceof ArrayBuffer)) {
      throw new Error('Invalid WebGL worker frame');
    }
    renderer.present(new Uint8Array(data[2]));
    self.postMessage(['ack', data[1]]);
  } catch (error) {
    self.postMessage(['error', String(error)]);
    self.close();
  }
};
