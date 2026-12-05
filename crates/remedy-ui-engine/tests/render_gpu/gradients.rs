//! Gradients on the GPU match the CPU reference: linear at an angle, elliptical radial,
//! conic, and Portal's layered page background built from its CSS through the style crate
//! and the view's brushes, with pixel checks on the GPU's own picture.

use remedy_ui_core::style::Gradient;
use remedy_ui_core::{Color, Point, Rect, Size, Vec2};
use remedy_ui_engine::paint::{Brush, DisplayList, Stop};
use remedy_ui_engine::render_cpu::{CpuRenderer, Frame};
use remedy_ui_engine::render_gpu::*;

fn gpu() -> GpuRenderer {
    match GpuContext::new(&LadderOptions::default()) {
        Ok(ctx) => GpuRenderer::new(ctx, None),
        Err(e) => unreachable!("every machine has at least the software rung: {e}"),
    }
}

fn ramp() -> Vec<Stop> {
    vec![Stop { offset: 0.0, color: Color::BLACK }, Stop { offset: 1.0, color: Color::WHITE }]
}

/// The largest channel difference between the two pictures.
fn max_diff(a: &Frame, b: &Frame) -> u8 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    a.pixels.iter().zip(&b.pixels).map(|(p, q)| p.abs_diff(*q)).max().unwrap_or(0)
}

fn both(g: &mut GpuRenderer, list: &DisplayList, w: u32, h: u32, scale: f32) -> (Frame, Frame) {
    let cpu = CpuRenderer::new().render(list, w, h, scale, Color::WHITE);
    let gpu = g.render(list, w, h, scale, Color::WHITE);
    let (Ok(cpu), Ok(gpu)) = (cpu, gpu) else { unreachable!("both render") };
    (cpu, gpu)
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    f.pixel(x, y).unwrap_or_default()
}

#[test]
fn linear_elliptical_and_conic_gradients_match_the_cpu() {
    let mut g = gpu();
    let mut list = DisplayList::new();
    // A 45° linear, an ellipse four times wider than high, and a conic from straight up.
    list.fill_rect(
        Rect::new(0.0, 0.0, 100.0, 100.0),
        Brush::Linear { start: Point::new(0.0, 100.0), end: Point::new(100.0, 0.0), stops: ramp() },
    );
    list.fill_rect(
        Rect::new(100.0, 0.0, 300.0, 100.0),
        Brush::Elliptical { center: Point::new(200.0, 50.0), radii: Vec2::new(80.0, 20.0), stops: ramp() },
    );
    list.fill_rect(
        Rect::new(300.0, 0.0, 400.0, 100.0),
        Brush::Conic {
            center: Point::new(350.0, 50.0),
            start_angle: -std::f32::consts::FRAC_PI_2,
            stops: ramp(),
        },
    );
    for scale in [1.0f32, 2.0] {
        let (w, h) = ((400.0 * scale) as u32, (100.0 * scale) as u32);
        let (cpu, gpu_frame) = both(&mut g, &list, w, h, scale);
        let d = max_diff(&cpu, &gpu_frame);
        eprintln!("{} at {scale}x: max difference {d}", g.context().describe());
        assert!(d <= 3, "gradients differ by {d} at {scale}x on {}", g.context().describe());
        let at = |x: f32, y: f32| px(&gpu_frame, (x * scale) as u32, (y * scale) as u32)[0];
        // Linear: dark bottom left, light top right, mid grey on the diagonal.
        assert!(at(2.0, 97.0) < 15 && at(97.0, 2.0) > 240 && (110..150).contains(&at(50.0, 50.0)));
        // Elliptical: halfway along both axes is the same grey; outside is white.
        assert!(at(240.0, 50.0).abs_diff(at(200.0, 60.0)) <= 8, "{} {}", at(240.0, 50.0), at(200.0, 60.0));
        assert!(at(200.0, 75.0) > 250 && at(285.0, 50.0) > 250);
        // Conic: a quarter turn at the right, half at the bottom.
        assert!((50..80).contains(&at(390.0, 50.0)) && (115..140).contains(&at(350.0, 90.0)));
    }
}

#[test]
fn portals_layered_page_background_matches_the_cpu() {
    let theme = remedy_ui_widgets::themes::portal_theme("portal").unwrap_or_else(|| unreachable!());
    let (w, h) = (1280.0, 800.0);
    let mut list = DisplayList::new();
    let rect = Rect::new(0.0, 0.0, w, h);
    list.fill_rect(rect, Brush::Solid(theme.colors.bg));
    // CSS's first layer is on top: draw the last first.
    for layer in remedy_ui_widgets::themes::portal_page_layers().iter().rev() {
        list.fill_rect(rect, remedy_ui_engine::view::gradient_brush(layer, Size::new(w, h), &theme));
    }
    let gradient = Gradient::parse_layers(remedy_ui_widgets::themes::PORTAL_PAGE_CSS).unwrap_or_default();
    assert_eq!(gradient.len(), 2);
    let mut g = gpu();
    let (cpu, gpu_frame) = both(&mut g, &list, w as u32, h as u32, 1.0);
    let d = max_diff(&cpu, &gpu_frame);
    assert!(d <= 2, "Portal's page differs by {d} on {}", g.context().describe());
    // The gold glow at the top left, the plain background below it.
    let glow = px(&gpu_frame, 4, 4);
    let bg = theme.colors.bg.to_rgba8();
    assert!(glow[0] > bg[0] + 10 && glow[1] > bg[1] + 6, "gold at the top left: {glow:?}");
    assert!(px(&gpu_frame, 640, 700).iter().zip(bg).all(|(a, b)| a.abs_diff(b) <= 1), "the background below");
}

#[test]
fn css_corner_directions_and_stops_past_the_ends_draw_as_browsers_do() {
    let mut g = gpu();
    let theme = remedy_ui_core::style::Theme::dark_forest();
    let size = Size::new(200.0, 100.0);
    let brush = |css: &str| {
        let gradient = Gradient::parse(css).unwrap_or_else(|e| unreachable!("{css}: {e:?}"));
        remedy_ui_engine::view::gradient_brush(&gradient, size, &theme)
    };
    let mut list = DisplayList::new();
    // `to top right` on a wide box: black at the bottom-left corner, white at the top-right,
    // and the other two corners on the middle grey (CSS's "magic corners").
    list.fill_rect(Rect::new(0.0, 0.0, 200.0, 100.0), brush("linear-gradient(to top right, #000, #fff)"));
    // Black at -100% to white at 200%: the box shows the middle third of the ramp.
    list.push(remedy_ui_engine::paint::Item::PushTransform(remedy_ui_engine::paint::Affine::translate(
        Vec2::new(0.0, 100.0),
    )));
    list.fill_rect(
        Rect::new(0.0, 0.0, 200.0, 100.0),
        brush("linear-gradient(to right, #000 -100%, #fff 200%)"),
    );
    list.push(remedy_ui_engine::paint::Item::PopTransform);
    let (cpu, gpu_frame) = both(&mut g, &list, 200, 200, 1.0);
    let d = max_diff(&cpu, &gpu_frame);
    assert!(d <= 3, "differ by {d} on {}", g.context().describe());
    for f in [&cpu, &gpu_frame] {
        let at = |x: u32, y: u32| px(f, x, y)[0];
        let (tl, br, bl, tr) = (at(0, 0), at(199, 99), at(0, 99), at(199, 0));
        eprintln!("corners: top-left {tl}, bottom-right {br}, bottom-left {bl}, top-right {tr}");
        assert!(bl < 8 && tr > 247, "ends at the corners: {bl} {tr}");
        assert!(tl.abs_diff(br) <= 3 && (118..138).contains(&tl), "magic corners mid grey: {tl} {br}");
        let (left, right) = (at(0, 150), at(199, 150));
        eprintln!("past the ends: left {left}, right {right}");
        assert!(
            left.abs_diff(85) <= 3 && right.abs_diff(170) <= 3,
            "the ramp's middle third: {left} {right}"
        );
    }
}

#[test]
fn repeating_gradients_and_pixel_stops_draw_as_browsers_do() {
    let mut g = gpu();
    let theme = remedy_ui_core::style::Theme::dark_forest();
    let size = Size::new(200.0, 100.0);
    let brush = |css: &str| {
        let gradient = Gradient::parse(css).unwrap_or_else(|e| unreachable!("{css}: {e:?}"));
        remedy_ui_engine::view::gradient_brush(&gradient, size, &theme)
    };
    let mut list = DisplayList::new();
    // Hard stripes 20 px wide (black then white) across the top half.
    list.fill_rect(
        Rect::new(0.0, 0.0, 200.0, 50.0),
        brush("repeating-linear-gradient(to right, #000 0px, #000 20px, #fff 20px, #fff 40px)"),
    );
    // Black to white over the first 50 px, then white: a ramp placed in pixels.
    list.push(remedy_ui_engine::paint::Item::PushTransform(remedy_ui_engine::paint::Affine::translate(
        Vec2::new(0.0, 50.0),
    )));
    list.fill_rect(Rect::new(0.0, 0.0, 200.0, 50.0), brush("linear-gradient(to right, #000 0px, #fff 50px)"));
    list.push(remedy_ui_engine::paint::Item::PopTransform);
    let (cpu, gpu_frame) = both(&mut g, &list, 200, 100, 1.0);
    let d = max_diff(&cpu, &gpu_frame);
    eprintln!("repeating and pixel stops: CPU and GPU differ by {d} on {}", g.context().describe());
    assert!(d <= 3, "differ by {d} on {}", g.context().describe());
    for f in [&cpu, &gpu_frame] {
        let at = |x: u32, y: u32| px(f, x, y)[0];
        let stripes: Vec<u8> = (0..10).map(|k| at(k * 20 + 10, 25)).collect();
        eprintln!("stripe centers: {stripes:?}");
        for (k, v) in stripes.iter().enumerate() {
            let want = if k % 2 == 0 { 0 } else { 255 };
            assert!(v.abs_diff(want) <= 4, "stripe {k}: {v} (want {want}): {stripes:?}");
        }
        let (quarter, half, past) = (at(12, 75), at(25, 75), at(120, 75));
        eprintln!("pixel ramp: 12 px {quarter}, 25 px {half}, 120 px {past}");
        assert!(
            quarter.abs_diff(64) <= 6 && half.abs_diff(130) <= 6 && past >= 252,
            "{quarter} {half} {past}"
        );
    }
}
