//! Forced CPU browser scroll sample. Run the release target in a headless browser.
#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use std::cell::RefCell;
use std::rc::Rc;

use remedy_ui::web::{Mount, WebConfig};
use remedy_ui::{App, AppConfig, RendererKind, WindowSpec};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(inline_js = r#"
export function mount(id) {
  const root = document.createElement('div');
  root.id = id;
  root.style.cssText = 'position:absolute;left:0;top:0;width:1280px;height:800px';
  document.body.appendChild(root);
  return () => root.remove();
}
export function frame() {
  return new Promise(resolve => requestAnimationFrame(resolve));
}
export async function sampleScroll(id, warmup, samples) {
  const canvas = document.querySelector(`#${id} canvas:not([data-raw-handle])`);
  if (!canvas) throw Error('CPU canvas missing');
  const rect = canvas.getBoundingClientRect();
  const context = canvas.getContext('2d');
  const samplePixels = () => context.getImageData(0, 0, 560, 96).data;
  const proto = CanvasRenderingContext2D.prototype;
  const original = proto.putImageData;
  const seen = new WeakSet();
  const gaps = [];
  const puts = [];
  let newImages = 0;
  let pixelsAllocated = 0;
  let handled = 0;
  let measuring = false;
  let before;
  proto.putImageData = function(image, ...args) {
    const tracked = measuring && this.canvas === canvas;
    const start = tracked ? performance.now() : 0;
    const result = original.call(this, image, ...args);
    if (tracked) {
      puts.push(performance.now() - start);
      if (!seen.has(image)) {
        newImages++;
        pixelsAllocated += image.width * image.height;
      }
      seen.add(image);
    }
    return result;
  };
  try {
    let last = await frame();
    before = samplePixels();
    for (let i = 0; i < warmup + samples; i++) {
      measuring = i >= warmup;
      const direction = (Math.floor(i / 32) % 2) ? -1 : 1;
      const event = new WheelEvent('wheel', {
        bubbles: true, cancelable: true, clientX: rect.left + 100, clientY: rect.top + 100,
        deltaY: direction * 52,
      });
      if (!canvas.dispatchEvent(event) && measuring) handled++;
      const now = await frame();
      if (measuring) gaps.push(now - last);
      last = now;
    }
  } finally {
    proto.putImageData = original;
  }
  if (!puts.length || !handled) throw Error('no scroll presents were observed');
  if (newImages >= puts.length) throw Error('scrolling did not reuse browser pixel storage');
  const after = samplePixels();
  if (!before.some((byte, index) => byte !== after[index])) throw Error('scrolling did not update pixels');
  const p95 = list => list.sort((a, b) => a - b)[Math.ceil(list.length * 0.95) - 1];
  console.log('CPU_SCROLL ' + JSON.stringify({
    width: canvas.width, height: canvas.height, handled, puts: puts.length,
    newImages, pixelsAllocated, putP95: p95(puts), frameP95: p95(gaps),
    frameMax: Math.max(...gaps), gapsOver50: gaps.filter(ms => ms > 50).length,
  }));
}
"#)]
extern "C" {
    fn mount(id: &str) -> js_sys::Function;
    fn frame() -> js_sys::Promise;
    #[wasm_bindgen(js_name = sampleScroll)]
    fn sample_scroll(id: &str, warmup: u32, samples: u32) -> js_sys::Promise;
}

#[wasm_bindgen_test]
async fn sample_large_cpu_scroll() {
    let id = "remedy-cpu-scroll";
    let remove = mount(id);
    let state: Rc<RefCell<Option<App>>> = Rc::default();
    let ready = state.clone();
    let config =
        AppConfig::new("CPU scroll").cpu_only().web(WebConfig::default().mount(Mount::Element(id.into())));
    let run = remedy_ui::run(config, move |app: &App| {
        app.open(WindowSpec::new("CPU scroll"), |ui, _| {
            let content = (0..150).fold(remedy_ui::widgets::column(ui), |column, row| {
                let label = remedy_ui::widgets::text(
                    ui,
                    format!("Row {row}. Browser CPU scrolling through text and retained layers."),
                )
                .height(32.0);
                column.child(label)
            });
            let scroll = remedy_ui::widgets::scroll(ui).width(1240.0).height(760.0).child(content);
            ui.root().child(scroll.layout(|layout| layout.grow = 0.0));
        });
        *ready.borrow_mut() = Some(app.clone());
    });
    assert!(run.is_ok());
    let mut drew = false;
    for _ in 0..120 {
        drew = state.borrow().as_ref().is_some_and(|app| {
            app.windows().first().and_then(|window| window.renderer()) == Some(RendererKind::Cpu)
        });
        if drew {
            break;
        }
        let _ = JsFuture::from(frame()).await;
    }
    assert!(drew, "the CPU renderer drew the scene");
    // The debug suite checks pixels and reuse. Use the longer release run for timing.
    let (warmup, samples) = if cfg!(debug_assertions) { (4, 12) } else { (16, 128) };
    let result = JsFuture::from(sample_scroll(id, warmup, samples)).await;
    if let Some(app) = state.borrow_mut().take() {
        app.quit();
    }
    assert!(remove.call0(&JsValue::UNDEFINED).is_ok());
    assert!(result.is_ok(), "scroll sample failed: {result:?}");
}
