//! Projected (perspective, 3D-turned) layers: the GPU's warp draws the CPU's pixels, the
//! picture is kept while only the projection moves, and the flat case stays pixel-exact.

use std::sync::Arc;
use std::time::Duration;

use remedy_ui_core::input::ScrollPhysics;
use remedy_ui_core::{Color, CornerRadii, Rect, Size};
use remedy_ui_engine::compositor::{Compositor, FramePlan, Layer, LayerId, LayerTree, Projection};
use remedy_ui_engine::paint::{Backface, Brush, DisplayList, Perspective, Transform3d};
use remedy_ui_engine::render_cpu::{CpuCompositor, Frame};
use remedy_ui_engine::render_gpu::*;

/// The device to test: the default ladder, or only OpenGL / GLES (what WebGL2 runs) with
/// `REMEDY_PROJECTION_RUNG=gl`.
fn gpu() -> GpuCompositor {
    let mut ladder = LadderOptions::default();
    if std::env::var("REMEDY_PROJECTION_RUNG").is_ok_and(|r| r == "gl") {
        ladder = ladder.rungs(vec![Rung::Gl]);
    }
    match GpuContext::new(&ladder) {
        Ok(ctx) => GpuCompositor::new(GpuRenderer::new(ctx, None), LadderOptions::default()),
        Err(e) => unreachable!("every machine has at least the software rung: {e}"),
    }
}

/// Pixels differing by more than `tol` on any channel, and the largest difference.
fn differing(a: &Frame, b: &Frame, tol: u8) -> (usize, u8) {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let mut worst = 0u8;
    let n = a
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.pixels.as_chunks::<4>().0)
        .filter(|(x, y)| {
            let d = x.iter().zip(y.iter()).map(|(p, q)| p.abs_diff(*q)).max().unwrap_or(0);
            worst = worst.max(d);
            d > tol
        })
        .count();
    (n, worst)
}

/// A card: a rounded panel with fine stripes and a checkerboard (what aliases when sampled
/// badly) and a solid header.
fn card(w: f32, h: f32) -> DisplayList {
    let mut l = DisplayList::new();
    l.fill_rounded(
        Rect::new(0.0, 0.0, w, h),
        CornerRadii::all(12.0),
        Brush::Solid(Color::rgb8(240, 236, 220)),
    );
    l.fill_rect(Rect::new(0.0, 0.0, w, 28.0), Brush::Solid(Color::rgb8(40, 110, 70)));
    let mut x = 8.0;
    while x < w - 8.0 {
        l.fill_rect(Rect::new(x, 36.0, x + 1.0, h * 0.5), Brush::Solid(Color::rgb8(20, 20, 30)));
        x += 3.0;
    }
    let s = 6.0;
    let mut y = h * 0.55;
    let mut row = 0;
    while y + s < h - 8.0 {
        let mut x = 8.0 + if row % 2 == 0 { 0.0 } else { s };
        while x + s < w - 8.0 {
            l.fill_rect(Rect::new(x, y, x + s, y + s), Brush::Solid(Color::rgb8(180, 40, 60)));
            x += 2.0 * s;
        }
        y += s;
        row += 1;
    }
    l
}

fn tree(cards: &[(Transform3d, Rect)], scale: f32) -> LayerTree {
    let _ = scale;
    let mut root = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 2000.0, 2000.0), DisplayList::new());
    for (i, (t, at)) in cards.iter().enumerate() {
        let size = Size::new(at.width(), at.height());
        let mut layer = Layer::new(LayerId(10 + i as u64), *at, card(size.width, size.height));
        let hidden = t.backface == Backface::Hidden;
        layer.projection = Some(Projection::new(t.to_projective(size)).backface_hidden(hidden));
        root.children.push(Arc::new(layer));
    }
    LayerTree::new(vec![root])
}

fn plan(comp: &mut Compositor, cards: &[(Transform3d, Rect)], scale: f32) -> FramePlan {
    comp.commit(tree(cards, scale));
    comp.frame(Duration::ZERO)
}

fn both(cards: &[(Transform3d, Rect)], (w, h): (u32, u32), scale: f32) -> (Frame, Frame) {
    let mut comp = Compositor::new(w, h, scale, ScrollPhysics::CLAMPED);
    let p = plan(&mut comp, cards, scale);
    let cpu = CpuCompositor::new().present(&p, w, h, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"));
    let gpu = gpu().present_to_frame(&p, w, h, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"));
    (cpu, gpu)
}

/// With `REMEDY_PROJECTION_DUMP` set to a directory, both frames are written there as PNGs.
fn dump(name: &str, which: &str, f: &Frame) {
    let Some(dir) = std::env::var_os("REMEDY_PROJECTION_DUMP") else { return };
    let path = std::path::Path::new(&dir).join(format!("{}-{which}.png", name.replace(' ', "_")));
    let Ok(file) = std::fs::File::create(&path) else { return };
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), f.width, f.height);
    enc.set_color(png::ColorType::Rgba);
    let written = enc.write_header().and_then(|mut wr| wr.write_image_data(&f.pixels));
    assert!(written.is_ok(), "{written:?}");
}

fn assert_match(name: &str, cpu: &Frame, gpu: &Frame) {
    dump(name, "cpu", cpu);
    dump(name, "gpu", gpu);
    if std::env::var_os("REMEDY_PROJECTION_DUMP").is_some() {
        println!("{name}: {:?} over 8, {:?} over 0", differing(cpu, gpu, 8), differing(cpu, gpu, 0));
    }
    let (n, worst) = differing(cpu, gpu, 8);
    let total = (cpu.width * cpu.height) as usize;
    assert!(n * 1000 <= total, "{name}: {n} of {total} pixels differ by more than 8 (worst {worst})");
    assert!(worst <= 48, "{name}: worst difference {worst}");
}

fn card_at(t: Transform3d) -> (Transform3d, Rect) {
    (t, Rect::new(40.0, 30.0, 200.0, 250.0))
}

#[test]
fn gpu_matches_cpu_turning_a_card() {
    for deg in [0.0f32, 15.0, 35.0, 60.0, 80.0, 89.5, 120.0, 180.0] {
        let t = Transform3d::new().rotate_y(deg);
        let (cpu, gpu) = both(&[card_at(t)], (240, 280), 1.0);
        assert_match(&format!("rotate_y {deg}"), &cpu, &gpu);
    }
}

#[test]
fn gpu_matches_cpu_tipped_far_back() {
    // The plane runs off towards the horizon: the anisotropic, mipmapped path.
    for deg in [50.0f32, 70.0, 82.0] {
        let t = Transform3d::new().rotate_x(deg).perspective(Perspective::Distance(300.0));
        let (cpu, gpu) = both(&[card_at(t)], (240, 280), 1.0);
        assert_match(&format!("rotate_x {deg}"), &cpu, &gpu);
    }
}

#[test]
fn gpu_matches_cpu_at_two_x_and_with_many_cards() {
    let mut cards = Vec::new();
    for i in 0..12 {
        let x = 10.0 + (i % 4) as f32 * 70.0;
        let y = 10.0 + (i / 4) as f32 * 90.0;
        let t = Transform3d::new().rotate_x(i as f32 * 7.0 - 30.0).rotate_y(25.0 - i as f32 * 5.0);
        cards.push((t, Rect::new(x, y, x + 60.0, y + 80.0)));
    }
    let (cpu, gpu) = both(&cards, (600, 600), 2.0);
    assert_match("grid at 2x", &cpu, &gpu);
}

#[test]
fn hidden_backface_draws_nothing_and_visible_draws_mirrored() {
    let hidden = Transform3d::new().rotate_y(150.0).backface(Backface::Hidden);
    let (cpu, gpu) = both(&[card_at(hidden)], (240, 280), 1.0);
    assert!(cpu.pixels.iter().all(|&b| b == 255), "a card turned away with a hidden back draws nothing");
    assert_match("hidden", &cpu, &gpu);
    let shown = Transform3d::new().rotate_y(150.0);
    let (cpu, _) = both(&[card_at(shown)], (240, 280), 1.0);
    assert!(cpu.pixels.iter().any(|&b| b != 255), "a card turned away with a visible back draws its back");
}

#[test]
fn flat_projection_is_pixel_exact() {
    // No turn: the projection is the identity, folded into the layer's transform.
    let plain = {
        let mut comp = Compositor::new(240, 280, 1.0, ScrollPhysics::CLAMPED);
        let size = Size::new(160.0, 220.0);
        let root = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 2000.0, 2000.0), DisplayList::new());
        let mut root = root;
        root.children.push(Arc::new(Layer::new(
            LayerId(10),
            Rect::new(40.0, 30.0, 200.0, 250.0),
            card(size.width, size.height),
        )));
        comp.commit(LayerTree::new(vec![root]));
        let p = comp.frame(Duration::ZERO);
        CpuCompositor::new().present(&p, 240, 280, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"))
    };
    let (cpu, gpu) = both(&[card_at(Transform3d::new())], (240, 280), 1.0);
    assert_eq!(differing(&plain, &cpu, 0).0, 0);
    assert_eq!(differing(&plain, &gpu, 2).0, 0);
}

#[test]
fn turning_reuses_the_picture() {
    let (w, h) = (240, 280);
    let mut comp = Compositor::new(w, h, 1.0, ScrollPhysics::CLAMPED);
    let mut cpu = CpuCompositor::new();
    let p = plan(&mut comp, &[card_at(Transform3d::new().rotate_y(20.0))], 1.0);
    cpu.present(&p, w, h, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(cpu.projection_stats(), (1, 0));
    let p = plan(&mut comp, &[card_at(Transform3d::new().rotate_y(28.0))], 1.0);
    assert!(p.raster.is_empty(), "turning rasters nothing");
    cpu.present(&p, w, h, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(cpu.projection_stats(), (0, 1), "the turned card's picture is reused");
}

#[test]
fn broken_transforms_never_panic() {
    let bad = [
        Transform3d::new().rotate_y(f32::NAN),
        Transform3d::new().rotate_x(f32::INFINITY),
        Transform3d::new().rotate_y(90.0),
        Transform3d::new().perspective(Perspective::Distance(0.0)),
        Transform3d::new().perspective(Perspective::Distance(-5.0)).rotate_x(45.0),
        Transform3d::new().scale_xy(0.0, 0.0).rotate_y(10.0),
        Transform3d::new().depth(1.0e9),
        Transform3d::new().depth(-1.0e9).rotate_y(30.0),
        Transform3d::new().rotate_x(89.99).perspective(Perspective::Distance(1.0)),
    ];
    for t in bad {
        let _ = both(&[card_at(t)], (120, 140), 1.0);
    }
}

#[test]
fn gpu_matches_cpu_with_a_turned_card_inside_a_turned_card() {
    let (w, h) = (320u32, 320u32);
    let mut outer = Layer::new(LayerId(10), Rect::new(30.0, 30.0, 290.0, 290.0), card(260.0, 260.0));
    let size = Size::new(260.0, 260.0);
    outer.projection = Some(Projection::new(Transform3d::new().rotate_x(25.0).to_projective(size)));
    let mut inner = Layer::new(LayerId(11), Rect::new(60.0, 60.0, 200.0, 200.0), card(140.0, 140.0));
    inner.projection =
        Some(Projection::new(Transform3d::new().rotate_y(-40.0).to_projective(Size::new(140.0, 140.0))));
    outer.children.push(Arc::new(inner));
    let mut root = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 2000.0, 2000.0), DisplayList::new());
    root.children.push(Arc::new(outer));
    let mut comp = Compositor::new(w, h, 1.0, ScrollPhysics::CLAMPED);
    comp.commit(LayerTree::new(vec![root]));
    let p = comp.frame(Duration::ZERO);
    let cpu = CpuCompositor::new().present(&p, w, h, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"));
    let gpu = gpu().present_to_frame(&p, w, h, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"));
    assert_match("nested", &cpu, &gpu);
}

#[test]
fn fuzz_projections_never_panic() {
    let mut seed = 0x1234_5678_9ABC_DEF0u64;
    let mut next = move || {
        seed ^= seed >> 12;
        seed ^= seed << 25;
        seed ^= seed >> 27;
        seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
    };
    let mut cpu = CpuCompositor::new();
    let mut comp = Compositor::new(64, 64, 1.0, ScrollPhysics::CLAMPED);
    for _ in 0..300 {
        let mut wild = || match next() % 9 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => -1.0e30,
            3 => 0.0,
            4 => 1.0e-30,
            _ => ((next() >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 4.0,
        };
        let m = remedy_ui_core::Projective(std::array::from_fn(|_| wild()));
        let mut layer = Layer::new(LayerId(10), Rect::new(4.0, 4.0, 60.0, 60.0), card(56.0, 56.0));
        layer.projection = Some(Projection::new(m));
        let mut root = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 64.0, 64.0), DisplayList::new());
        root.children.push(Arc::new(layer));
        comp.commit(LayerTree::new(vec![root]));
        let p = comp.frame(Duration::ZERO);
        let _ = cpu.present(&p, 64, 64, Color::WHITE);
    }
}

/// Frame times: a card flipping, and a hundred tilted cards, on both renderers.
#[test]
#[ignore = "benchmark: cargo test --release --test projection -- --ignored --nocapture"]
fn bench_projection() {
    let (w, h) = (1280u32, 800u32);
    let flip =
        |i: usize| vec![(Transform3d::new().rotate_y(i as f32 * 3.0), Rect::new(440.0, 150.0, 840.0, 650.0))];
    let grid = |i: usize| {
        (0..100)
            .map(|k| {
                let x = 10.0 + (k % 10) as f32 * 126.0;
                let y = 10.0 + (k / 10) as f32 * 78.0;
                let a = (i as f32 * 0.1 + k as f32).sin() * 20.0;
                (Transform3d::new().rotate_x(a).rotate_y(-a), Rect::new(x, y, x + 116.0, y + 70.0))
            })
            .collect::<Vec<_>>()
    };
    let flat = |_: usize| {
        (0..100)
            .map(|k| {
                let x = 10.0 + (k % 10) as f32 * 126.0;
                let y = 10.0 + (k / 10) as f32 * 78.0;
                (Transform3d::new(), Rect::new(x, y, x + 116.0, y + 70.0))
            })
            .collect::<Vec<_>>()
    };
    type Scene = Box<dyn Fn(usize) -> Vec<(Transform3d, Rect)>>;
    let scenes: [(&str, Scene); 3] = [
        ("card flip", Box::new(flip)),
        ("100 tilted cards", Box::new(grid)),
        ("100 flat cards", Box::new(flat)),
    ];
    for (name, scene) in scenes {
        let frames = 60;
        let mut comp = Compositor::new(w, h, 1.0, ScrollPhysics::CLAMPED);
        let mut cpu = CpuCompositor::new();
        let mut g = gpu();
        let plans: Vec<_> = (0..frames + 2).map(|i| plan(&mut comp, &scene(i), 1.0)).collect();
        // The first frame rasters; the rest only move projections.
        let time = |f: &mut dyn FnMut(&FramePlan)| {
            if let Some(p) = plans.first() {
                f(p);
            }
            let start = std::time::Instant::now();
            for p in plans.iter().skip(1) {
                f(p);
            }
            start.elapsed().as_secs_f64() * 1000.0 / (plans.len() - 1) as f64
        };
        let c = time(&mut |p| {
            cpu.present_frame(p, w, h, Color::WHITE).map(drop).unwrap_or_else(|e| unreachable!("{e}"));
        });

        let gt = time(&mut |p| {
            g.present_to_frame(p, w, h, Color::WHITE).map(drop).unwrap_or_else(|e| unreachable!("{e}"));
        });
        println!("{name}: cpu {c:.2} ms/frame, gpu {gt:.2} ms/frame (incl. read back) at {w}x{h}");
    }
}

/// A turned card with a pane of frosted glass over its stripes, or the same pane without its
/// frost.
fn glass_card(t: Transform3d, frosted: bool) -> LayerTree {
    let at = Rect::new(40.0, 30.0, 200.0, 250.0);
    let size = Size::new(at.width(), at.height());
    let mut pane = DisplayList::new();
    pane.fill_rounded(
        Rect::new(0.0, 0.0, 120.0, 60.0),
        CornerRadii::all(10.0),
        Brush::Solid(Color::rgba8(255, 255, 255, 60)),
    );
    let mut pane = Layer::new(LayerId(3), Rect::new(20.0, 40.0, 140.0, 100.0), pane);
    if frosted {
        pane = pane.with_backdrop(6.0, CornerRadii::all(10.0));
    }
    let mut card = Layer::new(LayerId(2), at, card(size.width, size.height));
    card.projection = Some(Projection::new(t.to_projective(size)));
    card.children.push(Arc::new(pane));
    let mut root = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 2000.0, 2000.0), DisplayList::new());
    root.children.push(Arc::new(card));
    LayerTree::new(vec![root])
}

fn present_tree(t: LayerTree, (w, h): (u32, u32)) -> (Frame, Frame) {
    let mut comp = Compositor::new(w, h, 1.0, ScrollPhysics::CLAMPED);
    comp.commit(t);
    let p = comp.frame(Duration::ZERO);
    let cpu = CpuCompositor::new().present(&p, w, h, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"));
    let gpu = gpu().present_to_frame(&p, w, h, Color::WHITE).unwrap_or_else(|e| unreachable!("{e}"));
    (cpu, gpu)
}

#[test]
fn glass_inside_a_turned_element_frosts_what_the_element_drew_on_both_renderers() {
    for deg in [0.0f32, 30.0, 60.0] {
        let t = Transform3d::new().rotate_y(deg).perspective(Perspective::Distance(500.0));
        let (cpu, gpu) = present_tree(glass_card(t, true), (240, 280));
        assert_match(&format!("glass rotate_y {deg}"), &cpu, &gpu);
        // The frost is drawn: the stripes under the pane are blurred, not shown sharp.
        let (plain, _) = present_tree(glass_card(t, false), (240, 280));
        let (changed, _) = differing(&cpu, &plain, 24);
        assert!(changed > 400, "glass rotate_y {deg}: only {changed} pixels frosted");
    }
}
