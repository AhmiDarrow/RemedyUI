//! Any display list (unbalanced groups, wild numbers: NaN, infinities, huge blurs and
//! offsets) drawn by the CPU renderer: it never fails and never works without bound.
#![no_main]
use libfuzzer_sys::arbitrary::{Result, Unstructured};
use libfuzzer_sys::fuzz_target;
use remedy_ui_core::{Color, ColorMatrix, CornerRadii, Rect, Vec2};
use remedy_ui_engine::paint::{Affine, Blend, Brush, DisplayList, Filter, Item};
use remedy_ui_engine::render_cpu::CpuRenderer;

fn f(u: &mut Unstructured<'_>) -> Result<f32> {
    // Mostly sensible numbers, sometimes any bit pattern at all.
    Ok(if u.ratio(1, 6)? {
        f32::from_bits(u.arbitrary()?)
    } else {
        f32::from(u.int_in_range(-200i16..=300)?) / 2.0
    })
}

fn list(u: &mut Unstructured<'_>) -> Result<DisplayList> {
    let mut l = DisplayList::new();
    for _ in 0..u.int_in_range(0..=48)? {
        let c = Color::rgba8(u.arbitrary()?, u.arbitrary()?, u.arbitrary()?, u.arbitrary()?);
        let (x, y) = (f(u)?, f(u)?);
        let r = Rect::new(x, y, x + f(u)?, y + f(u)?);
        match u.int_in_range(0..=15)? {
            0..=2 => l.fill_rounded(r, CornerRadii::all(f(u)?), Brush::Solid(c)),
            3 => l.border(r, CornerRadii::all(f(u)?), f(u)?, c),
            4 => l.push(Item::PushFilter(Filter::Blur { radius: f(u)? })),
            5 => l.push(Item::PushFilter(Filter::DropShadow {
                offset: Vec2::new(f(u)?, f(u)?),
                blur: f(u)?,
                color: c,
            })),
            6 => l.push(Item::PushFilter(Filter::ColorMatrix { matrix: ColorMatrix::saturate(f(u)?) })),
            7 => l.push(Item::PopFilter),
            8 => l.push(Item::PushLayer { opacity: f(u)?, blend: Blend::Normal }),
            9 => l.push(Item::PopLayer),
            10 => l.push_clip(r, CornerRadii::all(f(u)?)),
            11 => l.pop_clip(),
            12 => l.push(Item::Backdrop { rect: r, radii: CornerRadii::all(f(u)?), blur: f(u)? }),
            13 => l.push(Item::PushTransform(Affine::translate(Vec2::new(f(u)?, f(u)?)))),
            14 => l.push(Item::PushTransform(Affine::scale(f(u)?, f(u)?))),
            _ => l.push(Item::PopTransform),
        }
    }
    Ok(l)
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(l) = list(&mut u) else { return };
    let scale = if u.arbitrary::<bool>().unwrap_or(false) { 2.0 } else { 1.0 };
    let _ = CpuRenderer::new().render(&l, 48, 48, scale, Color::WHITE);
});
