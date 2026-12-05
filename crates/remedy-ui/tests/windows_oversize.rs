//! A window that grows past the GPU's largest texture moves to the CPU renderer and goes on
//! drawing, and the app, idle by then, still quits from a timer. On a real Windows window; one
//! test per process (one event loop per process).
#![cfg(all(windows, feature = "gpu"))]

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use remedy_ui::{App, AppConfig, GeometryStore, RendererKind, Runner, Ui, Window, WindowSpec};
use remedy_ui_platform::bridge_windows::WindowsHooks;
use remedy_ui_platform::bridge_winit::winit::event_loop::EventLoop;
use remedy_ui_platform::bridge_winit::winit::platform::windows::EventLoopBuilderExtWindows;
use remedy_ui_platform::bridge_winit::{UserEvent, run_on};

#[derive(Default)]
struct Seen {
    before: Option<RendererKind>,
    after: Option<RendererKind>,
    /// The widest the window really was, in device pixels.
    width: f32,
}

/// Wider than any GPU's largest texture (16,384 on Direct3D 12, up to 32,768 on Vulkan), and
/// within the 65,535 the CPU renderer draws.
const WIDE: f32 = 40_000.0;

/// Once the window is on the GPU, makes it `WIDE` device pixels wide; then waits for the CPU.
fn watch(app: &App, ui: Ui, win: Window, seen: Rc<RefCell<Seen>>, since: Instant) {
    let a = app.clone();
    app.after(Duration::from_millis(100), move || {
        let now = win.renderer();
        let grown = seen.borrow().before.is_some();
        if !grown && now == Some(RendererKind::Gpu) {
            seen.borrow_mut().before = now;
            win.set_size(WIDE / ui.scale(), 80.0);
        } else if grown {
            seen.borrow_mut().after = now;
        }
        if seen.borrow().after == Some(RendererKind::Cpu) || since.elapsed() > Duration::from_secs(60) {
            a.quit();
        } else {
            watch(&a, ui, win, seen, since);
        }
    });
}

/// Watches once the window has been built.
fn start(app: &App, made: Rc<OnceCell<Ui>>, win: Window, seen: Rc<RefCell<Seen>>) {
    let a = app.clone();
    app.after(Duration::from_millis(100), move || match made.get() {
        Some(ui) => watch(&a, ui.clone(), win, seen, Instant::now()),
        None => start(&a, made.clone(), win, seen),
    });
}

#[test]
fn a_window_past_the_gpus_largest_texture_moves_to_the_cpu() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let s2 = seen.clone();
    let runner = Runner::with_geometry(
        AppConfig::new("RemedyUI oversize window test").gpu_first(),
        GeometryStore::in_memory(),
        move |app: &App| {
            // Without a resizing frame the system does not hold the window to the desktop's size.
            let mut spec = WindowSpec::new("RemedyUI oversize").size(200.0, 80.0).frameless().activate(false);
            spec.options.resizable = false;
            let made = Rc::new(OnceCell::new());
            let m2 = made.clone();
            let win = app.open(spec, move |ui, _| {
                let _ = m2.set(ui.clone());
                ui.root().child(ui.el("box").grow(1.0).fill_width());
            });
            let s3 = s2.clone();
            let m3 = made.clone();
            win.on_geometry(move |_, size| {
                let mut s = s3.borrow_mut();
                s.width = s.width.max(size.width * m3.get().map_or(1.0, Ui::scale));
            });
            start(app, made, win, s2);
        },
    );
    let event_loop = match EventLoop::<UserEvent>::with_user_event().with_any_thread(true).build() {
        Ok(e) => e,
        Err(e) => unreachable!("an event loop: {e}"),
    };
    let result = run_on(event_loop, runner, WindowsHooks::default());
    assert!(result.is_ok(), "{result:?}");
    let seen = seen.borrow();
    assert_eq!(seen.before, Some(RendererKind::Gpu), "starts on the GPU");
    assert!(seen.width > 32_768.0, "the window really grew: {}", seen.width);
    assert_eq!(seen.after, Some(RendererKind::Cpu), "past the GPU's largest texture it moved to the CPU");
}
