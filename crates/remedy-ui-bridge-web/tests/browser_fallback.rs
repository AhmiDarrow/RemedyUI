//! Browser coverage for pages where WebGPU and the WebGL2 worker probe are unavailable.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use std::cell::RefCell;
use std::rc::Rc;

use remedy_ui::view::El;
use remedy_ui::{App, AppConfig, RendererKind, WindowSpec};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(inline_js = r#"
let workerAttempts = 0;
let pageGlAttempts = 0;

export function blockGpuStartup() {
  const worker = window.Worker;
  const getContext = HTMLCanvasElement.prototype.getContext;
  const gpu = Object.getOwnPropertyDescriptor(navigator, 'gpu');
  Object.defineProperty(navigator, 'gpu', { configurable: true, value: undefined });
  window.Worker = class {
    constructor() {
      workerAttempts++;
      throw new DOMException('worker blocked by policy', 'SecurityError');
    }
  };
  HTMLCanvasElement.prototype.getContext = function(kind, ...options) {
    if (kind === 'webgl2' || kind === 'webgl') {
      pageGlAttempts++;
      return null;
    }
    return getContext.call(this, kind, ...options);
  };
  return () => {
    window.Worker = worker;
    HTMLCanvasElement.prototype.getContext = getContext;
    if (gpu) Object.defineProperty(navigator, 'gpu', gpu);
    else delete navigator.gpu;
  };
}
export function workersTried() { return workerAttempts; }
export function pageContextsTried() { return pageGlAttempts; }
export function frame() {
  return new Promise(resolve => requestAnimationFrame(resolve));
}
export function wheel(x, y) {
  const canvas = document.querySelector('[data-remedy-window] canvas:not([data-raw-handle])');
  if (!canvas) return false;
  const rect = canvas.getBoundingClientRect();
  return !canvas.dispatchEvent(new WheelEvent('wheel', {
    bubbles: true, cancelable: true, clientX: rect.left + x, clientY: rect.top + y, deltaY: 64,
  }));
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = blockGpuStartup)]
    fn block_gpu_startup() -> js_sys::Function;
    #[wasm_bindgen(js_name = workersTried)]
    fn workers_tried() -> u32;
    #[wasm_bindgen(js_name = pageContextsTried)]
    fn page_contexts_tried() -> u32;
    fn frame() -> js_sys::Promise;
    fn wheel(x: f64, y: f64) -> bool;
}

async fn until(mut ready: impl FnMut() -> bool) -> bool {
    for _ in 0..120 {
        if ready() {
            return true;
        }
        let _ = JsFuture::from(frame()).await;
    }
    ready()
}

#[wasm_bindgen_test]
async fn blocked_webgl_probe_keeps_cpu_frames_and_wheel_input_working() {
    let restore = block_gpu_startup();
    let state: Rc<RefCell<Option<(App, El)>>> = Rc::default();
    let shared = state.clone();
    let run = remedy_ui::run(AppConfig::new("WebGL fallback").gpu_first(), move |app: &App| {
        let app = app.clone();
        let owner = app.clone();
        app.open(WindowSpec::new("WebGL fallback"), move |ui, _| {
            let content = (0..40).fold(remedy_ui::widgets::column(ui), |column, row| {
                let label = remedy_ui::widgets::text(ui, format!("Row {row}")).height(32.0);
                column.child(label)
            });
            let scroll = remedy_ui::widgets::scroll(ui).width(200.0).height(160.0).child(content);
            let scroll = scroll.layout(|layout| layout.grow = 0.0);
            ui.root().child(scroll.clone());
            *shared.borrow_mut() = Some((owner, scroll));
        });
    });
    assert!(run.is_ok(), "start the app");
    assert!(until(|| workers_tried() > 0 && state.borrow().is_some()).await, "the GPU fallback ran");
    let shown_scroll = || {
        let state = state.borrow();
        let (app, scroll) = state.as_ref()?;
        let window = app.windows().first()?.clone();
        (window.renderer() == Some(RendererKind::Cpu))
            .then(|| window.ui().map(|ui| ui.scroll_offset(scroll.id()).y))
            .flatten()
    };
    assert!(until(|| shown_scroll().is_some()).await, "the CPU renderer draws");
    let bounds = state.borrow().as_ref().and_then(|(_, scroll)| scroll.bounds());
    let Some(bounds) = bounds else { unreachable!("the scroller was laid out") };
    let at = bounds.center();
    assert!(wheel(f64::from(at.x), f64::from(at.y)), "the window received and handled wheel input");
    assert!(until(|| shown_scroll().is_some_and(|offset| offset > 0.0)).await, "scrolling updates the UI");

    let attempts = page_contexts_tried();
    if let Some((app, _)) = state.borrow_mut().take() {
        app.quit();
    }
    assert!(until(|| !remedy_ui::web::is_running()).await);
    assert!(restore.call0(&JsValue::UNDEFINED).is_ok());
    assert_eq!(attempts, 0, "the page never attempted synchronous WebGL startup");
}
