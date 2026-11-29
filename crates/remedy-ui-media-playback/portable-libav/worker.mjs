import initialize from './remedy_avcodec.mjs';

// The page sends elementary packets. The worker has no source URL, network reader,
// WebCodecs object, or platform decoder. Its only outputs are owned YUV/PCM buffers.
const MAX_PACKET = 8 * 1024 * 1024;
const MAX_OUTPUT = 64 * 1024 * 1024;
const MAX_FRAMES = 32;
const AGAIN = 1;
const END = 2;
let lib;
let video = 0;
let audio = 0;

function withMemory(size, fn) {
  const ptr = lib._malloc(size || 1);
  if (!ptr) throw new Error('codec memory allocation failed');
  try { return fn(ptr); }
  finally { lib._free(ptr); }
}

function withBytes(bytes, fn) {
  return withMemory(bytes.byteLength, ptr => {
    lib.HEAPU8.set(bytes, ptr);
    return fn(ptr);
  });
}

function u32(ptr, delta) {
  return new DataView(lib.HEAPU8.buffer).getUint32(ptr + delta, true);
}

function ok(status, operation) {
  if (status !== 0) throw new Error(operation + ' failed (codec status ' + status + ')');
}

function open(codec, extra) {
  return withMemory(4, handle => withBytes(extra, ptr => {
    ok(lib._ru_av_open(codec, ptr, extra.byteLength, handle), 'opening the decoder');
    return u32(handle, 0);
  }));
}

function append(batch, buffer, frame) {
  batch.bytes += buffer.byteLength;
  if (batch.bytes > MAX_OUTPUT || batch.frames.length >= MAX_FRAMES) {
    throw new Error('too much decoded output from one request');
  }
  batch.buffers.push(buffer);
  batch.frames.push([...frame, buffer]);
}

function picture(batch, decoder, at) {
  withMemory(20, meta => {
    ok(lib._ru_av_get_video(decoder, meta), 'reading a picture');
    const width = u32(meta, 0);
    const height = u32(meta, 4);
    const format = u32(meta, 8);
    const fullRange = u32(meta, 12);
    const matrix = u32(meta, 16);
    const pixels = width * height;
    const chroma = Math.ceil(width / 2) * Math.ceil(height / 2);
    const sizes = format === 1 ? [pixels, chroma, chroma] : [pixels, chroma * 2];
    const length = pixels + chroma * 2;
    if (!length || length > MAX_OUTPUT - batch.bytes || batch.frames.length >= MAX_FRAMES) {
      throw new Error('decoded picture exceeds the output limit');
    }
    const data = withMemory(length, dst => {
      let offset = 0;
      for (const [plane, size] of sizes.entries()) {
        ok(lib._ru_av_copy_plane(decoder, plane, dst + offset, size), 'copying a video plane');
        offset += size;
      }
      return lib.HEAPU8.slice(dst, dst + length).buffer;
    });
    append(batch, data, ['video', at, width, height, format, fullRange, matrix]);
  });
}

function sound(batch, decoder, at) {
  withMemory(12, meta => {
    ok(lib._ru_av_get_audio(decoder, meta), 'reading decoded sound');
    const rate = u32(meta, 0);
    const channels = u32(meta, 4);
    const frames = u32(meta, 8);
    const count = channels * frames;
    const length = count * 4;
    if (!length || length > MAX_OUTPUT - batch.bytes || batch.frames.length >= MAX_FRAMES) {
      throw new Error('decoded sound exceeds the output limit');
    }
    const data = withMemory(length, dst => {
      ok(lib._ru_av_copy_audio(decoder, dst, count), 'copying decoded sound');
      return lib.HEAPU8.slice(dst, dst + length).buffer;
    });
    append(batch, data, ['audio', at, rate, channels, frames]);
  });
}

function receive(batch, decoder, isVideo, timestamp) {
  for (;;) {
    const status = lib._ru_av_receive(decoder);
    if (status === AGAIN || status === END) return status;
    ok(status, 'decoding');
    const decodedAt = lib._ru_av_timestamp(decoder);
    const at = decodedAt === -(1n << 63n) ? timestamp : Number(decodedAt);
    if (isVideo) picture(batch, decoder, at);
    else sound(batch, decoder, at);
  }
}

function push(batch, isVideo, pts, dts, data) {
  const decoder = isVideo ? video : audio;
  if (!decoder) return;
  if (!(data instanceof ArrayBuffer) || data.byteLength === 0 || data.byteLength > MAX_PACKET) {
    throw new Error('invalid compressed codec packet');
  }
  withBytes(new Uint8Array(data), ptr => {
    const submit = () => lib._ru_av_submit(decoder, ptr, data.byteLength, BigInt(pts), BigInt(dts));
    let status = submit();
    if (status === AGAIN) {
      receive(batch, decoder, isVideo, pts);
      status = submit();
    }
    ok(status, 'submitting a packet');
    receive(batch, decoder, isVideo, pts);
  });
}

function end(batch, decoder, isVideo) {
  if (!decoder) return;
  let status = lib._ru_av_drain(decoder);
  if (status === AGAIN) {
    receive(batch, decoder, isVideo, 0);
    status = lib._ru_av_drain(decoder);
  }
  ok(status, 'ending the stream');
  if (receive(batch, decoder, isVideo, 0) !== END) throw new Error('decoder did not drain');
}

// Serialize worker requests even while the first request awaits Wasm initialization.
let requests = Promise.resolve();
self.onmessage = ({ data }) => {
  requests = requests.then(async () => {
    const [kind, epoch, ...args] = data;
    if (kind === 'configure') {
      if (lib) throw new Error('decoder already configured');
      lib = await initialize();
      const [hasVideo, audioCodec, extra] = args;
      if (hasVideo) video = open(1, new Uint8Array());
      if (audioCodec) audio = open(audioCodec, new Uint8Array(extra));
      self.postMessage(['configured', epoch]);
      return;
    }
    if (!lib) throw new Error('decoder not configured');
    const batch = { bytes: 0, frames: [], buffers: [] };
    if (kind === 'packet') push(batch, ...args);
    else if (kind === 'end') {
      end(batch, video, true);
      end(batch, audio, false);
    } else if (kind === 'flush') {
      if (video) lib._ru_av_flush(video);
      if (audio) lib._ru_av_flush(audio);
    } else throw new Error('unknown decoder worker request');
    self.postMessage(['samples', epoch, kind === 'end', batch.frames], batch.buffers);
  }).catch(error => {
    if (video) lib._ru_av_close(video);
    if (audio) lib._ru_av_close(audio);
    self.postMessage(['error', data?.[1], String(error)]);
    self.close();
  });
};
