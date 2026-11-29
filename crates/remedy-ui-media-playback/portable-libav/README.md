# Portable elementary decoders

This directory builds a decoder library for H.264, AAC, and MP3 from FFmpeg
9.1. The same C calls work from a native program and an Emscripten worker. The
browser player can use the shim as its elementary decoder through an opt-in
worker. The default playback backends remain available.

## Build

Use the signed FFmpeg 9.1 release from the
[official download page](https://ffmpeg.org/download.html). Verify its
signature before extracting it. The SHA-256 of the verified xz archive is
`1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`.

Run from this directory with a POSIX shell and GNU make. Native mode needs the
target's C compiler. Use MinGW-w64 under an MSYS shell for a Windows DLL. Wasm
mode needs Emscripten 4.0.21 on the shell's path.

```sh
sh build.sh native /path/to/ffmpeg-9.1 /path/to/native-out
sh build.sh wasm /path/to/ffmpeg-9.1 /path/to/wasm-out
python3 smoke.py --native /path/to/native-out/libremedy_avcodec.so
python3 smoke.py --packets /path/to/packets.json
node smoke-wasm.mjs /path/to/wasm-out/remedy_avcodec.mjs /path/to/packets.json
node smoke-worker.mjs /path/to/wasm-out/remedy-portable-codec-worker.mjs /path/to/packets.json
```

The smoke test needs FFprobe to enumerate access units from the repository's
elementary stream fixtures. The library itself links libavcodec and libavutil
with only the three enabled decoders. It does not fetch, demux, encode, or
launch a process. Native mode produces a platform shared library. Wasm mode
produces an ES module factory plus its SIMD-enabled `.wasm` file, which belong
together in the worker's assets. It uses a single Wasm thread and has no
shared-memory requirement.

## Browser playback

Enable the playback crate's `portable-libav` feature and select
`WebBackend::Portable` in the Rust player's options. For a manual web package,
serve all three generated worker assets from the same directory and origin.
Set the worker URL before the app initializes:

```js
globalThis.__remedyPortableCodecWorker =
    new URL('./remedy-portable-codec-worker.mjs', import.meta.url).href;
```

The portable browser backend accepts HLS URLs. It uses the Rust HLS reader to
fetch and demux streams, decodes in its own worker, and sends decoded pictures
and PCM to the Rust player. WebAudio provides sound output. The decoder works
on plain HTTP and uses the browser's Wasm SIMD support.

## Adapter contract

Pass complete H.264 Annex B access units, AAC raw payloads with their
AudioSpecificConfig supplied on open, and complete MP3 frames. The HLS reader
already supplies these units. Packet PTS and DTS are in microseconds. Each
handle belongs to one sequence of calls and must be closed by its owner.

Drain available output after submitting each packet. If submit returns
`RU_AV_AGAIN`, receive available frames and retry the same input. Send an
end-of-stream signal with `ru_av_drain` and receive until `RU_AV_END`. Seeking
uses `ru_av_flush` before submitting a new keyframe. Each received frame
exposes tightly packed 8-bit I420 or NV12 planes, or interleaved float32 audio,
through copying functions. A new receive or flush invalidates the previous
frame. The caller owns the buffer and can transfer it when copying finishes.

This first ABI bounds packet size, output dimensions, and audio sample counts.
Other pixel or audio layouts return `RU_AV_UNSUPPORTED`. The browser adapter
keeps the audio device as its playback clock. It waits for the decoded audio
format before opening the audio sink, and reports later audio format changes
as errors.
