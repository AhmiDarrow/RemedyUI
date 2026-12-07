//! Elements turned in 3D: drawn projected, hit where the screen shows them, pointer input
//! in their own flat space, accessibility boxes as shown, and turning without repainting.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use remedy_ui_core::input::{Buttons, PointerEvent, PointerPhase, ScrollPhysics};
use remedy_ui_core::layout::Length;
use remedy_ui_core::style::{States, Style, StylePatch, StyleSheet, Theme};
use remedy_ui_core::{Color, Point, Size};
use remedy_ui_engine::compositor::Compositor;
use remedy_ui_engine::paint::{Backface, Perspective, Transform3d};
use remedy_ui_engine::render_cpu::{CpuCompositor, Frame};
use remedy_ui_engine::view::motion::{Motion, Spring, Target};
use remedy_ui_engine::view::{El, Ui};
use remedy_ui_text::FontCollection;

const W: u32 = 300;
const H: u32 = 300;
const SIZE: Size = Size { width: 300.0, height: 300.0 };
const RED: Color = Color { r: 220.0 / 255.0, g: 30.0 / 255.0, b: 30.0 / 255.0, a: 1.0 };

fn ui() -> Ui {
    let mut f = FontCollection::new();
    for face in remedy_ui_fonts::all() {
        let _ = f.add_static(face.data);
    }
    let mut sheet = StyleSheet::new();
    sheet.rule("window", None, States::NONE, StylePatch::default().background(Color::BLACK));
    Ui::new(Theme::dark_forest(), sheet, f)
}

fn sized(el: El, w: f32, h: f32) -> El {
    el.layout(|l| {
        l.width = Length::Px(w);
        l.height = Length::Px(h);
    })
}

/// A 100 × 80 red card at (100, 110) in the window, with `inner` filling it; and the card.
fn scene(ui: &Ui, inner: El) -> El {
    scene_in(ui, inner, |row| row)
}

/// [`scene`], with the card's parent made by `row`.
fn scene_in(ui: &Ui, inner: El, row: impl FnOnce(El) -> El) -> El {
    let card = sized(ui.el("card"), 100.0, 80.0).style(Style::new().background(RED)).child(inner);
    let row = row(ui.el("row").row()).child(sized(ui.el("spacer"), 100.0, 1.0)).child(card.clone());
    ui.root().child(ui.el("column").column().child(sized(ui.el("spacer"), 1.0, 110.0)).child(row));
    card
}

/// Draws frames, as a runner would: commits each frame's layers and presents.
struct Window {
    comp: Compositor,
    cpu: CpuCompositor,
    t: u64,
    last: Option<Frame>,
    rastered: usize,
}

impl Window {
    fn new() -> Self {
        Window {
            comp: Compositor::new(W, H, 1.0, ScrollPhysics::CLAMPED),
            cpu: CpuCompositor::new(),
            t: 0,
            last: None,
            rastered: 0,
        }
    }

    fn frame(&mut self, ui: &Ui) {
        ui.set_frame_time(Duration::from_millis(self.t));
        let f = ui.frame(SIZE, 1.0);
        if let Some(l) = f.layers {
            self.comp.commit(l);
        }
        let plan = self.comp.frame(Duration::from_millis(self.t));
        self.rastered = plan.raster.len();
        self.t += 16;
        match self.cpu.present(&plan, W, H, Color::BLACK) {
            Ok(frame) => self.last = Some(frame),
            Err(e) => unreachable!("draws: {e}"),
        }
    }

    fn px(&self, x: u32, y: u32) -> [u8; 4] {
        self.last.as_ref().and_then(|f| f.pixel(x, y)).unwrap_or([0; 4])
    }
}

fn is_red(p: [u8; 4]) -> bool {
    p[0] > 180 && p[1] < 80 && p[2] < 80
}

#[test]
fn a_turned_card_is_drawn_projected() {
    let ui = ui();
    let card = scene(&ui, ui.el("face"));
    let mut w = Window::new();
    w.frame(&ui);
    assert!(is_red(w.px(190, 150)), "flat, it reaches its right edge");
    card.set_transform_3d(Transform3d::new().rotate_y(60.0));
    w.frame(&ui);
    assert!(is_red(w.px(150, 150)), "its center stays put");
    assert!(!is_red(w.px(190, 150)), "turned, its right edge comes in");
    assert!(!is_red(w.px(110, 150)), "and so does its left");
}

/// A 100 × 80 clipping frame at (100, 110) in the window holding a red card its size; and
/// the card.
fn clipped_card(ui: &Ui) -> El {
    let card = sized(ui.el("card"), 100.0, 80.0).style(Style::new().background(RED));
    let frame = sized(ui.el("frame"), 100.0, 80.0).clip().child(card.clone());
    let row = ui.el("row").row().child(sized(ui.el("spacer"), 100.0, 1.0)).child(frame);
    ui.root().child(ui.el("column").column().child(sized(ui.el("spacer"), 1.0, 110.0)).child(row));
    card
}

/// The frame drawn through the compositor by the CPU and the GPU renderers.
fn both_renderers(ui: &Ui) -> (Frame, Frame) {
    use remedy_ui_engine::render_gpu::{GpuCompositor, GpuContext, GpuRenderer, LadderOptions};
    let f = ui.frame(SIZE, 1.0);
    let mut comp = Compositor::new(W, H, 1.0, ScrollPhysics::CLAMPED);
    if let Some(l) = f.layers {
        comp.commit(l);
    }
    let plan = comp.frame(Duration::ZERO);
    let cpu = CpuCompositor::new().present(&plan, W, H, Color::BLACK).unwrap_or_else(|e| unreachable!("{e}"));
    let ctx = GpuContext::new(&LadderOptions::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let mut gpu = GpuCompositor::new(GpuRenderer::new(ctx, None), LadderOptions::default());
    let g = gpu.present_to_frame(&plan, W, H, Color::BLACK).unwrap_or_else(|e| unreachable!("{e}"));
    (cpu, g)
}

#[test]
fn a_clipping_parent_clips_a_child_moved_in_3d() {
    let ui = ui();
    let card = clipped_card(&ui);
    // Slid right by 80 and grown about its center: past the frame's right edge, and its top
    // and bottom.
    card.set_transform_3d(Transform3d::new().translate(80.0, 0.0));
    let (cpu, gpu) = both_renderers(&ui);
    for (name, f) in [("CPU", &cpu), ("GPU", &gpu)] {
        let px = |x, y| f.pixel(x, y).unwrap_or([0; 4]);
        assert!(is_red(px(190, 150)), "{name}: the part still inside the frame is drawn");
        assert!(!is_red(px(230, 150)), "{name}: the part past the frame's edge is clipped");
        assert!(!is_red(px(270, 150)), "{name}: all the way to the card's moved edge");
    }
    card.set_transform_3d(Transform3d::new().scale_xy(1.6, 1.6));
    let (cpu, gpu) = both_renderers(&ui);
    for (name, f) in [("CPU", &cpu), ("GPU", &gpu)] {
        let px = |x, y| f.pixel(x, y).unwrap_or([0; 4]);
        assert!(is_red(px(150, 150)), "{name}: grown, its middle is drawn");
        assert!(!is_red(px(150, 100)), "{name}: grown past the frame's top, it is clipped");
        assert!(!is_red(px(150, 200)), "{name}: and past its bottom");
        assert!(!is_red(px(90, 150)), "{name}: and past its left");
    }
}

#[test]
fn a_clipping_parent_clips_a_turned_child_on_both_renderers() {
    let ui = ui();
    let card = clipped_card(&ui);
    // Grown and turned, its near edge reaches past the frame.
    card.set_transform_3d(
        Transform3d::new().scale(1.4).rotate_y(40.0).perspective(Perspective::Distance(300.0)),
    );
    let (cpu, gpu) = both_renderers(&ui);
    for (name, f) in [("CPU", &cpu), ("GPU", &gpu)] {
        let reds = (0..H)
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .filter(|&(x, y)| is_red(f.pixel(x, y).unwrap_or([0; 4])))
            .collect::<Vec<_>>();
        assert!(!reds.is_empty(), "{name}: the turned card is drawn");
        assert!(
            reds.iter().all(|&(x, y)| (100..200).contains(&x) && (110..190).contains(&y)),
            "{name}: nothing of it is drawn past the frame"
        );
    }
}

#[test]
fn hit_testing_follows_the_projection() {
    let ui = ui();
    let face = ui.el("face").layout(|l| {
        l.width = Length::Percent(100.0);
        l.height = Length::Percent(100.0);
    });
    let card = scene(&ui, face.clone());
    card.set_transform_3d(Transform3d::new().rotate_y(60.0));
    let mut w = Window::new();
    w.frame(&ui);
    let tree = ui.tree();
    assert_eq!(tree.hit_test(Point::new(150.0, 150.0)), Some(face.id()), "the center is the card's");
    assert_ne!(tree.hit_test(Point::new(190.0, 150.0)), Some(face.id()), "where it no longer shows is not");
    // The point under the pointer, in the card's own space: the center is its center, and a
    // point right of center lies further right on the turned card than on the screen.
    let c = card.local_point(Point::new(150.0, 150.0)).unwrap_or_else(|| unreachable!("on the card"));
    assert!((c.x - 50.0).abs() < 0.01 && (c.y - 40.0).abs() < 0.01, "{c:?}");
    let r = card.local_point(Point::new(165.0, 150.0)).unwrap_or_else(|| unreachable!("on the card"));
    assert!(r.x > 75.0 && r.x < 100.0, "{r:?}");
}

#[test]
fn pointer_input_arrives_in_the_elements_flat_space() {
    let ui = ui();
    let got = Rc::new(Cell::new(None));
    let seen = got.clone();
    let face = ui
        .el("face")
        .layout(|l| {
            l.width = Length::Percent(100.0);
            l.height = Length::Percent(100.0);
        })
        .on_pointer(move |e| {
            seen.set(Some(e.position));
            true
        });
    let card = scene(&ui, face.clone());
    card.set_transform_3d(Transform3d::new().rotate_y(-45.0).rotate_x(20.0));
    let mut w = Window::new();
    w.frame(&ui);
    let at = Point::new(160.0, 140.0);
    let expect = card.local_point(at).unwrap_or_else(|| unreachable!("on the card"));
    let e = PointerEvent::new(PointerPhase::Down, at).with_buttons(Buttons::PRIMARY);
    assert!(ui.pointer(&e));
    let p = got.get().unwrap_or_else(|| unreachable!("the face heard it"));
    let b = face.bounds().unwrap_or_default();
    assert!(
        (p.x - b.min.x - expect.x).abs() < 0.01 && (p.y - b.min.y - expect.y).abs() < 0.01,
        "{p:?} {expect:?}"
    );
}

#[test]
fn a_hidden_back_is_neither_drawn_nor_hit() {
    let ui = ui();
    let face = ui.el("face").layout(|l| {
        l.width = Length::Percent(100.0);
        l.height = Length::Percent(100.0);
    });
    let card = scene(&ui, face.clone());
    card.set_transform_3d(Transform3d::new().rotate_y(150.0).backface(Backface::Hidden));
    let mut w = Window::new();
    w.frame(&ui);
    assert!(!is_red(w.px(150, 150)));
    assert_ne!(ui.tree().hit_test(Point::new(150.0, 150.0)), Some(face.id()));
    // Edge on: a line, nothing to hit.
    card.set_transform_3d(Transform3d::new().rotate_y(90.0).perspective(Perspective::None));
    w.frame(&ui);
    assert_ne!(ui.tree().hit_test(Point::new(150.0, 150.0)), Some(face.id()));
}

#[test]
fn turning_moves_the_layer_without_repainting() {
    let ui = ui();
    let card = scene(&ui, ui.el("face"));
    let mut w = Window::new();
    card.set_transform_3d(Transform3d::new());
    w.frame(&ui);
    w.frame(&ui);
    card.animate(Target::RotateY(180.0), Motion::Spring(Spring::smooth(Duration::from_millis(300))));
    let mut turned = Vec::new();
    let mut rastered = 0;
    for _ in 0..30 {
        w.frame(&ui);
        rastered += w.rastered;
        turned.push(card.transform_3d_now().map_or(0.0, |t| t.rotate_y));
    }
    assert!(turned.windows(2).any(|p| p.first() != p.last()), "it moved: {turned:?}");
    // Its content is drawn again only where the turn magnifies it past a step of sharpness
    // (and back at rest): never each frame.
    assert!(rastered <= 2, "rastered {rastered} tiles in 30 frames");
    let end = turned.last().copied().unwrap_or(0.0);
    assert!((end - 180.0).abs() < 0.5, "it arrived: {end}");
}

#[test]
#[cfg(not(windows))]
fn accessibility_reports_the_box_as_shown() {
    use remedy_ui_core::a11y::{Role, Semantics};
    let ui = ui();
    let face = ui
        .el("face")
        .layout(|l| {
            l.width = Length::Percent(100.0);
            l.height = Length::Percent(100.0);
        })
        .semantics(Semantics::new(Role::Button).label("Turned"));
    let card = scene(&ui, face);
    card.set_transform_3d(Transform3d::new().rotate_y(60.0));
    ui.connect_accessibility();
    let mut w = Window::new();
    w.frame(&ui);
    let reader = ui.reader_view();
    let Some(node) = reader.iter().find(|n| n.name.as_deref() == Some("Turned")) else {
        unreachable!("node")
    };
    let b = node.bounds.unwrap_or_default();
    assert!(b.width() < 70.0 && b.width() > 30.0, "turned 60°, about half as wide: {b:?}");
    assert!(b.min.x > 100.0 && b.max.x < 200.0, "{b:?}");
}

#[test]
fn a_shared_camera_sees_children_from_one_eye() {
    let draw = |shared: bool| {
        let ui = ui();
        let card = scene_in(&ui, ui.el("face"), |row| {
            if shared { row.shared_perspective(Perspective::Distance(400.0)) } else { row }
        });
        card.set_transform_3d(Transform3d::new().rotate_y(40.0));
        let mut w = Window::new();
        w.frame(&ui);
        w.last.map(|f| f.pixels).unwrap_or_default()
    };
    assert_ne!(draw(false), draw(true));
}

#[test]
fn tilt_on_hover_leans_towards_the_pointer() {
    let ui = ui();
    let card = scene(&ui, ui.el("face")).tilt_on_hover(12.0);
    let mut w = Window::new();
    w.frame(&ui);
    let e = PointerEvent::new(PointerPhase::Move, Point::new(185.0, 115.0));
    let _ = ui.pointer(&e);
    for _ in 0..40 {
        w.frame(&ui);
    }
    let t = card.transform_3d_now().unwrap_or_default();
    assert!(t.rotate_y > 5.0, "the right edge dips: {t:?}");
    assert!(t.rotate_x > 5.0, "the top edge dips: {t:?}");
}

#[test]
fn nested_turns_hit_through_both() {
    let ui = ui();
    let button = sized(ui.el("button"), 40.0, 30.0);
    let inner = sized(ui.el("inner"), 60.0, 50.0).child(button.clone());
    let card = scene(&ui, inner.clone());
    card.set_transform_3d(Transform3d::new().rotate_x(30.0));
    inner.set_transform_3d(Transform3d::new().rotate_y(35.0));
    let mut w = Window::new();
    w.frame(&ui);
    // Where the button's center shows on screen: through the inner turn, then the card's.
    let b = button.bounds().unwrap_or_default();
    let tree = ui.tree();
    let center = b.center();
    let shown = tree
        .project_rect(button.id(), remedy_ui_core::Rect::from_points(center, center), true)
        .unwrap_or_else(|| unreachable!("it shows"))
        .min;
    assert_eq!(tree.hit_test(shown), Some(button.id()), "{shown:?}");
    let back = button.local_point(shown).unwrap_or_else(|| unreachable!("on the button"));
    assert!((back.x - 20.0).abs() < 0.05 && (back.y - 15.0).abs() < 0.05, "{back:?}");
}

const BLUE: Color = Color { r: 30.0 / 255.0, g: 30.0 / 255.0, b: 220.0 / 255.0, a: 1.0 };

fn is_blue(p: [u8; 4]) -> bool {
    p[2] > 180 && p[0] < 80 && p[1] < 80
}

/// A blue face filling the [`scene`] card, turned 45° one way while the card turns 45° the
/// other; and the face.
fn counter_turned(ui: &Ui, preserve: bool) -> El {
    let face = sized(ui.el("face"), 100.0, 80.0).style(Style::new().background(BLUE));
    let card = scene(ui, face.clone()).preserve_3d(preserve);
    card.set_transform_3d(Transform3d::new().rotate_y(-45.0));
    face.set_transform_3d(Transform3d::new().rotate_y(45.0));
    face
}

#[test]
fn preserving_3d_composes_a_childs_turn_with_its_parents() {
    let first = ui();
    let _ = counter_turned(&first, true);
    let ui = first;
    let mut w = Window::new();
    w.frame(&ui);
    // The turns cancel in 3D: the face lies flat, as wide as the card.
    assert!(is_blue(w.px(103, 150)) && is_blue(w.px(196, 150)), "{:?} {:?}", w.px(103, 150), w.px(196, 150));
    // And over the card's middle, where both lie at one depth: the child is drawn over its
    // parent there, as on the web (float noise in the composed turns used to put it behind).
    assert!(is_blue(w.px(150, 150)), "{:?}", w.px(150, 150));

    let ui = self::ui();
    let _ = counter_turned(&ui, false);
    let mut w = Window::new();
    w.frame(&ui);
    // Flattened, the face is drawn turned into the card, which turns again: narrower.
    assert!(is_blue(w.px(150, 150)));
    assert!(!is_blue(w.px(196, 150)) && !is_blue(w.px(103, 150)));
}

#[test]
fn preserving_3d_draws_what_is_behind_the_parent_behind_it() {
    let draw = |preserve: bool| {
        let ui = ui();
        let face = sized(ui.el("face"), 100.0, 80.0).style(Style::new().background(BLUE));
        let card = scene(&ui, face.clone()).preserve_3d(preserve);
        card.set_transform_3d(Transform3d::new().rotate_y(10.0));
        face.set_transform_3d({
            let mut t = Transform3d::new();
            t.depth = -30.0;
            t
        });
        let mut w = Window::new();
        w.frame(&ui);
        w.px(150, 150)
    };
    assert!(is_red(draw(true)), "pushed back, the face is behind the card: {:?}", draw(true));
    assert!(is_blue(draw(false)), "flattened, a child is always drawn over its parent");
}

#[test]
fn hit_testing_follows_a_preserved_3d_child() {
    let ui = ui();
    let face = counter_turned(&ui, true);
    let mut w = Window::new();
    w.frame(&ui);
    let tree = ui.tree();
    assert_eq!(tree.hit_test(Point::new(196.0, 150.0)), Some(face.id()), "where the face shows, flat");
    let p = face.local_point(Point::new(196.0, 150.0)).unwrap_or_else(|| unreachable!("on the face"));
    assert!((p.x - 96.0).abs() < 0.5 && (p.y - 40.0).abs() < 0.5, "{p:?}");
}

#[test]
fn opacity_flattens_a_preserved_3d_space() {
    let ui = ui();
    let face = sized(ui.el("face"), 100.0, 80.0).style(Style::new().background(BLUE));
    let card = scene(&ui, face.clone()).preserve_3d(true).style(Style::new().background(RED).opacity(0.99));
    card.set_transform_3d(Transform3d::new().rotate_y(-45.0));
    face.set_transform_3d(Transform3d::new().rotate_y(45.0));
    let mut w = Window::new();
    w.frame(&ui);
    assert!(!is_blue(w.px(196, 150)), "as on the web, see-through groups draw flat");
}

/// A cube of six coloured faces, 80 on a side, turned to show three; its colours, front,
/// right, top, back, left, bottom.
const FACES: [[u8; 3]; 6] =
    [[230, 40, 40], [40, 200, 40], [40, 40, 230], [230, 230, 40], [230, 40, 230], [40, 230, 230]];

fn cube(ui: &Ui, preserve: bool) -> El {
    let face = |[r, g, b]: [u8; 3], f: fn(Transform3d) -> Transform3d| {
        let el = ui
            .el("face")
            .layout(|l| {
                l.position = remedy_ui_core::layout::Position::Absolute;
                l.width = Length::Px(80.0);
                l.height = Length::Px(80.0);
            })
            .style(Style::new().background(Color::rgb8(r, g, b)));
        el.set_transform_3d(f(Transform3d::new()));
        el
    };
    let cube = sized(ui.el("cube"), 80.0, 80.0).preserve_3d(preserve);
    cube.set_transform_3d(
        Transform3d::new().rotate_x(-25.0).rotate_y(35.0).perspective(Perspective::Distance(400.0)),
    );
    // The back face last: flattened, it would be drawn over the front.
    let cube = cube
        .child(face(FACES[0], |t| t.depth(40.0)))
        .child(face(FACES[1], |t| t.rotate_y(90.0).translate(40.0, 0.0)))
        .child(face(FACES[2], |t| t.rotate_x(90.0).translate(0.0, -40.0)))
        .child(face(FACES[4], |t| t.rotate_y(-90.0).translate(-40.0, 0.0)))
        .child(face(FACES[5], |t| t.rotate_x(-90.0).translate(0.0, 40.0)))
        .child(face(FACES[3], |t| t.rotate_y(180.0).depth(-40.0)));
    ui.root().child(
        ui.el("column")
            .column()
            .child(sized(ui.el("spacer"), 1.0, 110.0))
            .child(ui.el("row").row().child(sized(ui.el("spacer"), 110.0, 1.0)).child(cube.clone())),
    );
    cube
}

/// How many pixels of each face's colour a frame shows.
fn face_counts(f: &Frame) -> [usize; 6] {
    FACES.map(|c| {
        f.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| c.iter().zip(p.iter()).all(|(a, b)| a.abs_diff(*b) <= 6))
            .count()
    })
}

#[test]
fn a_preserved_3d_cube_shows_its_three_near_faces() {
    let ui = ui();
    let _ = cube(&ui, true);
    let mut w = Window::new();
    w.frame(&ui);
    let n = face_counts(w.last.as_ref().unwrap_or_else(|| unreachable!("drew")));
    let shown = n.iter().filter(|&&c| c > 300).count();
    assert_eq!(shown, 3, "three faces show: {n:?}");
    assert_eq!(n[3], 0, "the back face is hidden behind the front: {n:?}");

    let ui = self::ui();
    let _ = cube(&ui, false);
    let mut w = Window::new();
    w.frame(&ui);
    let n = face_counts(w.last.as_ref().unwrap_or_else(|| unreachable!("drew")));
    assert!(n[3] > 300, "flattened, the back face is drawn last, over the front: {n:?}");
}

#[cfg(feature = "render-gpu")]
#[test]
fn a_preserved_3d_cube_draws_alike_on_the_gpu() {
    use remedy_ui_engine::render_gpu::{GpuCompositor, GpuContext, GpuRenderer, LadderOptions};
    let ui = ui();
    let _ = cube(&ui, true);
    let f = ui.frame(SIZE, 1.0);
    let mut comp = Compositor::new(W, H, 1.0, ScrollPhysics::CLAMPED);
    if let Some(l) = f.layers {
        comp.commit(l);
    }
    let plan = comp.frame(Duration::ZERO);
    let cpu = CpuCompositor::new().present(&plan, W, H, Color::BLACK).unwrap_or_else(|e| unreachable!("{e}"));
    let ctx = GpuContext::new(&LadderOptions::default()).unwrap_or_else(|e| unreachable!("{e}"));
    let mut gpu = GpuCompositor::new(GpuRenderer::new(ctx, None), LadderOptions::default());
    let g = gpu.present_to_frame(&plan, W, H, Color::BLACK).unwrap_or_else(|e| unreachable!("{e}"));
    let (cn, gn) = (face_counts(&cpu), face_counts(&g));
    for (c, g) in cn.iter().zip(gn) {
        assert!(c.abs_diff(g) <= c / 20 + 40, "CPU {cn:?}, GPU {gn:?}");
    }
}

#[test]
fn spinning_a_preserved_3d_cube_repaints_nothing() {
    let ui = ui();
    let cube = cube(&ui, true);
    let mut w = Window::new();
    w.frame(&ui);
    w.frame(&ui);
    let mut rastered = 0;
    let start = std::time::Instant::now();
    for i in 1..=60 {
        cube.set_transform_3d(
            Transform3d::new()
                .rotate_x(-25.0)
                .rotate_y(35.0 + 6.0 * i as f32)
                .perspective(Perspective::Distance(400.0)),
        );
        w.frame(&ui);
        rastered += w.rastered;
    }
    let per = start.elapsed() / 60;
    eprintln!(
        "preserved cube: {per:?} a frame (view, compositor and CPU present at {W}x{H}), {rastered} tiles rastered"
    );
    // Each face is painted once and only warped as the cube spins: a plane is drawn again
    // only when its turn crosses a step of sharpness (a few times in a whole turn), never
    // each frame (7 planes × 60 frames would be 420).
    assert!(rastered <= 7 * 4, "rastered {rastered} tiles in 60 frames");
    let n = face_counts(w.last.as_ref().unwrap_or_else(|| unreachable!("drew")));
    assert_eq!(
        n.iter().filter(|&&c| c > 300).count().clamp(2, 3),
        n.iter().filter(|&&c| c > 300).count(),
        "{n:?}"
    );
}

#[test]
fn the_cube_helper_builds_the_same_cube() {
    use remedy_ui_engine::view::space3d::{self, CubeFace};
    let ui = ui();
    // `CubeFace` order: front, right, back, left, top, bottom.
    let [front, right, top, back, left, bottom] = FACES;
    let faces = [front, right, back, left, top, bottom]
        .map(|[r, g, b]| ui.el("face").style(Style::new().background(Color::rgb8(r, g, b))));
    let c = space3d::cube(&ui, 80.0, faces);
    assert!(c.preserves_3d());
    c.set_transform_3d(
        Transform3d::new().rotate_x(-25.0).rotate_y(35.0).perspective(Perspective::Distance(400.0)),
    );
    ui.root().child(
        ui.el("column")
            .column()
            .child(sized(ui.el("spacer"), 1.0, 110.0))
            .child(ui.el("row").row().child(sized(ui.el("spacer"), 110.0, 1.0)).child(c)),
    );
    let mut w = Window::new();
    w.frame(&ui);
    let helper = face_counts(w.last.as_ref().unwrap_or_else(|| unreachable!("drew")));
    let by_hand = self::ui();
    let _ = cube(&by_hand, true);
    let mut w = Window::new();
    w.frame(&by_hand);
    let hand = face_counts(w.last.as_ref().unwrap_or_else(|| unreachable!("drew")));
    assert_eq!(helper, hand, "helper {helper:?}, by hand {hand:?}");
    // A four-sided prism of the cube's width puts its sides where the cube's are.
    let size = Size::new(80.0, 80.0);
    for (i, face) in
        [CubeFace::Front, CubeFace::Right, CubeFace::Back, CubeFace::Left].into_iter().enumerate()
    {
        let a = space3d::prism_side(i, 4, 80.0, 0.0).local(size).apply4([40.0, 40.0, 0.0]);
        let b = space3d::cube_face(face, 80.0).local(size).apply4([40.0, 40.0, 0.0]);
        let near = a.iter().zip(b.iter()).all(|(p, q)| (p - q).abs() < 1e-3);
        assert!(near, "{face:?}: {a:?} vs {b:?}");
    }
}

/// Two pixels that differ by at most 1/255 a channel, as resampling a picture may.
fn alike(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1)
}

/// A card that flips over inside a turned page (a projected layer inside a projected layer):
/// what each frame shows must not depend on the frames before it.
fn flip_in_page(ui: &Ui) -> (El, El) {
    let front = sized(ui.el("front"), 100.0, 80.0)
        .style(Style::new().background(RED))
        .transform_3d(Transform3d::new().backface(Backface::Hidden));
    let back = sized(ui.el("back"), 100.0, 80.0)
        .style(Style::new().background(Color::rgb8(30, 30, 200)))
        .transform_3d(Transform3d::new().rotate_y(180.0).backface(Backface::Hidden));
    let card = sized(ui.el("flip"), 100.0, 80.0)
        .child(front.layout(|l| l.position = remedy_ui_core::layout::Position::Absolute))
        .child(back.layout(|l| l.position = remedy_ui_core::layout::Position::Absolute))
        .transform_3d(Transform3d::new().rotate_y(180.0))
        .preserve_3d(true);
    let grid = sized(ui.el("grid"), 100.0, 80.0)
        .shared_perspective(Perspective::FieldOfView(30.0))
        .child(card.clone());
    let page = scene(ui, grid);
    page.set_transform_3d(Transform3d::new().rotate_y(-6.0));
    (page, card)
}

#[test]
fn a_flip_inside_a_turned_page_draws_the_same_whatever_came_before() {
    // Turned over frame by frame...
    let ui_a = ui();
    let (_, card_a) = flip_in_page(&ui_a);
    let mut a = Window::new();
    for i in 0..=30 {
        let f = i as f32 / 30.0;
        card_a.set_transform_3d(Transform3d::new().rotate_y(180.0 * (1.0 - f)));
        a.frame(&ui_a);
    }
    // ...and drawn straight at the end.
    let ui_b = ui();
    let (_, card_b) = flip_in_page(&ui_b);
    card_b.set_transform_3d(Transform3d::new().rotate_y(0.0));
    let mut b = Window::new();
    b.frame(&ui_b);
    b.frame(&ui_b);
    let mut differ = 0;
    for y in (110..190).step_by(4) {
        for x in (100..200).step_by(4) {
            if !alike(a.px(x, y), b.px(x, y)) {
                differ += 1;
            }
        }
    }
    assert!(is_red(b.px(150, 150)), "drawn straight, the front shows");
    assert_eq!(differ, 0, "the animated card ends as the card drawn straight does");
}

/// Four cards in a row, each turned over with a lift towards the eye, inside a page turned
/// with its own camera: the film case.
fn row_of_flips(ui: &Ui) -> (El, Vec<El>) {
    let mut cards = Vec::new();
    let mut row = ui.el("cards").row();
    for i in 0..4 {
        let front = sized(ui.el("front"), 60.0, 45.0)
            .style(Style::new().background(RED))
            .transform_3d(Transform3d::new().backface(Backface::Hidden))
            .layout(|l| l.position = remedy_ui_core::layout::Position::Absolute);
        let back = sized(ui.el("back"), 60.0, 45.0)
            .style(Style::new().background(Color::rgb8(30, 30, 200)))
            .transform_3d(Transform3d::new().rotate_y(180.0).backface(Backface::Hidden))
            .layout(|l| l.position = remedy_ui_core::layout::Position::Absolute);
        let card = sized(ui.el("flip"), 60.0, 45.0)
            .child(front)
            .child(back)
            .transform_3d(Transform3d::new().rotate_y(180.0))
            .preserve_3d(true);
        let _ = i;
        row = row.child(sized(ui.el("slot"), 64.0, 45.0).child(card.clone()));
        cards.push(card);
    }
    let row = row.shared_perspective(Perspective::FieldOfView(30.0));
    let page = ui.el("page").child(row);
    ui.root().child(
        ui.el("column")
            .column()
            .child(sized(ui.el("spacer"), 1.0, 120.0))
            .child(ui.el("r").row().child(sized(ui.el("s"), 20.0, 1.0)).child(page.clone())),
    );
    (page, cards)
}

fn film_frame(page: &El, cards: &[El], t: f32) {
    page.set_transform_3d(
        Transform3d::new()
            .origin(remedy_ui_engine::paint::Origin3d::LEFT)
            .rotate_y(-6.0 + 9.0 * t)
            .rotate_x(-4.0)
            .depth(-60.0 + 50.0 * t)
            .perspective(Perspective::FieldOfView(34.0)),
    );
    for (i, c) in cards.iter().enumerate() {
        let start = 0.1 + i as f32 * 0.15;
        let f = ((t - start) / 0.3).clamp(0.0, 1.0);
        let lift = (f * std::f32::consts::PI).sin();
        c.set_transform_3d(
            Transform3d::new().rotate_y(180.0 * (1.0 - f)).depth(lift * 30.0).rotate_x(lift * -4.0),
        );
    }
}

#[test]
fn a_row_of_flips_in_a_turned_page_draws_the_same_whatever_came_before() {
    let ui_a = ui();
    let (page_a, cards_a) = row_of_flips(&ui_a);
    let mut a = Window::new();
    for i in 0..=60 {
        film_frame(&page_a, &cards_a, i as f32 / 60.0);
        a.frame(&ui_a);
    }
    let ui_b = ui();
    let (page_b, cards_b) = row_of_flips(&ui_b);
    film_frame(&page_b, &cards_b, 1.0);
    let mut b = Window::new();
    b.frame(&ui_b);
    b.frame(&ui_b);
    let mut differ = Vec::new();
    for y in (100..200).step_by(2) {
        for x in (0..300).step_by(2) {
            if !alike(a.px(x, y), b.px(x, y)) {
                differ.push((x, y));
            }
        }
    }
    assert!(
        differ.is_empty(),
        "{} pixels differ, first {:?}",
        differ.len(),
        differ.iter().take(8).collect::<Vec<_>>()
    );
}

#[test]
fn a_faded_parent_fades_a_card_turned_in_3d_inside_it() {
    // The card is a layer of its own (turned); its parent row is a plain container at half
    // opacity, so the card must draw at half strength too.
    let ui = ui();
    let card = scene_in(&ui, ui.el("face"), |row| row.style(Style::new().opacity(0.5)));
    card.set_transform_3d(Transform3d::new().rotate_y(20.0));
    let mut w = Window::new();
    w.frame(&ui);
    let [r, g, b, _] = w.px(150, 150);
    assert!((90..=130).contains(&r) && g < 40 && b < 40, "half of red over black, got {r} {g} {b}");
}
