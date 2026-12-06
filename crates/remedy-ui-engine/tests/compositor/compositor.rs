//! Commits, tiles, damage, compositor-side scrolling and animation.

use std::sync::Arc;
use std::time::Duration;

use remedy_ui_core::input::ScrollPhysics;
use remedy_ui_core::motion::{Easing, Motion};
use remedy_ui_core::{Color, CornerRadii, Point, Rect, Size, Vec2};
use remedy_ui_engine::compositor::*;
use remedy_ui_engine::paint::{Brush, DisplayList};

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}

fn solid(w: f32, h: f32) -> DisplayList {
    let mut l = DisplayList::new();
    l.fill_rect(Rect::new(0.0, 0.0, w, h), Brush::Solid(Color::BLACK));
    l
}

fn page(content_h: f32) -> LayerTree {
    let content = Layer::new(LayerId(2), Rect::new(0.0, 0.0, 400.0, content_h), solid(400.0, content_h));
    let scroller = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 400.0, 300.0), DisplayList::new())
        .scrolling(Size::new(400.0, content_h))
        .with_child(content);
    LayerTree::new(vec![scroller])
}

fn tiles(plan: &FramePlan) -> Vec<(LayerId, TileKey)> {
    plan.ops
        .iter()
        .filter_map(|o| match o {
            CompositeOp::Tile { layer, key, .. } => Some((*layer, *key)),
            _ => None,
        })
        .collect()
}

#[test]
fn mailbox_keeps_only_the_newest_commit() {
    let m = Mailbox::new();
    assert!(!m.post(1));
    assert!(m.post(2), "the untaken commit is replaced");
    assert!(m.is_pending());
    assert_eq!(m.take(), Some(2));
    assert_eq!(m.take(), None);
    let shared = Arc::new(Mailbox::new());
    let s2 = shared.clone();
    let t = std::thread::spawn(move || s2.post(LayerTree::default()));
    assert!(t.join().is_ok());
    assert!(shared.take().is_some(), "commits cross threads");
}

#[test]
fn damage_merges_overlaps_and_keeps_far_rects_apart() {
    let mut d = Damage::new();
    d.add(Rect::new(0.0, 0.0, 10.0, 10.0));
    d.add(Rect::new(5.0, 5.0, 15.0, 15.0));
    assert_eq!(d.rects(), &[Rect::new(0.0, 0.0, 15.0, 15.0)]);
    d.add(Rect::new(500.0, 500.0, 510.0, 510.0));
    assert_eq!(d.rects().len(), 2, "far apart rects stay separate");
    d.add(Rect::new(0.2, 100.5, 3.7, 101.0));
    assert!(d.rects().contains(&Rect::new(0.0, 100.0, 4.0, 101.0)), "snapped out to whole pixels");
    d.clip_to(Rect::new(0.0, 0.0, 100.0, 120.0));
    assert_eq!(d.rects().len(), 2, "the far rect is clipped away");
}

#[test]
fn first_frame_is_fully_damaged_and_an_idle_frame_has_none() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(page(1000.0));
    let p = c.frame(ms(0));
    assert_eq!(p.damage.rects(), &[Rect::new(0.0, 0.0, 400.0, 300.0)]);
    assert!(!p.raster.is_empty());
    assert_eq!(c.last_reused_tiles(), 0);
    assert!(!p.animating);
    let p = c.frame(ms(16));
    assert!(p.damage.is_empty(), "nothing changed");
    assert!(p.raster.is_empty(), "nothing re-rasters");
    assert_eq!(c.last_reused_tiles(), tiles(&p).len());
}

#[test]
fn only_visible_and_prefetch_tiles_raster() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(page(10_000.0));
    let p = c.frame(ms(0));
    let rows: Vec<i32> = p.raster.iter().filter(|r| r.layer == LayerId(2)).map(|r| r.key.row).collect();
    assert!(rows.contains(&0) && rows.contains(&1), "visible rows: 300px tall over 256px tiles");
    assert!(rows.contains(&2), "one prefetch row");
    assert!(!rows.contains(&3), "nothing far away");
    let first_prefetch = p.raster.iter().position(|r| !r.visible);
    let last_visible = p.raster.iter().rposition(|r| r.visible);
    assert!(first_prefetch > last_visible, "visible tiles come first");
    let shown = tiles(&p);
    assert!(shown.iter().all(|(_, k)| k.row <= 1), "only visible tiles composite");
}

#[test]
fn scrolling_moves_tiles_without_rerastering_and_damages_the_viewport() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(page(10_000.0));
    let _ = c.frame(ms(0));
    assert!(c.scroll_by(LayerId(1), Vec2::new(0.0, 100.0)));
    let p = c.frame(ms(16));
    assert!(p.raster.iter().all(|r| r.key.row >= 3), "rows 0-2 were rastered already: {:?}", p.raster);
    assert!(!p.damage.is_empty());
    let moved = p.ops.iter().find_map(|o| match o {
        CompositeOp::Tile { layer: LayerId(2), key: TileKey { row: 1, .. }, transform, .. } => {
            Some(transform.0[5])
        }
        _ => None,
    });
    assert_eq!(moved, Some(-100.0), "content moved up by the scroll");
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::new(0.0, 100.0)));
}

#[test]
fn scroll_offsets_clamp_and_survive_commits() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(page(1000.0));
    c.scroll_by(LayerId(1), Vec2::new(0.0, 5000.0));
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::new(0.0, 700.0)), "clamped to content minus viewport");
    c.commit(page(1000.0));
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::new(0.0, 700.0)), "kept across commits");
    c.commit(page(500.0));
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::new(0.0, 200.0)), "clamped when content shrinks");
    c.commit(LayerTree::default());
    assert_eq!(c.scroll_offset(LayerId(1)), None, "dropped with the layer");
}

#[test]
fn scrolls_that_are_not_numbers_move_nothing() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::BOUNCING);
    c.commit(page(1000.0));
    c.set_scroll_offset(LayerId(1), Vec2::new(0.0, 100.0));
    assert!(!c.set_scroll_offset(LayerId(1), Vec2::new(0.0, f32::NAN)));
    assert!(!c.scroll_to_snapped(LayerId(1), Vec2::new(f32::NAN, 0.0)));
    assert!(!c.scroll_by(LayerId(1), Vec2::new(0.0, f32::INFINITY)));
    assert!(!c.fling(LayerId(1), Vec2::new(0.0, f32::NAN)));
    assert_eq!(c.scroll_at(Point::new(10.0, 10.0), Vec2::new(0.0, f32::NAN)), None);
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::new(0.0, 100.0)));
    // To the end, as far as it goes, is still a number.
    assert!(c.set_scroll_offset(LayerId(1), Vec2::new(0.0, f32::INFINITY)));
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::new(0.0, 700.0)));
}

#[test]
fn flings_animate_then_settle() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(page(100_000.0));
    let _ = c.frame(ms(0));
    c.fling(LayerId(1), Vec2::new(0.0, 3000.0));
    assert!(c.is_animating(ms(0)));
    let mut t = 0;
    let mut last = 0.0;
    while c.frame(ms(t)).animating {
        let y = c.scroll_offset(LayerId(1)).map_or(0.0, |v| v.y);
        assert!(y >= last, "a fling moves one way");
        last = y;
        t += 16;
        assert!(t < 20_000, "the fling must stop");
    }
    assert!(last > 500.0, "it travelled: {last}");
    assert!(!c.is_animating(ms(t)));
}

#[test]
fn wheel_routes_to_the_innermost_scroller_then_outward() {
    let inner_content = Layer::new(LayerId(4), Rect::new(0.0, 0.0, 200.0, 400.0), solid(200.0, 400.0));
    let inner = Layer::new(LayerId(3), Rect::new(0.0, 50.0, 200.0, 150.0), DisplayList::new())
        .scrolling(Size::new(200.0, 400.0))
        .with_child(inner_content);
    let content =
        Layer::new(LayerId(2), Rect::new(0.0, 0.0, 400.0, 1000.0), solid(400.0, 1000.0)).with_child(inner);
    let outer = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 400.0, 300.0), DisplayList::new())
        .scrolling(Size::new(400.0, 1000.0))
        .with_child(content);
    let mut c = Compositor::new(1000, 700, 2.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![outer]));
    let _ = c.frame(ms(0));
    let at = Point::new(100.0, 200.0); // device pixels inside the inner scroller (50..150 logical)
    assert_eq!(c.scroll_at(at, Vec2::new(0.0, 200.0)), Some(LayerId(3)));
    assert_eq!(c.scroll_offset(LayerId(3)), Some(Vec2::new(0.0, 100.0)), "device delta divided by scale");
    assert_eq!(c.scroll_at(at, Vec2::new(0.0, 1000.0)), Some(LayerId(3)));
    assert_eq!(c.scroll_offset(LayerId(3)), Some(Vec2::new(0.0, 300.0)), "the inner one reaches its end");
    assert_eq!(c.scroll_at(at, Vec2::new(0.0, 100.0)), Some(LayerId(1)), "an exhausted inner hands outward");
    assert_eq!(c.scroll_at(Point::new(900.0, 650.0), Vec2::new(0.0, 10.0)), None, "outside every scroller");
}

#[test]
fn content_changes_damage_only_their_layer() {
    let a = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 50.0, 50.0), solid(50.0, 50.0));
    let b = Layer::new(LayerId(2), Rect::new(200.0, 200.0, 250.0, 250.0), solid(50.0, 50.0));
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![a.clone(), b.clone()]));
    let _ = c.frame(ms(0));
    let mut b2 = b;
    b2.content_version = 1;
    c.commit(LayerTree::new(vec![a, b2]));
    let p = c.frame(ms(16));
    assert_eq!(p.damage.rects(), &[Rect::new(200.0, 200.0, 250.0, 250.0)]);
    assert_eq!(p.raster.len(), 1, "only the changed layer re-rasters");
    assert_eq!(p.raster.first().map(|r| r.layer), Some(LayerId(2)));
}

#[test]
fn growing_content_preserves_unchanged_interior_tiles() {
    let layer = |height, version| {
        let mut content = solid(128.0, 300.0);
        content.fill_rect(Rect::new(0.0, 300.0, 128.0, height), Brush::Solid(Color::WHITE));
        let mut layer = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 128.0, height), content);
        layer.content_version = version;
        LayerTree::new(vec![layer])
    };
    let mut c = Compositor::new(128, 600, 1.0, ScrollPhysics::CLAMPED);
    c.commit(layer(350.0, 0));
    assert_eq!(c.frame(ms(0)).raster.len(), 2);
    c.commit(layer(520.0, 1));
    let grown = c.frame(ms(16));
    assert_eq!(grown.raster.iter().map(|r| (r.key.row, r.height)).collect::<Vec<_>>(), [(1, 256), (2, 8)]);
    c.commit(layer(350.0, 2));
    let shrunk = c.frame(ms(32));
    assert_eq!(shrunk.raster.iter().map(|r| (r.key.row, r.height)).collect::<Vec<_>>(), [(1, 94)]);
}

#[test]
fn removed_layers_damage_and_release_their_tiles() {
    let a = Layer::new(LayerId(1), Rect::new(10.0, 10.0, 60.0, 60.0), solid(50.0, 50.0));
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![a]));
    let _ = c.frame(ms(0));
    c.commit(LayerTree::default());
    let p = c.frame(ms(16));
    assert_eq!(p.damage.rects(), &[Rect::new(10.0, 10.0, 60.0, 60.0)]);
    assert_eq!(p.released, vec![(LayerId(1), TileKey { col: 0, row: 0, scale: 64 })]);
}

#[test]
fn compositor_animations_run_without_commits() {
    let a = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 100.0, 100.0), solid(100.0, 100.0));
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![a]));
    let _ = c.frame(ms(0));
    let tween = Motion::Tween { duration: ms(100), easing: Easing::Linear };
    c.animate_offset(LayerId(1), Vec2::new(100.0, 0.0), tween, ms(0));
    c.animate_opacity(LayerId(1), 0.5, tween, ms(0));
    let mid = c.frame(ms(50));
    assert!(mid.animating);
    assert!(mid.raster.is_empty(), "moving and fading re-rasters nothing");
    let x = mid.ops.iter().find_map(|o| match o {
        CompositeOp::Tile { transform, .. } => Some(transform.0[4]),
        _ => None,
    });
    assert_eq!(x, Some(50.0));
    assert!(mid.ops.iter().any(|o| matches!(o, CompositeOp::PushOpacity(v) if (*v - 0.75).abs() < 1e-4)));
    assert_eq!(mid.damage.bounds(), Some(Rect::new(0.0, 0.0, 150.0, 100.0)), "old and new positions");
    let end = c.frame(ms(200));
    assert!(!end.animating);
    assert!(!c.is_animating(ms(200)));
}

#[test]
fn reduced_motion_jumps_animations_to_their_end() {
    let a = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 100.0, 100.0), solid(100.0, 100.0));
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.set_reduced_motion(true);
    c.commit(LayerTree::new(vec![a]));
    c.animate_offset(
        LayerId(1),
        Vec2::new(100.0, 0.0),
        Motion::Tween { duration: ms(500), easing: Easing::Linear },
        ms(0),
    );
    let p = c.frame(ms(1));
    assert!(!p.animating);
}

#[test]
fn clips_wrap_children_and_hide_offscreen_layers() {
    let child = Layer::new(LayerId(2), Rect::new(0.0, 0.0, 300.0, 300.0), solid(300.0, 300.0));
    let clipper = Layer::new(LayerId(1), Rect::new(10.0, 10.0, 110.0, 110.0), DisplayList::new())
        .clipped(CornerRadii::all(8.0))
        .with_child(child);
    let away = Layer::new(LayerId(3), Rect::new(5000.0, 0.0, 5100.0, 100.0), solid(100.0, 100.0));
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![clipper, away]));
    let p = c.frame(ms(0));
    assert!(
        matches!(p.ops.first(), Some(CompositeOp::PushClip { radii, .. }) if *radii == CornerRadii::all(8.0))
    );
    assert!(matches!(p.ops.last(), Some(CompositeOp::PopClip)));
    assert!(p.raster.iter().all(|r| r.layer != LayerId(3)), "off-screen layers raster nothing");
    let child_tiles: Vec<_> = p.raster.iter().filter(|r| r.layer == LayerId(2)).collect();
    assert_eq!(child_tiles.len(), 1, "only the visible tile: a fixed clip does not prefetch");
}

#[test]
fn high_dpi_uses_larger_tiles_and_scale_changes_reraster() {
    let a = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 100.0, 100.0), solid(100.0, 100.0));
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![a]));
    let p = c.frame(ms(0));
    assert_eq!(p.raster.first().map(|r| (r.width, r.height, r.raster_scale)), Some((100, 100, 1.0)));
    c.resize(800, 600, 2.0);
    let p = c.frame(ms(16));
    assert_eq!(p.raster.first().map(|r| (r.width, r.raster_scale)), Some((200, 2.0)));
    assert_eq!(
        p.released,
        vec![(LayerId(1), TileKey { col: 0, row: 0, scale: 64 })],
        "old-scale tiles are freed"
    );
    assert_eq!(p.damage.rects(), &[Rect::new(0.0, 0.0, 800.0, 600.0)]);
    assert_eq!(tile_pixels(2.0), 512);
}

#[test]
fn trim_memory_frees_tiles_outside_the_prefetch_area() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(page(10_000.0));
    let _ = c.frame(ms(0));
    c.set_scroll_offset(LayerId(1), Vec2::new(0.0, 5000.0));
    let _ = c.frame(ms(16));
    c.trim_memory();
    let p = c.frame(ms(32));
    let freed: Vec<i32> = p.released.iter().map(|(_, k)| k.row).collect();
    assert!(freed.contains(&0) && freed.contains(&1), "the top rows are released: {freed:?}");
    assert!(freed.iter().all(|r| *r < 18), "rows near the new offset stay");
}

struct Recorder(std::sync::mpsc::Sender<f32>);

impl Presenter for Recorder {
    fn present(&mut self, plan: &FramePlan) {
        let y = plan.ops.iter().find_map(|o| match o {
            CompositeOp::Tile { layer: LayerId(2), transform, .. } => Some(transform.0[5]),
            _ => None,
        });
        let _ = self.0.send(y.unwrap_or(f32::NAN));
    }
}

#[test]
fn scrolling_keeps_the_display_rate_while_the_ui_thread_is_stalled() {
    let (tx, rx) = std::sync::mpsc::channel();
    let comp = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    let thread = match CompositorThread::spawn(comp, Recorder(tx)) {
        Ok(t) => t,
        Err(e) => unreachable!("{e}"),
    };
    thread.commit(page(100_000.0));
    thread.vsync(ms(0));
    assert!(thread.wait_report(Duration::from_secs(5)).is_some_and(|r| r.presented));

    // The UI thread stalls (a slow handler) until the test releases it, after every frame.
    let (release, stalled) = std::sync::mpsc::channel::<()>();
    let ui = std::thread::spawn(move || stalled.recv().is_ok());
    thread.fling(LayerId(1), Vec2::new(0.0, 4000.0));
    let mut presented = 0;
    for i in 1..=30u64 {
        thread.vsync(ms(i * 16));
        let r = thread.wait_report(Duration::from_secs(5));
        assert!(r.is_some(), "every vsync is answered");
        presented += usize::from(r.is_some_and(|r| r.presented));
    }
    assert!(!ui.is_finished(), "the UI thread was stalled the whole time");
    let _ = release.send(());
    assert_eq!(presented, 30, "a new frame on every refresh");
    let offsets: Vec<f32> = rx.try_iter().collect();
    assert!(
        offsets.windows(2).all(|w| matches!(w, [a, b] if b < a)),
        "content moves on every frame: {offsets:?}"
    );
    assert!(ui.join().is_ok_and(|released| released));
}

#[test]
fn an_unchanged_frame_presents_nothing() {
    let (tx, rx) = std::sync::mpsc::channel();
    let thread =
        match CompositorThread::spawn(Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED), Recorder(tx)) {
            Ok(t) => t,
            Err(e) => unreachable!("{e}"),
        };
    thread.commit(page(1000.0));
    thread.vsync(ms(0));
    thread.vsync(ms(16));
    thread.vsync(ms(32));
    let reports: Vec<FrameReport> =
        (0..3).filter_map(|_| thread.wait_report(Duration::from_secs(5))).collect();
    assert_eq!(reports.iter().map(|r| r.presented).collect::<Vec<_>>(), vec![true, false, false]);
    assert_eq!(rx.try_iter().count(), 1, "the presenter ran once");
    // A commit of the same unchanged tree still presents nothing.
    thread.commit(page(1000.0));
    thread.vsync(ms(48));
    assert!(thread.wait_report(Duration::from_secs(5)).is_some_and(|r| !r.presented));
    assert!(thread.stop().is_some());
}

#[test]
fn followers_move_with_their_leader_in_the_same_frame() {
    let body = |id: u64, w: f32| {
        Layer::new(LayerId(id), Rect::new(0.0, 0.0, 200.0, 300.0), DisplayList::new())
            .scrolling(Size::new(w, 3000.0))
            .with_child(Layer::new(LayerId(id + 100), Rect::new(0.0, 0.0, w, 3000.0), solid(w, 3000.0)))
    };
    let leader = body(1, 800.0);
    let mut frozen = body(2, 200.0);
    frozen.scroll_follow = Some(ScrollFollow { leader: LayerId(1), x: false, y: true });
    let mut header = Layer::new(LayerId(3), Rect::new(0.0, 0.0, 200.0, 30.0), DisplayList::new())
        .scrolling(Size::new(800.0, 30.0))
        .with_child(Layer::new(LayerId(103), Rect::new(0.0, 0.0, 800.0, 30.0), solid(800.0, 30.0)));
    header.scroll_follow = Some(ScrollFollow { leader: LayerId(1), x: true, y: false });
    let mut c = Compositor::new(600, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![leader, frozen, header]));
    let _ = c.frame(ms(0));
    assert!(c.scroll_by(LayerId(1), Vec2::new(120.0, 500.0)));
    let _ = c.frame(ms(16));
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::new(120.0, 500.0)));
    assert_eq!(
        c.scroll_offset(LayerId(2)),
        Some(Vec2::new(0.0, 500.0)),
        "the frozen pane follows vertically only"
    );
    assert_eq!(
        c.scroll_offset(LayerId(3)),
        Some(Vec2::new(120.0, 0.0)),
        "the header follows horizontally only"
    );
}

fn beam_scene() -> (Compositor, Layer) {
    // A big static backdrop and a small beam layer that spins about its own center.
    let backdrop = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 400.0, 300.0), solid(400.0, 300.0));
    let mut beam = Layer::new(LayerId(2), Rect::new(300.0, 20.0, 360.0, 80.0), solid(60.0, 60.0));
    beam.ambient = vec![AmbientLoop::spin(Point::new(30.0, 30.0), ms(4000))];
    let c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    (c, backdrop.with_child(beam.clone()))
}

#[test]
fn ambient_loops_run_at_the_ambient_rate_and_damage_only_their_layer() {
    let (mut c, root) = beam_scene();
    c.commit(LayerTree::new(vec![root]));
    let first = c.frame(ms(0));
    assert_eq!(first.wake_in, Some(Duration::from_secs(1) / 30), "the default ambient rate");
    assert!(!first.animating, "not every vsync");
    c.set_ambient(Some(ms(100)));
    let p = c.frame(ms(100));
    assert_eq!(p.wake_in, Some(ms(100)));
    assert!(p.raster.is_empty(), "a turn re-rasters nothing");
    let d = p.damage.bounds().unwrap_or(Rect::ZERO);
    assert!(d.min.x >= 280.0 && d.max.x <= 380.0 && d.max.y <= 100.0, "only around the beam: {d:?}");
}

#[test]
fn paused_loops_hold_still_ask_nothing_and_resume_without_a_jump() {
    let (mut c, root) = beam_scene();
    c.commit(LayerTree::new(vec![root]));
    let _ = c.frame(ms(0));
    let _ = c.frame(ms(1000));
    c.set_ambient(None);
    let held = c.frame(ms(2000));
    assert_eq!(held.wake_in, None);
    assert!(held.damage.is_empty(), "nothing moved while paused");
    assert!(c.frame(ms(60_000)).damage.is_empty());
    c.set_ambient(Some(ms(33)));
    let back = c.frame(ms(61_000));
    assert!(back.damage.is_empty(), "resumes where it stopped");
    assert!(!c.frame(ms(61_033)).damage.is_empty());
}

#[test]
fn loops_rest_under_reduced_motion_and_offscreen_loops_ask_nothing() {
    let (mut c, root) = beam_scene();
    c.set_reduced_motion(true);
    c.commit(LayerTree::new(vec![root]));
    let _ = c.frame(ms(0));
    let p = c.frame(ms(500));
    assert_eq!(p.wake_in, None);
    assert!(p.damage.is_empty());

    let mut away = Layer::new(LayerId(3), Rect::new(5000.0, 0.0, 5100.0, 100.0), solid(100.0, 100.0));
    away.ambient = vec![AmbientLoop::pulse(0.5, 1.0, ms(1000))];
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![away]));
    assert_eq!(c.frame(ms(0)).wake_in, None, "an unseen loop keeps no frames coming");
}

fn glass_plan(damage: &[Rect]) -> FramePlan {
    let mut plan = FramePlan::default();
    plan.ops.push(CompositeOp::Backdrop {
        transform: remedy_ui_engine::paint::Affine::IDENTITY,
        rect: Rect::new(200.0, 200.0, 300.0, 300.0),
        radii: CornerRadii::all(0.0),
        blur: 0.0,
        opacity: 1.0,
    });
    for &r in damage {
        plan.damage.add(r);
    }
    plan
}

#[test]
fn glass_damage_stays_on_the_grid_after_merging_with_a_neighbour() {
    // The first rect is near the glass and snaps to (192, 192); the second does not touch the
    // glass but touches the snapped rect, and their union starts at x 149, off the grid.
    let plan = glass_plan(&[Rect::new(230.0, 230.0, 240.0, 240.0), Rect::new(150.0, 200.0, 191.0, 210.0)]);
    let rects = plan.redraw_rects(1000, 800, true, 0.0);
    assert!(!rects.is_empty());
    // The glass reads its box and a pixel around it (no blur): all of it is drawn again.
    let reads = Rect::new(199.0, 199.0, 301.0, 301.0);
    assert!(rects.iter().any(|r| r.intersect(reads) == Some(reads)), "{rects:?} draw only part of the glass");
    for r in rects {
        assert_eq!((r.min.x % 64.0, r.min.y % 64.0), (0.0, 0.0), "{r:?} redraws glass off the 64-pixel grid");
    }
}

#[test]
fn damage_expansion_clips_and_merges_in_order() {
    let mut plan = FramePlan::default();
    for rect in [
        Rect::new(-2.0, -2.0, 4.0, 4.0),
        Rect::new(90.0, 30.0, 105.0, 35.0),
        Rect::new(38.0, 15.0, 42.0, 19.0),
        Rect::new(6.0, 0.0, 14.0, 4.0),
    ] {
        plan.damage.add(rect);
    }
    assert_eq!(plan.damage.rects().len(), 4);
    assert_eq!(
        plan.redraw_rects(100, 60, true, 0.0),
        [
            Rect::new(37.0, 14.0, 43.0, 20.0),
            Rect::new(89.0, 29.0, 100.0, 36.0),
            Rect::new(0.0, 0.0, 15.0, 5.0),
        ],
    );
    assert_eq!(plan.redraw_rects(100, 60, true, 10_000.0), [Rect::new(0.0, 0.0, 100.0, 36.0)]);
}

#[test]
fn scattered_damage_redraws_one_rect_around_it() {
    let dots: Vec<Rect> = (0..12)
        .map(|i| {
            Rect::new(
                i as f32 * 150.0,
                (i % 3) as f32 * 300.0,
                i as f32 * 150.0 + 4.0,
                (i % 3) as f32 * 300.0 + 4.0,
            )
        })
        .collect();
    let mut plan = FramePlan::default();
    for &r in &dots {
        plan.damage.add(r);
    }
    assert_eq!(plan.damage.rects().len(), 12);
    // Renders that cost a million pixels each: one rectangle around them all is cheaper.
    let rects = plan.redraw_rects(3840, 2160, true, 1.0e6);
    assert_eq!(rects.len(), 1, "one render instead of twelve");
    for d in dots {
        assert!(rects.iter().any(|r| r.intersect(d) == Some(d)), "{d:?} is still redrawn");
    }
    // Renders that cost little: the dots are drawn one by one, not the area between them.
    assert_eq!(plan.redraw_rects(3840, 2160, true, 0.0).len(), 12);
}

#[test]
fn trees_any_depth_are_walked_and_dropped_on_a_threads_stack() {
    // A tree nesting tens of thousands of layers: committed, walked, diffed and dropped on a
    // test thread's stack (2 MB), with balanced ops and the deepest layer's tiles drawn.
    const N: u64 = 20_000;
    let full = Rect::new(0.0, 0.0, 200.0, 200.0);
    let tree = |opacity: f32| {
        let mut layer = Layer::new(LayerId(N + 1), full, solid(200.0, 200.0));
        for i in 0..N {
            let mut parent = Layer::new(LayerId(i + 1), full, DisplayList::new());
            match i % 3 {
                0 => parent.clip = Some(CornerRadii::ZERO),
                1 => parent.opacity = opacity,
                _ => parent.filters.push(remedy_ui_engine::paint::Filter::Blur { radius: 0.0 }),
            }
            layer = parent.with_child(layer);
        }
        LayerTree::new(vec![layer])
    };
    let t = tree(0.999);
    let mut seen = 0u64;
    t.for_each(|_| seen += 1);
    assert_eq!(seen, N + 1, "every layer visited");
    assert!(t.find(LayerId(N + 1)).is_some(), "the deepest layer found");
    let mut comp = Compositor::new(200, 200, 1.0, ScrollPhysics::CLAMPED);
    comp.commit(t);
    let plan = comp.frame(ms(0));
    let depth = plan.ops.iter().try_fold(0i64, |d, op| {
        let d = match op {
            CompositeOp::PushClip { .. } | CompositeOp::PushOpacity(_) | CompositeOp::PushFilter { .. } => {
                d + 1
            }
            CompositeOp::PopClip | CompositeOp::PopOpacity | CompositeOp::PopFilter => d - 1,
            _ => d,
        };
        (d >= 0).then_some(d)
    });
    assert_eq!(depth, Some(0), "pushes and pops balance");
    assert!(tiles(&plan).iter().any(|(l, _)| *l == LayerId(N + 1)), "the deepest layer drawn");
    // A second commit diffs against the first, and drops it.
    comp.commit(tree(0.99));
    let plan = comp.frame(ms(16));
    assert!(!plan.damage.rects().is_empty(), "an opacity change is damage");
    drop(comp);
}

#[test]
fn layer_tree_visits_parents_before_children_back_to_front() {
    let leaf = |id| Layer::new(LayerId(id), Rect::new(0.0, 0.0, 10.0, 10.0), DisplayList::new());
    let a = leaf(1).with_child(leaf(2).with_child(leaf(3))).with_child(leaf(4));
    let t = LayerTree::new(vec![a, leaf(5).with_child(leaf(6))]);
    let mut order = Vec::new();
    t.for_each(|l| order.push(l.id.0));
    assert_eq!(order, [1, 2, 3, 4, 5, 6]);
    assert_eq!(t.find(LayerId(4)).map(|l| l.id), Some(LayerId(4)));
    assert!(t.find(LayerId(7)).is_none());
    // A layer still shared by another tree outlives this one's drop.
    let shared = t.roots.first().cloned();
    drop(t);
    assert_eq!(shared.map(|s| s.children.len()), Some(2));
}

#[test]
fn sticky_offsets_follow_css() {
    let st = |top, bottom| Sticky {
        scroller: None,
        viewport: Size::new(200.0, 300.0),
        rect: Rect::new(0.0, 400.0, 50.0, 430.0),
        within: Rect::new(0.0, 380.0, 200.0, 1000.0),
        top,
        right: None,
        bottom,
        left: None,
    };
    let top = st(Some(10.0), None);
    assert_eq!(top.offset(Vec2::new(0.0, 0.0)), Vec2::ZERO, "not reached yet: in the flow");
    assert_eq!(top.offset(Vec2::new(0.0, 500.0)), Vec2::new(0.0, 110.0), "held 10 below the top");
    assert_eq!(top.offset(Vec2::new(0.0, 990.0)), Vec2::new(0.0, 570.0), "leaves with its parent");
    assert_eq!(top.offset(Vec2::new(500.0, 500.0)).x, 0.0, "only axes with insets stick");
    let bottom = st(None, Some(0.0));
    // Viewport 0..300: the box (400..430) is 130 below the bottom edge, pulled up, but not
    // above its parent's top (380): 20 at most.
    assert_eq!(bottom.offset(Vec2::ZERO), Vec2::new(0.0, -20.0));
    assert_eq!(bottom.offset(Vec2::new(0.0, 200.0)), Vec2::ZERO, "in view: where it was");
    // Both: the top wins.
    assert_eq!(st(Some(0.0), Some(0.0)).offset(Vec2::new(0.0, 500.0)), Vec2::new(0.0, 100.0));
}

#[test]
fn sticky_layers_move_with_scrolling_without_a_commit() {
    let mut header = Layer::new(LayerId(5), Rect::new(0.0, 400.0, 200.0, 430.0), solid(200.0, 30.0));
    header.sticky = Some(Sticky {
        scroller: Some(LayerId(1)),
        viewport: Size::new(200.0, 300.0),
        rect: Rect::new(0.0, 400.0, 200.0, 430.0),
        within: Rect::new(0.0, 400.0, 200.0, 1000.0),
        top: Some(0.0),
        right: None,
        bottom: None,
        left: None,
    });
    let content =
        Layer::new(LayerId(100), Rect::new(0.0, 0.0, 200.0, 3000.0), solid(200.0, 3000.0)).with_child(header);
    let viewport = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 200.0, 300.0), DisplayList::new())
        .scrolling(Size::new(200.0, 3000.0))
        .with_child(content);
    let mut c = Compositor::new(200, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![viewport]));
    let header_y = |p: &FramePlan| {
        p.ops.iter().find_map(|o| match o {
            CompositeOp::Tile { layer: LayerId(5), transform, .. } => Some(transform.0[5]),
            _ => None,
        })
    };
    assert_eq!(header_y(&c.frame(ms(0))), None, "below the viewport: not drawn");
    for (scroll, y) in [(300.0, 100.0), (500.0, 0.0), (800.0, 0.0), (990.0, -20.0)] {
        c.set_scroll_offset(LayerId(1), Vec2::new(0.0, scroll));
        let p = c.frame(ms(16));
        assert_eq!(header_y(&p), Some(y), "at scroll {scroll}");
    }
}

/// A 400-wide shelf over 2000 of content that snaps every 400 (mandatory).
fn shelf() -> LayerTree {
    let content = Layer::new(LayerId(2), Rect::new(0.0, 0.0, 2000.0, 300.0), solid(2000.0, 300.0));
    let mut scroller = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 400.0, 300.0), DisplayList::new())
        .scrolling(Size::new(2000.0, 300.0))
        .with_child(content);
    let points = (0..5).map(|i| SnapPoint { offset: i as f32 * 400.0, key: i, always: false }).collect();
    scroller.scroll_snap = Some(ScrollSnap { x: points, mandatory: true, ..ScrollSnap::default() });
    LayerTree::new(vec![scroller])
}

#[test]
fn the_compositor_thread_snaps_wheel_and_programmatic_scrolls() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let thread =
        match CompositorThread::spawn(Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED), Recorder(tx)) {
            Ok(t) => t,
            Err(e) => unreachable!("{e}"),
        };
    thread.commit(shelf());
    thread.vsync(ms(0));
    let _ = thread.wait_report(Duration::from_secs(5));
    // A wheel of 250 settles on the next card start once the wheel has been still.
    thread.scroll_at(Point::new(100.0, 100.0), Vec2::new(250.0, 0.0));
    for i in 1..=60u64 {
        thread.vsync(ms(i * 16));
        let _ = thread.wait_report(Duration::from_secs(5));
    }
    thread.scroll_to(LayerId(1), Vec2::new(700.0, 0.0));
    let Some(mut comp) = thread.stop() else { unreachable!("the compositor comes back") };
    assert_eq!(comp.scroll_offset(LayerId(1)), Some(Vec2::new(800.0, 0.0)), "scroll_to snapped");
    assert!(comp.set_scroll_offset(LayerId(1), Vec2::ZERO));
    let thread = match CompositorThread::spawn(comp, Recorder(std::sync::mpsc::channel().0)) {
        Ok(t) => t,
        Err(e) => unreachable!("{e}"),
    };
    thread.scroll_at(Point::new(100.0, 100.0), Vec2::new(250.0, 0.0));
    for i in 61..=120u64 {
        thread.vsync(ms(i * 16));
        let _ = thread.wait_report(Duration::from_secs(5));
    }
    let comp = thread.stop();
    assert_eq!(
        comp.and_then(|c| c.scroll_offset(LayerId(1))),
        Some(Vec2::new(400.0, 0.0)),
        "the wheel snapped"
    );
}

fn barred(visibility: remedy_ui_core::ScrollbarVisibility) -> LayerTree {
    let content = Layer::new(LayerId(2), Rect::new(0.0, 0.0, 400.0, 1200.0), solid(400.0, 1200.0));
    let bars = Scrollbars { width: 8.0, thumb: Color::WHITE, track: Color::TRANSPARENT, visibility };
    let scroller = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 400.0, 300.0), DisplayList::new())
        .scrolling(Size::new(400.0, 1200.0))
        .with_scrollbars(bars)
        .with_child(content);
    LayerTree::new(vec![scroller])
}

/// The scroll bar fills in a plan: (rect in local space, color alpha).
fn bar_fills(plan: &FramePlan) -> Vec<(Rect, f32)> {
    plan.ops
        .iter()
        .filter_map(|o| match o {
            CompositeOp::Fill { rect, color, .. } => Some((*rect, color.a)),
            _ => None,
        })
        .collect()
}

#[test]
fn overlay_scroll_bars_show_while_scrolling_then_fade() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(barred(remedy_ui_core::ScrollbarVisibility::Auto));
    assert!(bar_fills(&c.frame(ms(0))).is_empty(), "nothing at rest, as overlay bars");
    c.scroll_by(LayerId(1), Vec2::new(0.0, 450.0));
    let p = c.frame(ms(16));
    let fills = bar_fills(&p);
    let [(thumb, alpha)] = fills[..] else { unreachable!("one thumb, no track: {fills:?}") };
    assert_eq!(alpha, 1.0);
    // A quarter of the 300 px track, halfway down its travel, inset 2 px in an 8 px bar.
    assert_eq!((thumb.min.x, thumb.max.x), (394.0, 398.0));
    assert_eq!((thumb.min.y, thumb.max.y), (114.5, 185.5));
    assert!(p.animating, "frames keep coming to fade it");
    assert!(p.damage.rects().iter().any(|r| r.max.x >= 398.0), "the bar is damage");
    let p = c.frame(ms(16) + Scrollbars::LINGER + Scrollbars::FADE / 2);
    let fading = bar_fills(&p);
    assert!(matches!(fading[..], [(_, a)] if a > 0.0 && a < 1.0), "half faded: {fading:?}");
    let p = c.frame(ms(16) + Scrollbars::LINGER + Scrollbars::FADE + ms(16));
    assert!(bar_fills(&p).is_empty(), "gone");
    assert!(!p.damage.is_empty(), "where it was is drawn again");
    let p = c.frame(ms(2000));
    assert!(!p.animating && p.damage.is_empty(), "then idle");
}

#[test]
fn scroll_bars_shown_always_stay_and_hidden_ones_never_draw() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(barred(remedy_ui_core::ScrollbarVisibility::Always));
    let p = c.frame(ms(0));
    assert_eq!(bar_fills(&p).len(), 1);
    assert!(!c.frame(ms(5000)).animating, "a resting bar needs no frames");
    assert_eq!(bar_fills(&c.frame(ms(6000))).len(), 1);
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(barred(remedy_ui_core::ScrollbarVisibility::Never));
    c.scroll_by(LayerId(1), Vec2::new(0.0, 100.0));
    assert!(bar_fills(&c.frame(ms(16))).is_empty());
}

#[test]
fn a_small_change_in_a_big_layer_rasters_only_the_tiles_it_touches() {
    // A window-filling page with a spinner in one corner: the spinner turning must not
    // re-raster the page around it.
    let spinner = |turn: f32| {
        let mut l = DisplayList::new();
        l.fill_rect(Rect::new(0.0, 0.0, 1600.0, 1000.0), Brush::Solid(Color::BLACK));
        l.push_clip(Rect::new(0.0, 0.0, 1600.0, 1000.0), CornerRadii::ZERO);
        l.push(remedy_ui_engine::paint::Item::PushTransform(remedy_ui_engine::paint::Affine::translate(
            Vec2::new(20.0, 20.0),
        )));
        l.fill_rect(Rect::new(0.0, 0.0, 10.0 + turn, 10.0), Brush::Solid(Color::WHITE));
        l.push(remedy_ui_engine::paint::Item::PopTransform);
        l.fill_rect(Rect::new(900.0, 600.0, 1000.0, 700.0), Brush::Solid(Color::WHITE));
        l.pop_clip();
        l
    };
    let mut c = Compositor::new(1600, 1000, 1.0, ScrollPhysics::CLAMPED);
    let mut layer = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 1600.0, 1000.0), spinner(0.0));
    c.commit(LayerTree::new(vec![layer.clone()]));
    let first = c.frame(ms(0));
    assert!(first.raster.len() > 4, "the page spans many tiles");
    layer.content = Arc::new(spinner(5.0));
    layer.content_version = 1;
    c.commit(LayerTree::new(vec![layer.clone()]));
    let p = c.frame(ms(16));
    assert_eq!(p.raster.len(), 1, "only the corner tile re-rasters");
    assert_eq!(p.damage.rects(), &[Rect::new(20.0, 20.0, 35.0, 30.0)], "the spinner's box, old and new");
    // Every tile still shows, at the new version.
    assert_eq!(tiles(&p).len(), tiles(&first).len());
    // The same list at a new version still re-rasters everything.
    layer.content_version = 2;
    c.commit(LayerTree::new(vec![layer]));
    assert_eq!(c.frame(ms(32)).raster.len(), first.raster.len());
}

#[test]
fn a_scroll_origin_or_damage_that_is_not_a_number_is_left_out() {
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    let content = Layer::new(LayerId(2), Rect::new(0.0, 0.0, 400.0, 900.0), solid(400.0, 900.0));
    let mut scroller = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 400.0, 300.0), DisplayList::new())
        .scrolling(Size::new(400.0, 900.0))
        .with_child(content);
    scroller.scroll_origin = Vec2::new(0.0, f32::NAN);
    c.commit(LayerTree::new(vec![scroller]));
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::ZERO));
    assert!(c.scroll_by(LayerId(1), Vec2::new(0.0, 100.0)));
    assert_eq!(c.scroll_offset(LayerId(1)), Some(Vec2::new(0.0, 100.0)));

    let mut d = Damage::new();
    d.add(Rect::new(0.0, f32::NAN, 10.0, 10.0));
    d.add(Rect::new(0.0, 0.0, f32::NAN, 10.0));
    assert!(d.is_empty());
}

#[test]
fn a_layer_that_is_one_gpu_texture_composites_it_without_tiles() {
    use remedy_ui_engine::paint::{Blend, ExternalTexture, Item};
    // An effect's low-resolution picture, stretched over a window-sized layer, added on.
    let layer = |frame, version| {
        let mut l = DisplayList::new();
        l.push(Item::PushLayer { opacity: 1.0, blend: Blend::Plus });
        let texture = ExternalTexture { id: 7, frame, width: 112, height: 70 };
        l.push(Item::Texture { texture, rect: Rect::new(0.0, 0.0, 400.0, 300.0), radii: CornerRadii::ZERO });
        l.push(Item::PopLayer);
        let mut layer = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 400.0, 300.0), l);
        layer.content_version = version;
        layer
    };
    let ui = Layer::new(LayerId(2), Rect::new(10.0, 10.0, 60.0, 60.0), solid(50.0, 50.0));
    let mut c = Compositor::new(400, 300, 1.0, ScrollPhysics::CLAMPED);
    c.commit(LayerTree::new(vec![layer(1, 0), ui.clone()]));
    let p = c.frame(ms(0));
    assert!(p.raster.iter().all(|r| r.layer != LayerId(1)), "the texture's layer rasters nothing");
    let drawn = p.ops.iter().find_map(|op| match op {
        CompositeOp::Texture { texture, rect, blend, .. } => Some((texture.frame, *rect, *blend)),
        _ => None,
    });
    assert_eq!(drawn, Some((1, Rect::new(0.0, 0.0, 400.0, 300.0), Blend::Plus)));
    // A new picture: damage where it shows, still nothing to raster.
    c.commit(LayerTree::new(vec![layer(2, 1), ui.clone()]));
    let p = c.frame(ms(16));
    assert!(p.raster.is_empty(), "a new effect frame rasters nothing");
    assert_eq!(p.damage.rects(), &[Rect::new(0.0, 0.0, 400.0, 300.0)]);
    // Anything else in the layer: tiled as before.
    let mut mixed = layer(3, 2);
    let mut content = (*mixed.content).clone();
    content.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Brush::Solid(Color::WHITE));
    mixed.content = Arc::new(content);
    c.commit(LayerTree::new(vec![mixed, ui]));
    let p = c.frame(ms(32));
    assert!(p.raster.iter().any(|r| r.layer == LayerId(1)), "a texture with more content is tiled");
    assert!(!p.ops.iter().any(|op| matches!(op, CompositeOp::Texture { .. })));
}
