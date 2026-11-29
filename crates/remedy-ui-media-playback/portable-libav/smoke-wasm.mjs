import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [modulePath, packetPath] = process.argv.slice(2);
assert(modulePath && packetPath, "usage: node smoke-wasm.mjs LIBRARY.mjs PACKETS.json");
// Emscripten's worker build otherwise does not require Node-specific APIs.
globalThis.self = globalThis;
globalThis.location = pathToFileURL(resolve(modulePath));
const { default: init } = await import(globalThis.location.href);
const wasm = await readFile(new URL("./remedy_avcodec.wasm", globalThis.location));
const lib = await init({ wasmBinary: wasm });
const streams = JSON.parse(await readFile(packetPath, "utf8"));
const deallocate = lib._free;
const allocate = (length) => {
    const ptr = lib._malloc(length);
    assert(ptr);
    return ptr;
};
const decoderPtr = allocate(4);
const meta = allocate(20);
const scratchBytes = 176 * 100;
const scratch = allocate(scratchBytes);
const bytes = (encoded) => Buffer.from(encoded, "base64");
const u32 = (ptr, offset = 0) =>
    new DataView(lib.HEAPU8.buffer).getUint32(ptr + offset, true);

try {
    const counts = [];
    for (const { codec, packets, extra: encodedExtra } of streams) {
        const extra = bytes(encodedExtra);
        const src = allocate(65536);
        let decoder = 0;
        try {
            lib.HEAPU8.set(extra, src);
            assert.equal(lib._ru_av_open(codec, src, extra.length, decoderPtr), 0);
            decoder = u32(decoderPtr);
            assert(decoder);
            const copyOutput = () => {
                assert(lib._ru_av_timestamp(decoder) >= 0n);
                if (codec === 1) {
                    assert.equal(lib._ru_av_get_video(decoder, meta), 0);
                    assert.deepEqual([u32(meta), u32(meta, 4), u32(meta, 8)], [176, 100, 1]);
                    for (let plane = 0; plane < 3; plane++) {
                        const length = plane === 0 ? 17600 : 4400;
                        assert.equal(lib._ru_av_copy_plane(decoder, plane, scratch, length - 1), -1);
                        assert.equal(lib._ru_av_copy_plane(decoder, plane, scratch, length), 0);
                    }
                } else {
                    assert.equal(lib._ru_av_get_audio(decoder, meta), 0);
                    assert(u32(meta) > 0);
                    const samples = u32(meta, 4) * u32(meta, 8);
                    assert(samples > 0 && samples * 4 <= scratchBytes);
                    assert.equal(lib._ru_av_copy_audio(decoder, scratch, samples - 1), -1);
                    assert.equal(lib._ru_av_copy_audio(decoder, scratch, samples), 0);
                }
            };
            let count = 0;
            const receive = () => {
                let status;
                while ((status = lib._ru_av_receive(decoder)) === 0) {
                    copyOutput();
                    count++;
                }
                return status;
            };
            for (const [index, encoded] of packets.entries()) {
                const packet = bytes(encoded);
                assert(packet.length > 0 && packet.length <= 65536);
                lib.HEAPU8.set(packet, src);
                const ts = BigInt(index) * 40_000n;
                assert.equal(lib._ru_av_submit(decoder, src, packet.length, ts, ts), 0);
                assert.equal(receive(), 1);
            }
            assert.equal(lib._ru_av_drain(decoder), 0);
            assert.equal(receive(), 2);
            lib._ru_av_flush(decoder);
            assert.equal(lib._ru_av_timestamp(decoder), -(1n << 63n));
            const packet = bytes(packets[0]);
            lib.HEAPU8.set(packet, src);
            assert.equal(lib._ru_av_submit(decoder, src, packet.length, 0n, 0n), 0);
            counts.push(count);
        } finally {
            lib._ru_av_close(decoder);
            deallocate(src);
        }
    }
    assert(counts[0] === 75 && counts[1] > 0 && counts[2] > 0);
    console.log(counts.join(", ") + " H.264, AAC, and MP3 output frames");
} finally {
    deallocate(scratch);
    deallocate(meta);
    deallocate(decoderPtr);
}
