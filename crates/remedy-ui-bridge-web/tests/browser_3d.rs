//! Elements turned in 3D in a real browser (run with `tools/web-test.sh`): a card turned
//! about its vertical axis is drawn where its projection falls, on the GPU (WebGL2 or
//! WebGPU) and on the CPU, and the box it would cover unturned is left clear at its sides; and
//! a child sharing its turned parent's 3D space (preserve-3d) turns with it in 3D.

#![cfg(all(target_arch = "wasm32", target_os = "unknown"))]

use std::cell::RefCell;
use std::rc::Rc;

use remedy_ui::core::{Color, Insets};
use remedy_ui::layout::{AUTO, Position};
use remedy_ui::paint::{Perspective, Transform3d};
use remedy_ui::reactive::Signal;
use remedy_ui::style::Style;
use remedy_ui::{App, AppConfig, RendererKind, WindowSpec};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(inline_js = r#"
export function nextFrame() {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}
export function pixelAfterFrame(canvas, x, y) {
  // Asked for after the bridge's own frame callback, which a change asks for in a microtask:
  // the picture is read in the frame that draws it, before a WebGL canvas lets it go.
  return new Promise((resolve) => setTimeout(() => requestAnimationFrame(() => {
    const c = document.createElement('canvas');
    c.width = canvas.width; c.height = canvas.height;
    const g = c.getContext('2d');
    g.drawImage(canvas, 0, 0);
    resolve(Array.from(g.getImageData(x, y, 1, 1).data));
  }), 0));
}
export function context(canvas) {
  for (const kind of ['webgpu', 'webgl2']) {
    try { if (canvas.getContext(kind)) return kind; } catch (e) {}
  }
  return 'none';
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = nextFrame)]
    fn next_frame() -> js_sys::Promise;
    #[wasm_bindgen(js_name = pixelAfterFrame)]
    fn pixel_after_frame(canvas: &web_sys::HtmlCanvasElement, x: u32, y: u32) -> js_sys::Promise;
    fn context(canvas: &web_sys::HtmlCanvasElement) -> String;
}

fn red_color() -> Color {
    Color::rgb8(220, 30, 40)
}

async fn until(limit: u32, ok: impl Fn() -> bool) -> bool {
    for _ in 0..limit {
        if ok() {
            return true;
        }
        let _ = JsFuture::from(next_frame()).await;
    }
    ok()
}

/// Starts an app whose window shows a 200 × 200 red card at (40, 40), turned 60° about its
/// vertical axis: its projection spans about the middle half of its box.
fn start(config: AppConfig, seen: Rc<RefCell<Option<App>>>, tick: Signal<u32>) {
    start_with(config, seen, tick, false);
}

/// [`start`], or with `cube` the card turned 45° one way, sharing its 3D space with a blue face
/// that fills it turned 45° the other way: in 3D the turns cancel and the face lies flat over
/// the card's whole box.
fn start_with(config: AppConfig, seen: Rc<RefCell<Option<App>>>, tick: Signal<u32>, cube: bool) {
    let s = seen.clone();
    let run = remedy_ui::run(config, move |app: &App| {
        *s.borrow_mut() = Some(app.clone());
        app.open(WindowSpec::new("3D test"), move |ui, _| {
            let card = ui
                .el("card")
                .style(Style::new().background(red_color()))
                .layout(|l| {
                    l.position = Position::Absolute;
                    l.inset = Insets { top: 40.0, start: 40.0, end: AUTO, bottom: AUTO };
                })
                .width(200.0)
                .height(200.0);
            let card = if cube {
                let face = ui
                    .el("face")
                    .style(Style::new().background(Color::rgb8(30, 40, 220)))
                    // Over the card's whole box, whatever padding the theme gives it.
                    .layout(|l| {
                        l.position = Position::Absolute;
                        l.inset = Insets { top: 0.0, start: 0.0, end: AUTO, bottom: AUTO };
                    })
                    .width(200.0)
                    .height(200.0)
                    .transform_3d(Transform3d::new().rotate_y(45.0));
                card.preserve_3d(true)
                    .transform_3d(
                        Transform3d::new().rotate_y(-45.0).perspective(Perspective::Distance(600.0)),
                    )
                    .child(face)
            } else {
                card.transform_3d(Transform3d::new().rotate_y(60.0).perspective(Perspective::Distance(600.0)))
            };
            // A label that changes on demand: the bridge draws a frame then, and the picture
            // is read in that same frame (a WebGL canvas keeps no frame past it).
            let label = ui.el("label").text(move || format!("Frame {}", tick.get()));
            ui.root().child(card).child(label);
        });
    });
    assert!(run.is_ok(), "{:?}", run.err());
}

fn renderer(seen: &RefCell<Option<App>>) -> Option<RendererKind> {
    seen.borrow().as_ref().and_then(|a| a.windows().first().and_then(|w| w.renderer()))
}

async fn pixel(canvas: &web_sys::HtmlCanvasElement, tick: Signal<u32>, css_x: f64, css_y: f64) -> [u8; 4] {
    tick.update(|n| *n += 1);
    // The page's device pixels per CSS pixel (a GPU canvas handed to a worker has no layout box of its own).
    let ratio = web_sys::window().map_or(1.0, |w| w.device_pixel_ratio());
    let px = JsFuture::from(pixel_after_frame(canvas, (css_x * ratio) as u32, (css_y * ratio) as u32))
        .await
        .unwrap_or_else(|e| unreachable!("pixels: {e:?}"));
    let px: Vec<u8> = js_sys::Array::from(&px).iter().filter_map(|v| v.as_f64()).map(|v| v as u8).collect();
    <[u8; 4]>::try_from(px.as_slice()).unwrap_or_else(|_| unreachable!("one RGBA pixel: {px:?}"))
}

fn red(p: [u8; 4]) -> bool {
    p[0] > 150 && p[1] < 90 && p[2] < 100
}

/// The card's middle is red, and the strip just inside its unturned left edge is not.
async fn check(canvas: &web_sys::HtmlCanvasElement, tick: Signal<u32>, what: &str) {
    // The first frames on a new GPU canvas can come a little after the window switched to it.
    for _ in 0..600 {
        if pixel(canvas, tick, 400.0, 400.0).await[3] > 0 {
            break;
        }
    }
    let mid = pixel(canvas, tick, 140.0, 140.0).await;
    let side = pixel(canvas, tick, 48.0, 140.0).await;
    let corner = pixel(canvas, tick, 400.0, 400.0).await;
    web_sys::console::log_1(&format!("{what}: middle {mid:?}, side {side:?}, background {corner:?}").into());
    assert!(red(mid), "{what}: the turned card is drawn in its middle: {mid:?}");
    assert!(!red(side), "{what}: the turned card no longer covers its box's side: {side:?}");
}

fn canvas(selector: &str) -> web_sys::HtmlCanvasElement {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector(selector).ok().flatten())
        .and_then(|e| e.dyn_into().ok())
        .unwrap_or_else(|| unreachable!("no {selector}"))
}

#[wasm_bindgen_test]
async fn a_turned_card_is_drawn_in_perspective_on_the_gpu_and_the_cpu() {
    // The CPU first: the page's own canvas.
    let tick = Signal::new(0u32);
    let seen = Rc::new(RefCell::new(None));
    start(AppConfig::new("3D CPU").cpu_only(), seen.clone(), tick);
    assert!(until(600, || renderer(&seen) == Some(RendererKind::Cpu)).await, "the window draws");
    for _ in 0..10 {
        let _ = JsFuture::from(next_frame()).await;
    }
    check(&canvas("[data-remedy-window] canvas"), tick, "cpu").await;
    if let Some(app) = seen.borrow().clone() {
        app.quit();
    }
    assert!(until(60, || !remedy_ui::web::is_running()).await);

    // Then the GPU, when the browser has one (WebGPU or WebGL2).
    let seen = Rc::new(RefCell::new(None));
    start(AppConfig::new("3D GPU").gpu_first(), seen.clone(), tick);
    let problem = || seen.borrow().as_ref().and_then(App::graphics_problem);
    until(36_000, || renderer(&seen) == Some(RendererKind::Gpu) || problem().is_some()).await;
    assert_eq!(renderer(&seen), Some(RendererKind::Gpu), "the GPU: {:?}", problem());
    let gpu = canvas("canvas[data-raw-handle]");
    let kind = context(&gpu);
    web_sys::console::log_1(&format!("GPU canvas context {kind}").into());
    for _ in 0..10 {
        let _ = JsFuture::from(next_frame()).await;
    }
    check(&gpu, tick, &format!("gpu ({kind})")).await;
    if let Some(app) = seen.borrow().clone() {
        app.quit();
    }
    assert!(until(60, || !remedy_ui::web::is_running()).await);
}

fn blue(p: [u8; 4]) -> bool {
    p[2] > 150 && p[0] < 90 && p[1] < 100
}

/// The face lies flat over the card's whole box: blue at its middle and both sides.
async fn check_shared(canvas: &web_sys::HtmlCanvasElement, tick: Signal<u32>, what: &str) {
    for _ in 0..600 {
        if pixel(canvas, tick, 400.0, 400.0).await[3] > 0 {
            break;
        }
    }
    let left = pixel(canvas, tick, 46.0, 140.0).await;
    let mid = pixel(canvas, tick, 140.0, 140.0).await;
    let right = pixel(canvas, tick, 234.0, 140.0).await;
    web_sys::console::log_1(&format!("{what}: left {left:?}, middle {mid:?}, right {right:?}").into());
    assert!(
        blue(left) && blue(mid) && blue(right),
        "{what}: the counter-turned face lies flat: {left:?} {mid:?} {right:?}"
    );
}

#[wasm_bindgen_test]
async fn a_child_sharing_its_parents_3d_space_turns_with_it_on_the_gpu_and_the_cpu() {
    let tick = Signal::new(0u32);
    let seen = Rc::new(RefCell::new(None));
    start_with(AppConfig::new("3D space CPU").cpu_only(), seen.clone(), tick, true);
    assert!(until(600, || renderer(&seen) == Some(RendererKind::Cpu)).await, "the window draws");
    for _ in 0..10 {
        let _ = JsFuture::from(next_frame()).await;
    }
    check_shared(&canvas("[data-remedy-window] canvas"), tick, "cpu").await;
    if let Some(app) = seen.borrow().clone() {
        app.quit();
    }
    assert!(until(60, || !remedy_ui::web::is_running()).await);

    let seen = Rc::new(RefCell::new(None));
    start_with(AppConfig::new("3D space GPU").gpu_first(), seen.clone(), tick, true);
    let problem = || seen.borrow().as_ref().and_then(App::graphics_problem);
    until(36_000, || renderer(&seen) == Some(RendererKind::Gpu) || problem().is_some()).await;
    assert_eq!(renderer(&seen), Some(RendererKind::Gpu), "the GPU: {:?}", problem());
    let gpu = canvas("canvas[data-raw-handle]");
    let kind = context(&gpu);
    for _ in 0..10 {
        let _ = JsFuture::from(next_frame()).await;
    }
    check_shared(&gpu, tick, &format!("gpu ({kind})")).await;
    if let Some(app) = seen.borrow().clone() {
        app.quit();
    }
    assert!(until(60, || !remedy_ui::web::is_running()).await);
}
