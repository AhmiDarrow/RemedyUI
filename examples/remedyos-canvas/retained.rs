use super::{HEIGHT, Message, WIDTH, host_threads, log, present, slider};
use alloc::rc::Rc;
use core::cell::Cell;
use remedy_ui_core::{
    Point, Rect,
    reactive::{Effect, Signal, on_cleanup},
    tree::{ElementId, Phase, Tree},
};
use remedy_ui_engine::raster::{RenderContext, kurbo, peniko::Color};
use remedy_ui_widgets::slider::SliderKey;

const ROW: usize = HEIGHT / 2;

#[derive(Clone, Copy)]
enum Adjust {
    Key(SliderKey),
    Pointer(f32),
}

struct Control {
    id: ElementId,
    value: Signal<f64>,
    painted: Rc<Cell<f64>>,
    effect: Effect,
    cleaned: Rc<Cell<bool>>,
}

impl Control {
    fn mount(tree: &Tree, name: &'static str, row: usize, initial: f64, route: Rc<Cell<u8>>) -> Option<Self> {
        let id = tree.create(name);
        tree.append(tree.root(), id).ok()?;
        tree.set_bounds(id, Rect::new(0.0, (row * ROW) as f32, WIDTH as f32, ((row + 1) * ROW) as f32))
            .ok()?;
        tree.set_focusable(id, true).ok()?;
        let cleaned = Rc::new(Cell::new(false));
        let painted = Rc::new(Cell::new(initial));
        let (value, effect) = tree
            .in_scope(id, || {
                let value = Signal::new(initial);
                let output = painted.clone();
                let effect = Effect::new(move || output.set(value.get()));
                let flag = cleaned.clone();
                on_cleanup(move || flag.set(true));
                (value, effect)
            })
            .ok()?;
        tree.on::<Adjust>(id, Phase::Bubble, move |cx, adjust| {
            route.set(if route.get() == 1 { 2 } else { 0 });
            let next = match *adjust {
                Adjust::Key(key) => slider::RANGE.on_key(value.get(), key, false),
                Adjust::Pointer(x) => slider::RANGE.at_x(x, WIDTH as f32, false),
            };
            value.set_if_changed(next);
            cx.set_handled();
        })
        .ok()?;
        Some(Self { id, value, painted, effect, cleaned })
    }

    fn disposed(&self) -> bool {
        self.cleaned.get() && !self.value.is_alive() && !self.effect.is_alive()
    }
}

struct Window {
    tree: Tree,
    controls: [Control; 2],
    route: Rc<Cell<u8>>,
}

impl Window {
    fn new() -> Option<Self> {
        let tree = Tree::new();
        let route = Rc::new(Cell::new(0));
        let first = route.clone();
        tree.on::<Adjust>(tree.root(), Phase::Capture, move |_, _| first.set(1)).ok()?;
        let last = route.clone();
        tree.on::<Adjust>(tree.root(), Phase::Bubble, move |_, _| {
            last.set(if last.get() == 2 { 3 } else { 0 });
        })
        .ok()?;
        let a = Control::mount(&tree, "upper", 0, 25.0, route.clone())?;
        let b = Control::mount(&tree, "lower", 1, 75.0, route.clone())?;
        tree.focus(a.id).ok()?.then_some(())?;
        Some(Self { tree, controls: [a, b], route })
    }

    fn adjust(&self, id: ElementId, event: Adjust) -> Option<()> {
        self.route.set(0);
        let dispatch = self.tree.dispatch(id, &event).ok()?;
        (dispatch.handlers_run == 3 && dispatch.handled_by == Some(id) && self.route.get() == 3).then_some(())
    }

    fn draw(&self, scene: &mut RenderContext) {
        for (row, control) in self.controls.iter().enumerate() {
            scene.set_transform(kurbo::Affine::translate((0.0, (row * ROW) as f64)));
            slider::draw(scene, control.painted.get(), ROW as f32);
            if self.tree.focused() == Some(control.id) {
                scene.set_paint(Color::from_rgb8(0x37, 0xe9, 0xaa));
                scene.fill_rect(&kurbo::Rect::new(4.0, 4.0, 12.0, 12.0));
            }
        }
        scene.set_transform(kurbo::Affine::IDENTITY);
    }

    fn close(self) -> Option<()> {
        for control in &self.controls {
            self.tree.remove(control.id).ok()?;
            if !control.disposed()
                || self.tree.contains(control.id)
                || self.tree.dispatch(control.id, &Adjust::Key(SliderKey::Right)).is_ok()
            {
                return None;
            }
        }
        (self.tree.len() == 1 && self.tree.focused().is_none()).then_some(())
    }
}

fn window(id: usize, x: usize, y: usize) -> Option<()> {
    let window = Window::new()?;
    let mut dirty = true;
    let mut frame = 0;
    let mut dragging = None;
    loop {
        if dirty {
            present(id, |scene| window.draw(scene))?;
            frame += 1;
            let [a, b] = &window.controls;
            log(format_args!(
                "frame={frame}|x={x}|y={y}|a={}|b={}|focus={}",
                a.painted.get() as u32,
                b.painted.get() as u32,
                if window.tree.focused() == Some(a.id) { "upper" } else { "lower" }
            ));
            dirty = false;
        }
        let event = Message::call(format_args!("REMEDY|canvas|op=event|id={id}"))?;
        match event.number("kind")? {
            0 => {
                Message::call(format_args!("REMEDY|sys|op=sleep|ms=20"))?;
            }
            1 if event.number("b")? == 1 => match (event.number("a")?, event.number("c")?) {
                (1, _) => break,
                (15, 0) => {
                    window.tree.focus_next()?;
                    dirty = true;
                }
                (code, ext) if ext != 0 => {
                    if let Some(key) = slider::extended_key(code) {
                        window.adjust(window.tree.focused()?, Adjust::Key(key))?;
                        dirty = true;
                    }
                }
                _ => {}
            },
            2 if event.number("a")? != 0 => {
                let px = event.field("b")?.parse::<i32>().ok()? as f32;
                let py = event.field("c")?.parse::<i32>().ok()? as f32;
                if let Some(target) = window.tree.hit_test(Point::new(px, py)) {
                    if window.tree.focus(target).ok()? {
                        window.adjust(target, Adjust::Pointer(px))?;
                        dragging = Some(target);
                        dirty = true;
                    }
                }
            }
            2 => dragging = None,
            3 => {
                if let Some(target) = dragging {
                    let px = event.field("a")?.parse::<i32>().ok()? as f32;
                    let current = window.controls.iter().find(|c| c.id == target)?;
                    if slider::RANGE.at_x(px, WIDTH as f32, false) != current.painted.get() {
                        window.adjust(target, Adjust::Pointer(px))?;
                        dirty = true;
                    }
                }
            }
            6 => break,
            _ => {}
        }
    }
    window.close()
}

pub(super) fn run(id: usize, x: usize, y: usize) -> Option<()> {
    host_threads::with_ui(|| window(id, x, y))?;
    log(format_args!("retained=1|cleanup=2|tls=preserved|worker=joined"));
    Some(())
}
