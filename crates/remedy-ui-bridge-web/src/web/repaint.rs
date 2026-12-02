//! The page's side of [`crate::repaint`]: the events and readings that say a canvas may have
//! lost its picture, and presenting every window again.

use std::cell::RefCell;
use std::rc::Rc;

use remedy_ui_core::host::HostEvent;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use super::dom::{self, Listener};
use super::{Driver, post};
use crate::repaint::{Placement, Repaint, WATCH_EVERY_MS};

/// Watching the page; dropping it stops the watch.
pub(crate) struct Watcher {
    window: web_sys::Window,
    interval: i32,
    _tick: Closure<dyn FnMut()>,
    _listeners: Vec<Listener>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.window.clear_interval_with_handle(self.interval);
    }
}

/// Where the browser window is, or `None` while the page is hidden.
fn placement(win: &web_sys::Window) -> Option<Placement> {
    if win.document()?.hidden() {
        return None;
    }
    let px = |v: Result<JsValue, JsValue>| v.ok().and_then(|v| v.as_f64()).unwrap_or(0.0) as i32;
    Some(Placement {
        x: px(win.screen_x()),
        y: px(win.screen_y()),
        width: px(win.inner_width()),
        height: px(win.inner_height()),
        ratio: win.device_pixel_ratio(),
    })
}

/// Has every window in sight present all of itself again (the runner damages the whole window
/// and asks for a frame when it is told it is back in sight).
fn present_everything(d: &Driver) {
    if dom::document().is_none_or(|doc| doc.hidden()) {
        return;
    }
    for w in d.windows() {
        if w.visible.get() && !w.minimized.get() {
            post(HostEvent::Occluded(w.id, false));
            w.request_frame();
        }
    }
}

/// Starts watching: a window that moves (no event says so), changes size or pixel ratio, a
/// page focused, shown again from the back-forward cache or made visible, and a canvas whose
/// context is lost or restored (they do not bubble, so they are caught on the way down).
pub(crate) fn watch(win: &web_sys::Window) -> Watcher {
    let state = Rc::new(RefCell::new(Repaint::default()));
    let tick = {
        let (state, win) = (state.clone(), win.clone());
        Closure::<dyn FnMut()>::new(move || {
            let Some(d) = super::driver() else { return };
            if state.borrow_mut().tick(placement(&win)) {
                present_everything(&d);
            }
        })
    };
    let interval = win
        .set_interval_with_callback_and_timeout_and_arguments_0(tick.as_ref().unchecked_ref(), WATCH_EVERY_MS)
        .unwrap_or(0);
    let mut ls = Vec::new();
    let mut disturbed_by = |target: &web_sys::EventTarget, kind: &'static str, capture: bool, shown: bool| {
        let state = state.clone();
        ls.push(Listener::with_capture(target, kind, capture, move |e| {
            let again = !shown || dom::get(&e, "persisted").as_bool() == Some(true);
            if again {
                state.borrow_mut().disturbed();
            }
        }));
    };
    disturbed_by(win, "focus", false, false);
    // `persisted`: shown again from the back-forward cache (a first load has nothing to redo).
    disturbed_by(win, "pageshow", false, true);
    for kind in ["contextlost", "contextrestored", "webglcontextlost", "webglcontextrestored"] {
        disturbed_by(win, kind, true, false);
    }
    if let Some(doc) = win.document() {
        let state = state.clone();
        let doc2 = doc.clone();
        ls.push(Listener::new(&doc, "visibilitychange", move |_| {
            if !doc2.hidden() {
                state.borrow_mut().disturbed();
            }
        }));
    }
    Watcher { window: win.clone(), interval, _tick: tick, _listeners: ls }
}
