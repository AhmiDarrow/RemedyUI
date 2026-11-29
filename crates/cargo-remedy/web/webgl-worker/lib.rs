//! WebAssembly entry point for the dedicated WebGL renderer in a packaged RemedyUI page.

use remedy_ui_engine::render_gpu::WorkerWebGl;
use wasm_bindgen::prelude::*;

/// The renderer, its WebGL context, and its canvas all belong to the same worker.
#[wasm_bindgen]
pub struct Renderer(WorkerWebGl);

/// Initializes the WebGL renderer on the canvas transferred from the page.
#[wasm_bindgen]
pub async fn open(canvas: web_sys::OffscreenCanvas) -> Result<Renderer, JsValue> {
    WorkerWebGl::new(canvas).await.map(Renderer).map_err(|error| JsValue::from_str(&error.to_string()))
}

#[wasm_bindgen]
impl Renderer {
    /// Renders one transport frame and reports any decode or presentation failure.
    pub fn present(&mut self, frame: &[u8]) -> Result<(), JsValue> {
        self.0.present(frame).map_err(|error| JsValue::from_str(&error.to_string()))
    }
}
