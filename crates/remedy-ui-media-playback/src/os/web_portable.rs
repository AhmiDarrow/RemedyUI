//! HLS elementary decoding in a separate libavcodec Wasm worker.

use super::{Shared, Slot, js_error, micros};
use crate::hls::{AudioCodec, AudioConfig, Elementary, Unit, VideoConfig};
use crate::host::{AudioFormat, MediaError, Picture, PixelFormat, Sample, YuvMatrix};
use js_sys::{Array, ArrayBuffer, Float32Array, Reflect, Uint8Array};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{ErrorEvent, MessageEvent, Worker, WorkerOptions, WorkerType};

const MAX_PACKET: usize = 8 * 1024 * 1024;
const MAX_OUTPUT: usize = 64 * 1024 * 1024;
const MAX_FRAMES: usize = 32;
const DEADLINE_MS: i32 = 15_000;

pub(super) fn worker_url() -> Option<String> {
    // Pass an absolute same-origin URL resolved by the app package.
    let value = Reflect::get(&js_sys::global(), &"__remedyPortableCodecWorker".into()).ok()?.as_string()?;
    let url = web_sys::Url::new(&value).ok()?;
    let origin = Reflect::get(&Reflect::get(&js_sys::global(), &"location".into()).ok()?, &"origin".into())
        .ok()?
        .as_string()?;
    (url.origin() == origin && matches!(url.protocol().as_str(), "https:" | "http:")).then(|| url.href())
}

struct State {
    out: Shared,
    epoch: Cell<u32>,
    pending: Cell<bool>,
    needs_flush: Cell<bool>,
    configured: Cell<bool>,
    expects_audio: Cell<bool>,
    format: Cell<Option<AudioFormat>>,
    timer: Cell<Option<i32>>,
}

impl State {
    fn clear_timer(&self) {
        if let Some(timer) = self.timer.take()
            && let Some(window) = web_sys::window()
        {
            window.clear_timeout_with_handle(timer);
        }
    }

    fn report(&self, error: MediaError) {
        self.clear_timer();
        self.pending.set(false);
        self.out.borrow_mut().fail(error);
    }

    fn receive(&self, data: JsValue) -> Result<(), MediaError> {
        let data = data.dyn_into::<Array>().map_err(|_| protocol())?;
        let kind = data.get(0).as_string();
        if kind.as_deref() == Some("error") {
            return Err(MediaError::Decode(format!(
                "portable decoder: {}",
                data.get(2).as_string().unwrap_or_default()
            )));
        }
        let epoch = number(&data, 1).ok_or_else(protocol)?;
        if kind.as_deref() == Some("configured") {
            self.configured.set(true);
        }
        self.clear_timer();
        self.pending.set(false);
        if epoch != self.epoch.get() {
            // Finish the old request before sending one coalesced flush for the latest seek.
            self.out.borrow_mut().wake();
            return Ok(());
        }
        match kind.as_deref() {
            Some("configured") => {}
            Some("samples") => {
                let samples = data.get(3).dyn_into::<Array>().map_err(|_| protocol())?;
                let mut out = self.out.borrow_mut();
                if samples.length() as usize + out.queue.len() > MAX_FRAMES {
                    return Err(MediaError::Decode("too many queued portable decoder frames".into()));
                }
                let mut bytes = out
                    .queue
                    .iter()
                    .map(|slot| match slot {
                        Slot::Ready(Sample::Video { picture, .. }) => picture.data.len(),
                        Slot::Ready(Sample::Audio { samples, .. }) => samples.len() * 4,
                        _ => 0,
                    })
                    .sum::<usize>();
                for value in samples.iter() {
                    let sample = value.dyn_into::<Array>().map_err(|_| protocol())?;
                    out.queue.push_back(Slot::Ready(self.sample(&sample, &mut bytes)?));
                }
                out.flushed = data.get(2).as_bool().ok_or_else(protocol)?;
                if out.flushed && self.expects_audio.get() && self.format.get().is_none() {
                    return Err(MediaError::Decode("the portable decoder produced no sound".into()));
                }
            }
            _ => return Err(protocol()),
        }
        self.out.borrow_mut().wake();
        Ok(())
    }

    fn sample(&self, msg: &Array, total: &mut usize) -> Result<Sample, MediaError> {
        let at = micros(msg.get(1).as_f64().ok_or_else(protocol)?);
        let a = number(msg, 2).ok_or_else(protocol)?;
        let b = number(msg, 3).ok_or_else(protocol)?;
        let c = number(msg, 4).ok_or_else(protocol)?;
        let video = match msg.get(0).as_string().as_deref() {
            Some("video") => true,
            Some("audio") => false,
            _ => return Err(protocol()),
        };
        let buffer = msg.get(if video { 7 } else { 5 }).dyn_into::<ArrayBuffer>().map_err(|_| protocol())?;
        let len = buffer.byte_length() as usize;
        *total += len;
        if len == 0 || *total > MAX_OUTPUT {
            return Err(protocol());
        }
        if video {
            if a == 0 || b == 0 || a > 8192 || b > 8192 {
                return Err(protocol());
            }
            let format = match c {
                1 => PixelFormat::I420,
                2 => PixelFormat::Nv12,
                _ => return Err(protocol()),
            };
            let size = usize::try_from(
                u64::from(a) * u64::from(b) + 2 * u64::from(a.div_ceil(2)) * u64::from(b.div_ceil(2)),
            )
            .ok();
            if size != Some(len) {
                return Err(protocol());
            }
            let mut picture = Picture::packed(a, b, format, Uint8Array::new(&buffer).to_vec());
            picture.full_range = number(msg, 5) == Some(1);
            picture.matrix = match number(msg, 6) {
                Some(601) => YuvMatrix::Bt601,
                Some(709) => YuvMatrix::Bt709,
                _ => return Err(protocol()),
            };
            Ok(Sample::Video { at, duration: None, picture })
        } else {
            if a == 0
                || b == 0
                || b > 64
                || usize::try_from(4 * u64::from(b) * u64::from(c)).ok() != Some(len)
            {
                return Err(protocol());
            }
            let format = AudioFormat::new(a, b as u16);
            if self.format.get().is_some_and(|previous| previous != format) {
                return Err(MediaError::Decode("decoded HLS sound changed format".into()));
            }
            self.format.set(Some(format));
            Ok(Sample::Audio { at, samples: Float32Array::new(&buffer).to_vec() })
        }
    }
}

fn number(msg: &Array, index: u32) -> Option<u32> {
    let value = msg.get(index).as_f64()?;
    (value >= 0.0 && value <= f64::from(u32::MAX) && value.fract() == 0.0).then_some(value as u32)
}

fn protocol() -> MediaError {
    MediaError::Decode("invalid message from the portable codec worker".into())
}

fn timestamp(at: Duration) -> JsValue {
    // The worker's protocol passes whole microseconds before converting to the C ABI's i64.
    JsValue::from_f64(at.as_micros().min((1u128 << 53) - 1) as f64)
}

pub(super) struct PortableElementary {
    worker: Worker,
    state: Rc<State>,
    timeout: Closure<dyn FnMut()>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _error: Closure<dyn FnMut(ErrorEvent)>,
    _message_error: Closure<dyn FnMut(MessageEvent)>,
}

// SAFETY: like the browser WebCodecs decoder, this is used on the single page Wasm thread.
// The JS Worker has its own Wasm memory and only exchanges structured-cloned data.
unsafe impl Send for PortableElementary {}

impl PortableElementary {
    pub(super) fn new(out: Shared, url: &str) -> Result<Self, MediaError> {
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options(url, &options)
            .map_err(|e| MediaError::Unsupported(js_error("opening the portable codec worker", &e)))?;
        let state = Rc::new(State {
            out,
            epoch: Cell::new(0),
            pending: Cell::new(false),
            needs_flush: Cell::new(false),
            configured: Cell::new(false),
            expects_audio: Cell::new(false),
            format: Cell::new(None),
            timer: Cell::new(None),
        });
        let timeout = {
            let (state, worker) = (state.clone(), worker.clone());
            Closure::<dyn FnMut()>::new(move || {
                worker.terminate();
                state.report(MediaError::Decode("the portable codec worker stopped responding".into()));
            })
        };
        let message = {
            let (state, worker) = (state.clone(), worker.clone());
            Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                if let Err(error) = state.receive(event.data()) {
                    worker.terminate();
                    state.report(error);
                }
            })
        };
        let error = {
            let (state, worker) = (state.clone(), worker.clone());
            Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
                worker.terminate();
                state.report(MediaError::Decode(format!("portable codec worker: {}", event.message())));
            })
        };
        let message_error = {
            let (state, worker) = (state.clone(), worker.clone());
            Closure::<dyn FnMut(MessageEvent)>::new(move |_| {
                worker.terminate();
                state.report(protocol());
            })
        };
        worker.set_onmessage(Some(message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(error.as_ref().unchecked_ref()));
        worker.set_onmessageerror(Some(message_error.as_ref().unchecked_ref()));
        Ok(Self { worker, state, timeout, _message: message, _error: error, _message_error: message_error })
    }

    fn send(&self, kind: &str, args: &[JsValue], transfer: Option<&ArrayBuffer>) -> Result<(), MediaError> {
        let msg = Array::new();
        msg.push(&kind.into());
        msg.push(&self.state.epoch.get().into());
        for arg in args {
            msg.push(arg);
        }
        let transfers = Array::new();
        if let Some(buffer) = transfer {
            transfers.push(buffer.as_ref());
        }
        self.state.clear_timer();
        self.worker
            .post_message_with_transfer(&msg, &transfers)
            .map_err(|e| MediaError::Decode(js_error("sending a portable codec request", &e)))?;
        self.state.pending.set(true);
        if let Some(window) = web_sys::window() {
            let timer = window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    self.timeout.as_ref().unchecked_ref(),
                    DEADLINE_MS,
                )
                .map_err(|e| MediaError::Decode(js_error("timing a portable codec request", &e)))?;
            self.state.timer.set(Some(timer));
        }
        Ok(())
    }

    pub(super) fn ready(&self) -> bool {
        self.state.configured.get() && (!self.state.expects_audio.get() || self.state.format.get().is_some())
    }

    pub(super) fn busy(&self) -> bool {
        self.state.pending.get()
            || self.state.needs_flush.get()
            || (self.ready() && !self.state.out.borrow().queue.is_empty())
    }

    pub(super) fn advance(&mut self) -> Result<(), MediaError> {
        if !self.state.pending.get() && self.state.needs_flush.replace(false) {
            self.send("flush", &[], None)?;
        }
        Ok(())
    }
}

impl Elementary for PortableElementary {
    fn configure(
        &mut self,
        video: Option<&VideoConfig>,
        audio: Option<&AudioConfig>,
    ) -> Result<(), MediaError> {
        self.state.expects_audio.set(audio.is_some());
        let (codec, extra): (u32, &[u8]) = match audio.map(|a| &a.codec) {
            Some(AudioCodec::Aac { asc }) => (2, asc),
            Some(AudioCodec::Mp3) => (3, &[]),
            None => (0, &[]),
        };
        self.send("configure", &[video.is_some().into(), codec.into(), Uint8Array::from(extra).into()], None)
    }

    fn push(&mut self, unit: Unit) -> Result<(), MediaError> {
        let (video, pts, dts, data) = match unit {
            Unit::Video { pts, dts, data, .. } => (true, pts, dts, data),
            Unit::Audio { pts, data } => (false, pts, pts, data),
        };
        if data.is_empty() || data.len() > MAX_PACKET {
            return Err(MediaError::Decode("portable codec packet exceeds the supported size".into()));
        }
        let buffer = Uint8Array::from(data.as_slice()).buffer();
        self.send(
            "packet",
            &[video.into(), timestamp(pts), timestamp(dts), buffer.clone().into()],
            Some(&buffer),
        )
    }

    fn pull(&mut self) -> Result<Option<Sample>, MediaError> {
        let mut out = self.state.out.borrow_mut();
        if let Some(error) = out.error.take() {
            return Err(error);
        }
        if let Some(Slot::Ready(sample)) = out.queue.pop_front() {
            return Ok(Some(sample));
        }
        Ok(None)
    }

    fn end(&mut self) -> Result<(), MediaError> {
        self.send("end", &[], None)
    }

    fn flush(&mut self) -> Result<(), MediaError> {
        {
            let mut out = self.state.out.borrow_mut();
            out.queue.clear();
            out.flushed = false;
            out.error = None;
        }
        self.state.epoch.set(self.state.epoch.get().wrapping_add(1));
        self.state.needs_flush.set(true);
        self.advance()
    }

    fn audio_format(&self) -> Option<AudioFormat> {
        self.state.format.get()
    }
}

impl Drop for PortableElementary {
    fn drop(&mut self) {
        self.state.clear_timer();
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.worker.set_onmessageerror(None);
        self.worker.terminate();
    }
}
