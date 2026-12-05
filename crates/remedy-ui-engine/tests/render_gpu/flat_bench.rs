//! The non-3D path, timed the same way on any revision (it uses no 3D API), to check that
//! perspective support costs flat layers nothing.

use std::sync::Arc;
use std::time::Duration;

use remedy_ui_core::input::ScrollPhysics;
use remedy_ui_core::{Color, CornerRadii, Rect, Vec2};
use remedy_ui_engine::compositor::{Compositor, FramePlan, Layer, LayerId, LayerTree};
use remedy_ui_engine::paint::{Affine, Brush, DisplayList};
use remedy_ui_engine::render_cpu::CpuCompositor;
use remedy_ui_engine::render_gpu::*;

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
    l
}

fn plans(moving: bool) -> Vec<FramePlan> {
    let mut comp = Compositor::new(1280, 800, 1.0, ScrollPhysics::CLAMPED);
    (0..62_u64)
        .map(|i| {
            let mut root = Layer::new(LayerId(1), Rect::new(0.0, 0.0, 2000.0, 2000.0), DisplayList::new());
            for k in 0..100_u64 {
                let x = 10.0 + (k % 10) as f32 * 126.0;
                let y = 10.0 + (k / 10) as f32 * 78.0;
                let mut layer =
                    Layer::new(LayerId(10 + k), Rect::new(x, y, x + 116.0, y + 70.0), card(116.0, 70.0));
                if moving {
                    let a = (i as f32 * 0.1 + k as f32).sin();
                    layer.transform = Affine::translate(Vec2::new(a * 6.0, -a * 4.0));
                }
                root.children.push(Arc::new(layer));
            }
            comp.commit(LayerTree::new(vec![root]));
            comp.frame(Duration::from_millis(i * 16))
        })
        .collect()
}

fn time(plans: &[FramePlan], f: &mut dyn FnMut(&FramePlan)) -> f64 {
    if let Some(p) = plans.first() {
        f(p);
    }
    let start = std::time::Instant::now();
    for p in plans.iter().skip(1) {
        f(p);
    }
    start.elapsed().as_secs_f64() * 1000.0 / (plans.len().max(2) - 1) as f64
}

#[test]
#[ignore = "a benchmark: cargo test --release --features render-gpu --test flat_bench -- --ignored --nocapture"]
fn bench_flat() {
    let (w, h) = (1280, 800);
    for (name, moving) in [("100 flat cards, still", false), ("100 flat cards, moving in 2D", true)] {
        let plans = plans(moving);
        let mut cpu = CpuCompositor::new();
        let mut g = match GpuContext::new(&LadderOptions::default()) {
            Ok(ctx) => GpuCompositor::new(GpuRenderer::new(ctx, None), LadderOptions::default()),
            Err(e) => unreachable!("every machine has at least the software rung: {e}"),
        };
        let c = time(&plans, &mut |p| {
            cpu.present_frame(p, w, h, Color::WHITE).map(drop).unwrap_or_else(|e| unreachable!("{e}"));
        });
        let gt = time(&plans, &mut |p| {
            g.present_to_frame(p, w, h, Color::WHITE).map(drop).unwrap_or_else(|e| unreachable!("{e}"));
        });
        println!("{name}: cpu {c:.2} ms/frame, gpu {gt:.2} ms/frame (incl. read back) at {w}x{h}");
    }
}
