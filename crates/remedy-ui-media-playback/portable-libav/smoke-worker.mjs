import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const [workerPath, packetPath] = process.argv.slice(2);
assert(workerPath && packetPath, 'usage: node smoke-worker.mjs WORKER.mjs PACKETS.json');
const workerUrl = pathToFileURL(resolve(workerPath));
const wasm = await readFile(new URL('./remedy_avcodec.wasm', workerUrl));
const streams = JSON.parse(await readFile(packetPath, 'utf8'));
globalThis.self = globalThis;
globalThis.location = workerUrl;
globalThis.fetch = async () => new Response(wasm, {
  headers: { 'content-type': 'application/wasm' }
});
globalThis.close = () => {};

function request(data) {
  return new Promise(resolve => {
    globalThis.postMessage = (message, transfer = []) => resolve(structuredClone(message, { transfer }));
    globalThis.onmessage({ data });
  });
}

for (const { codec, packets, extra } of streams) {
  // Each stream owns its worker instance, including a new decoder state.
  await import(workerUrl.href + '?stream=' + codec);
  const hasVideo = codec === 1;
  const configuration = Uint8Array.from(Buffer.from(extra, 'base64'));
  assert.deepEqual(await request(['configure', 0, hasVideo, hasVideo ? 0 : codec, configuration]),
    ['configured', 0]);
  let frames = 0;
  for (const [index, encoded] of packets.entries()) {
    const packet = Uint8Array.from(Buffer.from(encoded, 'base64')).buffer;
    const at = index * 40_000;
    const [kind, epoch, drained, samples] = await request(['packet', 0, hasVideo, at, at, packet]);
    assert.deepEqual([kind, epoch, drained], ['samples', 0, false]);
    for (const sample of samples) {
      assert.equal(sample[0], hasVideo ? 'video' : 'audio');
      assert(sample.at(-1).byteLength > 0);
      frames++;
    }
  }
  const [kind, epoch, drained, samples] = await request(['end', 0]);
  assert.deepEqual([kind, epoch, drained], ['samples', 0, true]);
  assert.equal(frames + samples.length, [0, 75, 142, 126][codec]);
  assert.deepEqual(await request(['flush', 1]), ['samples', 1, false, []]);
  const first = Uint8Array.from(Buffer.from(packets[0], 'base64')).buffer;
  const afterSeek = await request(['packet', 1, hasVideo, 0, 0, first]);
  assert.deepEqual(afterSeek.slice(0, 3), ['samples', 1, false]);
}

console.log('Portable decoder worker passed H.264, AAC and MP3 packet, drain and seek checks.');
