//! The page end of a dedicated worker that draws into a window's GPU canvas.
//!
//! The module receives `["init", canvas]` and replies with `["ready"]` once initialized.
//! It receives `["frame", sequence, buffer]` and answers `["ack", sequence]` after
//! consuming the frame. The renderer defines the binary packet. The worker can fail with
//! `["error", detail]` at any point.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

use js_sys::{Array, ArrayBuffer, Reflect, Uint8Array};
use remedy_ui_core::host::{Unsupported, WindowId};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use web_sys::{ErrorEvent, HtmlCanvasElement, MessageEvent, Window, Worker, WorkerOptions, WorkerType};

const START_TIMEOUT_MS: i32 = 10_000;
const FRAME_TIMEOUT_MS: i32 = 5_000;

/// What the worker reports to the page.
#[derive(Debug, PartialEq, Eq)]
pub enum WorkerEvent {
    /// The worker accepts frames.
    Ready,
    /// The worker consumed this frame and accepts the next.
    Ack(u32),
    /// The connection failed. The canvas must be replaced before trying again.
    Error(String),
}

/// A failure while starting the worker.
#[derive(Debug)]
pub struct StartError {
    /// True if the element already handed off control. It cannot be transferred again.
    pub canvas_transferred: bool,
    reason: Unsupported,
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.reason.fmt(f)
    }
}

impl std::error::Error for StartError {}

/// The optional module worker installed by the web package.
pub fn configured_url() -> Option<String> {
    Reflect::get(&js_sys::global(), &JsValue::from("__remedyWebGlWorker"))
        .ok()?
        .as_string()
        .filter(|url| !url.is_empty())
}

/// Launches the packaged worker for a window, if the page configured one.
pub fn start_for_window(
    window: WindowId,
    notify: impl Fn(WorkerEvent) + 'static,
) -> Result<Option<RenderWorker>, StartError> {
    let Some(url) = configured_url() else { return Ok(None) };
    let window = crate::web::driver().and_then(|driver| driver.window(window)).ok_or_else(|| StartError {
        canvas_transferred: false,
        reason: unsupported("the window is closed"),
    })?;
    window.start_render_worker(&url, notify).map(Some)
}

/// The worker's current status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    /// The worker is initializing and has not accepted a frame yet.
    Starting,
    /// The worker can accept a frame.
    Ready,
    /// The worker is processing this frame.
    Pending(u32),
    /// This worker cannot accept more frames.
    Failed,
}

struct Deadline {
    window: Window,
    timer: Cell<Option<i32>>,
}

impl Deadline {
    fn arm(&self, callback: &Closure<dyn FnMut()>, delay_ms: i32) -> Result<(), JsValue> {
        self.clear();
        let id = self.window.set_timeout_with_callback_and_timeout_and_arguments_0(
            callback.as_ref().unchecked_ref(),
            delay_ms,
        )?;
        self.timer.set(Some(id));
        Ok(())
    }

    fn clear(&self) {
        if let Some(id) = self.timer.take() {
            self.window.clear_timeout_with_handle(id);
        }
    }
}

/// One renderer worker and the GPU canvas it owns. Dropping it terminates the worker.
pub struct RenderWorker {
    worker: Worker,
    state: Rc<Cell<WorkerState>>,
    last_ack: Rc<Cell<Option<u32>>>,
    next: u32,
    deadline: Rc<Deadline>,
    timeout: Closure<dyn FnMut()>,
    // Keep the listeners alive until disconnected from the browser.
    _message: Closure<dyn FnMut(MessageEvent)>,
    _error: Closure<dyn FnMut(ErrorEvent)>,
    _message_error: Closure<dyn FnMut(MessageEvent)>,
}

impl RenderWorker {
    /// Launches a packaged module at `script_url` and hands it an unused GPU canvas.
    /// The page owns the element, but the worker now owns its drawing surface and size.
    pub fn start(
        canvas: &HtmlCanvasElement,
        script_url: &str,
        notify: impl Fn(WorkerEvent) + 'static,
    ) -> Result<Self, StartError> {
        let window = web_sys::window().ok_or_else(|| StartError {
            canvas_transferred: false,
            reason: unsupported("there is no browser window"),
        })?;
        let deadline = Rc::new(Deadline { window, timer: Cell::new(None) });
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options(script_url, &options).map_err(|error| StartError {
            canvas_transferred: false,
            reason: unsupported(format!("could not load worker: {error:?}")),
        })?;
        let offscreen = canvas.transfer_control_to_offscreen().map_err(|error| {
            worker.terminate();
            StartError {
                canvas_transferred: false,
                reason: unsupported(format!("could not transfer canvas: {error:?}")),
            }
        })?;
        let state = Rc::new(Cell::new(WorkerState::Starting));
        let last_ack = Rc::new(Cell::new(None));
        let notify = Rc::new(notify);
        let error = Rc::new({
            let (state, worker, notify, deadline) =
                (state.clone(), worker.clone(), notify.clone(), deadline.clone());
            move |reason: String| {
                if state.replace(WorkerState::Failed) != WorkerState::Failed {
                    deadline.clear();
                    worker.terminate();
                    notify(WorkerEvent::Error(reason));
                }
            }
        });
        let message = {
            let (state, error, last_ack, deadline) =
                (state.clone(), error.clone(), last_ack.clone(), deadline.clone());
            Closure::new(move |event: MessageEvent| {
                let data = event.data();
                if !Array::is_array(&data) {
                    error("worker replied with an invalid message".to_owned());
                    return;
                }
                let data: Array = data.unchecked_into();
                match (data.get(0).as_string().as_deref(), state.get()) {
                    (Some("ready"), WorkerState::Starting) => {
                        deadline.clear();
                        state.set(WorkerState::Ready);
                        notify(WorkerEvent::Ready);
                    }
                    (Some("ack"), WorkerState::Pending(seq))
                        if data.get(1).as_f64() == Some(f64::from(seq)) =>
                    {
                        deadline.clear();
                        last_ack.set(Some(seq));
                        state.set(WorkerState::Ready);
                        notify(WorkerEvent::Ack(seq));
                    }
                    (Some("error"), _) => {
                        error(data.get(1).as_string().unwrap_or_else(|| "worker failed".to_owned()));
                    }
                    (_, WorkerState::Failed) => {}
                    _ => error("worker replied out of order".to_owned()),
                }
            })
        };
        let worker_error = {
            let error = error.clone();
            Closure::new(move |event: ErrorEvent| error(event.message()))
        };
        let timeout = {
            let (state, error) = (state.clone(), error.clone());
            Closure::new(move || {
                let reason = match state.get() {
                    WorkerState::Starting => "worker initialization timed out",
                    WorkerState::Pending(_) => "worker frame timed out",
                    _ => return,
                };
                error(reason.to_owned());
            })
        };
        let message_error =
            Closure::new(move |_: MessageEvent| error("worker reply could not be decoded".to_owned()));
        worker.set_onmessage(Some(message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(worker_error.as_ref().unchecked_ref()));
        worker.set_onmessageerror(Some(message_error.as_ref().unchecked_ref()));
        let connection = Self {
            worker,
            state,
            last_ack,
            next: 0,
            deadline,
            timeout,
            _message: message,
            _error: worker_error,
            _message_error: message_error,
        };
        transfer(&connection.worker, "init", None, offscreen.as_ref()).map_err(|error| StartError {
            canvas_transferred: true,
            reason: unsupported(format!("could not send canvas: {error:?}")),
        })?;
        connection.deadline.arm(&connection.timeout, START_TIMEOUT_MS).map_err(|error| StartError {
            canvas_transferred: true,
            reason: unsupported(format!("could not start initialization timeout: {error:?}")),
        })?;
        Ok(connection)
    }

    /// Whether a frame can be submitted now.
    pub fn is_ready(&self) -> bool {
        self.state() == WorkerState::Ready
    }

    /// The current worker status. Acknowledgements update it before notifying the caller.
    pub fn state(&self) -> WorkerState {
        self.state.get()
    }

    /// The sequence of the latest acknowledgement, if any.
    pub fn last_ack(&self) -> Option<u32> {
        self.last_ack.get()
    }

    /// Copies Wasm bytes into a transferable buffer and sends the frame when ready.
    /// A busy or starting worker returns `Ok(None)` without copying.
    pub fn try_submit_bytes(&mut self, packet: &[u8]) -> Result<Option<u32>, Unsupported> {
        match self.state() {
            WorkerState::Failed => Err(unsupported("the connection failed")),
            WorkerState::Starting | WorkerState::Pending(_) => Ok(None),
            WorkerState::Ready => self.try_submit(&Uint8Array::from(packet).buffer()),
        }
    }

    /// Transfers a frame and returns its sequence if the worker can accept it now.
    /// A busy or starting worker returns `Ok(None)` and leaves `packet` usable.
    /// Successful submission detaches the caller's buffer.
    pub fn try_submit(&mut self, packet: &ArrayBuffer) -> Result<Option<u32>, Unsupported> {
        match self.state() {
            WorkerState::Failed => return Err(unsupported("the connection failed")),
            WorkerState::Starting | WorkerState::Pending(_) => return Ok(None),
            WorkerState::Ready => {}
        }
        self.next = self.next.wrapping_add(1);
        let seq = JsValue::from(self.next);
        if let Err(error) = transfer(&self.worker, "frame", Some(&seq), packet.as_ref()) {
            self.state.set(WorkerState::Failed);
            self.worker.terminate();
            return Err(unsupported(format!("could not send frame: {error:?}")));
        }
        self.state.set(WorkerState::Pending(self.next));
        if let Err(error) = self.deadline.arm(&self.timeout, FRAME_TIMEOUT_MS) {
            self.state.set(WorkerState::Failed);
            self.worker.terminate();
            return Err(unsupported(format!("could not start frame timeout: {error:?}")));
        }
        Ok(Some(self.next))
    }
}

impl Drop for RenderWorker {
    fn drop(&mut self) {
        self.deadline.clear();
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.worker.set_onmessageerror(None);
        self.worker.terminate();
    }
}

fn transfer(
    worker: &Worker,
    kind: &str,
    sequence: Option<&JsValue>,
    resource: &JsValue,
) -> Result<(), JsValue> {
    let message = Array::new();
    message.push(&JsValue::from(kind));
    if let Some(sequence) = sequence {
        message.push(sequence);
    }
    message.push(resource);
    let transfers = Array::new();
    transfers.push(resource);
    worker.post_message_with_transfer(&message, &transfers)
}

fn unsupported(reason: impl Into<String>) -> Unsupported {
    Unsupported::new("GPU renderer worker", reason)
}
