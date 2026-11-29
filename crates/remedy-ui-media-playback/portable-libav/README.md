# Portable elementary decoders

This directory builds a decoder library for H.264, AAC, and MP3 from FFmpeg
9.1. The same C calls work from a native program and an Emscripten worker.
Enable the opt-in `portable-libav` to use the shim in the Rust
player through a native library or a browser worker. The default playback
backends remain available.

## Build

Use the signed FFmpeg 9.1 release from the
[official download page](https://ffmpeg.org/download.html). Verify its
signature before extracting it. The SHA-256 of the verified xz archive is
`1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`.

Run from this directory with a POSIX shell and GNU make. Native mode needs the
target's C compiler. For a Windows DLL, use MinGW-w64 and MSYS2 GNU make in
an MSYS2 shell. Android mode needs `ANDROID_NDK_HOME` set to the NDK.
Use `TARGET` to select `aarch64-linux-android` (default),
`armv7-linux-androideabi`, or `x86_64-linux-android`. Set `ANDROID_API`
to the app's minimum Android API level if it differs from 26. Build one
`libremedy_avcodec.so` per ABI you package. Wasm mode needs Emscripten
4.0.21 on the shell's path.

```sh
sh build.sh native /path/to/ffmpeg-9.1 /path/to/native-out
sh build.sh android /path/to/ffmpeg-9.1 /path/to/arm64-v8a-out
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
on plain HTTP and uses the browser's Wasm SIMD support. The player uses the
audio output as its playback clock. It waits for the decoded audio format
before opening the audio sink and reports later format changes as errors.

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

This ABI bounds packet size, output dimensions, and audio sample counts.
Other pixel or audio layouts return `RU_AV_UNSUPPORTED`.

## Native player

Enable `remedy-ui/portable-libav` and pass a host from
`remedy_ui::playback::portable_native_host` to `Player::open` or `Player::empty`.
The constructor accepts the absolute path to a trusted library built from
the matching shim. Loading a native library runs code, so the application
must control which library it installs and loads.

The selected host uses the bundled decoders for HLS, the same Rust HLS
reader as the default host, and the platform's HTTP transport and audio
output. The decoder reports the first decoded PCM format before the player
opens its audio device. Other media continue through the platform host.

```sh
REMEDY_TEST_PORTABLE_LIBAV=/path/to/native-out/libremedy_avcodec.so \
  cargo test -p remedy-ui-media-playback --features portable-libav --test hls \
    portable_host_decodes_hls_and_restarts_after_seek -- --ignored
```

On a connected Android device or emulator, set `TARGET` to match the device
ABI and run the HTTPS HLS check from this directory. The check verifies H.264
I420 output, AAC and MP3 PCM output, and playback through the Rust player
before and after seeking.

```sh
TARGET=x86_64-linux-android REMEDY_TEST_PORTABLE_LIBAV=/path/to/libremedy_avcodec.so \
  bash ../tools/android-hls-check.sh
```
