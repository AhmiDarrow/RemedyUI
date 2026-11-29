//! Whether a page can make a WebGL2 context, found out off the page's thread.
//!
//! `getContext("webgl2")` blocks the thread that calls it until the browser's GL is up. A
//! browser starts its GL once, on the first context any page or worker asks for; most take
//! milliseconds, but headless Firefox on Windows took eight minutes on a loaded machine
//! (ANGLE starting over Direct3D 11 in its parent process), and the page's thread, where the
//! WebGL2 rung called it, froze with it: no input, no frames, no timers. So the rung first
//! has a worker make a context on an `OffscreenCanvas` and waits for its answer without
//! blocking, however long it takes: the page keeps drawing on the CPU renderer meanwhile, and
//! once the worker has its context the browser's GL is up and the page's own is made at once
//! (2 ms in that same Firefox).

use std::cell::RefCell;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

/// The worker confirms that WebGL2 is ready on a 1x1 offscreen canvas.
const WORKER: &str = "let ready = false; try { if (self.WebGL2RenderingContext && self.OffscreenCanvas) { \
const gl = new OffscreenCanvas(1, 1).getContext('webgl2'); ready = !!gl; \
if (gl) { const l = gl.getExtension('WEBGL_lose_context'); if (l) l.loseContext(); } } catch (e) {} postMessage(ready);";

thread_local! {
    /// The result of the worker probe for this page.
    static KNOWN: RefCell<Option<bool>> = const { RefCell::new(None) };
}

/// True only when a worker has started WebGL2. When a worker cannot confirm it (for
/// example, a policy blocks blob workers), keep drawing on the CPU.
pub(crate) async fn webgl2_ready() -> bool {
    if let Some(ready) = KNOWN.with_borrow(|k| *k) {
        return ready;
    }
    let ready = probe().await;
    KNOWN.with_borrow_mut(|k| *k = Some(ready));
    ready
}

async fn probe() -> bool {
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("text/javascript");
    let parts = js_sys::Array::of1(&JsValue::from_str(WORKER));
    let Ok(blob) = web_sys::Blob::new_with_str_sequence_and_options(&parts, &opts) else {
        return false;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else { return false };
    let Ok(worker) = web_sys::Worker::new(&url) else {
        let _ = web_sys::Url::revoke_object_url(&url);
        return false;
    };
    // Resolves with the worker's answer, or `null` if it could not start.
    let w = worker.clone();
    let answer = js_sys::Promise::new(&mut |resolve, _reject| {
        let r2 = resolve.clone();
        let on_message = Closure::once_into_js(move |e: web_sys::MessageEvent| {
            let _ = resolve.call1(&JsValue::NULL, &e.data());
        });
        let on_error = Closure::once_into_js(move |_: JsValue| {
            let _ = r2.call1(&JsValue::NULL, &JsValue::NULL);
        });
        w.set_onmessage(Some(on_message.unchecked_ref()));
        w.set_onerror(Some(on_error.unchecked_ref()));
    });
    let got = JsFuture::from(answer).await.unwrap_or(JsValue::NULL);
    worker.terminate();
    let _ = web_sys::Url::revoke_object_url(&url);
    got.as_bool() == Some(true)
}
