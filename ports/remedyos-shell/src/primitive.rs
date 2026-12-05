use super::{Captions, RenderContext, Renderer, caption_tinted, kurbo, peniko, rounded_path};
use core::{mem, slice, str};
use kurbo::Shape;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RuiSceneOp {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    kind: u32,
    color: u32,
    arg0: i32,
    arg1: i32,
    text_offset: u32,
    text_len: u32,
    stops: [u32; 5],
}
const _: () = assert!(mem::size_of::<RuiSceneOp>() == 60);

fn rgba(v: u32) -> peniko::Color {
    peniko::Color::from_rgba8((v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8)
}

impl RuiSceneOp {
    fn text<'a>(&self, pool: &'a str) -> Option<&'a str> {
        let start = self.text_offset as usize;
        pool.get(start..start.checked_add(self.text_len as usize)?)
    }
    fn validate(&self, pool: &str, size: (u32, u32), budget: &mut usize) -> bool {
        if [self.x, self.y, self.w, self.h].iter().any(|v| v.unsigned_abs() > 32768) {
            return false;
        }
        if self.kind != 8 && (self.w < 0 || self.h < 0) {
            return false;
        }
        match self.kind {
            1 | 3 | 8 => (0..=8192).contains(&self.arg0),
            2 | 4 => true,
            5 => self.w == self.h && self.w > 0,
            6 => {
                if !(1..=32768).contains(&self.arg0)
                    || !(1..=32768).contains(&self.arg1)
                    || self.w > self.arg0
                    || self.h > self.arg1
                {
                    return false;
                }
                let grid =
                    (size.0 as usize / self.arg0 as usize + 2) * (size.1 as usize / self.arg1 as usize + 2);
                if grid > *budget {
                    return false;
                }
                *budget -= grid;
                true
            }
            7 => (1..=128).contains(&self.arg0) && self.text(pool).is_some() && self.text_len <= 4096,
            9 => (0..=8192).contains(&self.arg0) && (1..=256).contains(&self.arg1),
            _ => false,
        }
    }
    fn draw(&self, scene: &mut RenderContext, labels: &mut Captions, screen: kurbo::Rect, pool: &str) {
        let x = f64::from(self.x);
        let y = f64::from(self.y);
        let r = kurbo::Rect::new(x, y, x + f64::from(self.w), y + f64::from(self.h));
        scene.set_paint(rgba(self.color));
        match self.kind {
            1 => scene.fill_path(&rounded_path(
                r,
                kurbo::RoundedRectRadii::from_single_radius(f64::from(self.arg0)),
            )),
            2 => scene.fill_path(&kurbo::Ellipse::from_rect(r).to_path(0.1)),
            3 => {
                let t = f64::from(self.arg0).min(r.width() * 0.5).min(r.height() * 0.5);
                if t <= 0. {
                    return;
                }
                scene.set_stroke(kurbo::Stroke::new(t));
                scene.stroke_path(&kurbo::Ellipse::from_rect(r.inflate(-t * 0.5, -t * 0.5)).to_path(0.1));
            }
            4 | 5 => {
                if r.is_zero_area() {
                    return;
                }
                let grad = if self.kind == 4 {
                    peniko::Gradient::new_linear((x, y + 0.5), (x, (r.y1 - 0.5).max(y + 0.501)))
                } else {
                    peniko::Gradient::new_radial(r.center(), (r.width() * 0.5) as f32)
                };
                scene.set_paint(grad.with_stops(self.stops.map(rgba)));
                if self.kind == 5 {
                    scene.fill_path(&kurbo::Ellipse::from_rect(r).to_path(0.1));
                } else {
                    scene.fill_rect(&r);
                }
            }
            6 => {
                let sx = self.arg0;
                let sy = self.arg1;
                let mut yy = self.y.max(-self.h - sy);
                yy += (self.y - yy).rem_euclid(sy);
                let mut first = self.x.max(-self.w - sx);
                first += (self.x - first).rem_euclid(sx);
                while yy < screen.y1 as i32 {
                    let mut xx = first;
                    while xx < screen.x1 as i32 {
                        scene.fill_rect(&kurbo::Rect::new(
                            xx as f64,
                            yy as f64,
                            (xx + self.w) as f64,
                            (yy + self.h) as f64,
                        ));
                        xx += sx;
                    }
                    yy += sy;
                }
            }
            7 => {
                if let Some(text) = self.text(pool)
                    && let Some(label) = labels.get(text, self.arg0 as u8)
                {
                    let cy = y + f64::from(((r.height() - f64::from(label.extent[1])) * 0.5) as i32);
                    caption_tinted(scene, label, x, cy, r.intersect(screen), rgba(self.color));
                }
            }
            8 => {
                scene.set_stroke(kurbo::Stroke::new(f64::from(self.arg0)));
                scene.stroke_path(&kurbo::Line::new((x, y), (r.x1, r.y1)).to_path(0.1));
            }
            9 => {
                if !r.is_zero_area() {
                    scene.fill_blurred_rounded_rect(&r, self.arg0 as f32, self.arg1 as f32);
                }
            }
            _ => {}
        }
    }
}

/// Paints ordered vector primitives into a transparent premultiplied ARGB8888 layer.
///
/// # Safety
/// The renderer must be live and exclusive. Supply disjoint readable command/text arrays
/// and writable pixels of the stated lengths. Length and stride of pixels count words.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rui_scene_render(
    ctx: *mut Renderer,
    width: u32,
    height: u32,
    ops: *const RuiSceneOp,
    count: usize,
    pool: *const u8,
    pool_len: usize,
    pixels: *mut u32,
    words: usize,
    stride: usize,
) -> i32 {
    if ctx.is_null()
        || !ctx.is_aligned()
        || pixels.is_null()
        || !pixels.is_aligned()
        || !(1..=8192).contains(&width)
        || !(1..=4096).contains(&height)
        || width * height > 2_097_152
        || stride < width as usize
        || count > 256
        || pool_len > 65536
        || (count != 0 && (ops.is_null() || !ops.is_aligned()))
        || (pool_len != 0 && pool.is_null())
    {
        return 0;
    }
    let Some(n) = stride.checked_mul(height as usize - 1).and_then(|n| n.checked_add(width as usize)) else {
        return 0;
    };
    if n > words || n > isize::MAX as usize / 4 {
        return 0;
    }
    let ops = if count == 0 { &[] } else { unsafe { slice::from_raw_parts(ops, count) } };
    let pool = if pool_len == 0 { &[] } else { unsafe { slice::from_raw_parts(pool, pool_len) } };
    let Ok(pool) = str::from_utf8(pool) else { return 0 };
    let mut budget = 65536;
    if ops.iter().any(|op| !op.validate(pool, (width, height), &mut budget)) {
        return 0;
    }
    let (frame, labels) = unsafe { &mut *ctx }.surface((width as u16, height as u16));
    let screen = kurbo::Rect::new(0., 0., f64::from(width), f64::from(height));
    for op in ops {
        op.draw(&mut frame.scene, labels, screen, pool);
    }
    frame.scene.flush();
    frame.scene.render(&mut frame.pixels, &mut frame.resources);
    let dest = unsafe { slice::from_raw_parts_mut(pixels, n) };
    let rgba = frame.pixels.data_as_u8_slice().as_chunks::<4>().0;
    for (row, src) in dest.chunks_mut(stride).zip(rgba.chunks(width as usize)) {
        for (word, [r, g, b, a]) in row.iter_mut().zip(src) {
            *word = u32::from_be_bytes([*a, *r, *g, *b]);
        }
    }
    1
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rui_shell_create, rui_shell_destroy};

    struct Fixture(*mut Renderer);
    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe { rui_shell_destroy(self.0) }
        }
    }
    impl Fixture {
        fn draw(&self, ops: &[RuiSceneOp], pixels: &mut [u32]) -> i32 {
            unsafe {
                rui_scene_render(
                    self.0,
                    120,
                    80,
                    ops.as_ptr(),
                    ops.len(),
                    b"awake".as_ptr(),
                    5,
                    pixels.as_mut_ptr(),
                    pixels.len(),
                    124,
                )
            }
        }
    }
    fn shape(kind: u32, x: i32, y: i32, w: i32, h: i32, color: u32) -> RuiSceneOp {
        RuiSceneOp { kind, x, y, w, h, color, ..Default::default() }
    }
    #[test]
    fn primitive_layers_keep_alpha_order_and_padding() {
        let f = Fixture(rui_shell_create());
        let mut p = vec![0xdeadbeef; 124 * 80];
        let mut ops = vec![
            shape(2, 15, 15, 50, 50, 0xff229966),
            shape(2, 27, 29, 10, 15, 0xffffffff),
            shape(2, 28, 30, 7, 7, 0xff111827),
            RuiSceneOp { arg0: 2, ..shape(3, 10, 10, 60, 60, 0xbfe04080) },
            RuiSceneOp { arg0: 14, text_len: 5, ..shape(7, 70, 31, 48, 22, 0xff99f0f0) },
            RuiSceneOp { arg0: 2, ..shape(8, 5, 75, 52, -10, 0xff6633ff) },
        ];
        assert_eq!(f.draw(&ops, &mut p), 1);
        assert_eq!(p[0], 0);
        assert_eq!(p[40 * 124 + 48], 0xff229966);
        assert_eq!(p[33 * 124 + 31], 0xff111827);
        assert!(p[42 * 124 + 17] >> 24 > 200);
        assert!(p.chunks(124).all(|row| row[120..].iter().all(|v| *v == 0xdeadbeef)));
        assert!(p.iter().enumerate().any(|(i, v)| i % 124 > 68 && (v & 0x00ffffff) != 0));
        let ring = p[40 * 124 + 10];
        assert!((145..=193).contains(&(ring >> 24)) && (ring & 255) <= (ring >> 24));
        ops[1] = shape(2, 27, 35, 10, 2, 0xffffffff);
        ops.remove(2);
        assert_eq!(f.draw(&ops, &mut p), 1);
        assert_eq!(p[33 * 124 + 31], 0xff229966);
        assert_eq!(f.draw(&[], &mut p), 1);
        assert_eq!(p[40 * 124 + 48], 0);
    }
    #[test]
    fn gradient_glow_and_grid_agree_with_sampled_color_model() {
        let f = Fixture(rui_shell_create());
        let mut p = vec![0; 124 * 80];
        let base = shape(4, 0, 0, 120, 80, 0);
        let grad = RuiSceneOp { stops: [0xff002040, 0xff082848, 0xff103050, 0xff183858, 0xff204060], ..base };
        let glow = RuiSceneOp {
            stops: [0x9600d080, 0x8400d080, 0x5400d080, 0x1d00d080, 0x0000d080],
            ..shape(5, 20, 0, 80, 80, 0)
        };
        let grid = RuiSceneOp { arg0: 48, arg1: 48, ..shape(6, 3, 3, 2, 2, 0xffaabbcc) };
        assert_eq!(f.draw(&[grad, glow, grid], &mut p), 1);
        assert_eq!(p[51 * 124 + 51], 0xffaabbcc);
        assert_eq!(p[79 * 124], 0xff204060);
        for x in [60i32, 80, 90, 100, 107] {
            let d2 = (x - 60) * (x - 60);
            let alpha = 150.0 * (1.0 - d2 as f64 / 1600.0).max(0.0).powi(2) / 255.0;
            let color = p[40 * 124 + x as usize];
            for (shift, bg, fg) in [(16, 16., 0.), (8, 48., 208.), (0, 80., 128.)] {
                let c = ((color >> shift) & 255u32) as f64;
                assert!((c - (bg * (1. - alpha) + fg * alpha)).abs() <= 6.0, "x={x} color={color:08x}");
            }
        }
        let bad = RuiSceneOp { kind: 10, ..grad };
        let old = p.clone();
        assert_eq!(f.draw(&[grad, bad], &mut p), 0);
        assert_eq!(p, old);
    }
    #[test]
    fn shadow_falls_off_outside_and_rejects_bad_blur() {
        let f = Fixture(rui_shell_create());
        let mut p = vec![0; 124 * 80];
        let soft = RuiSceneOp { arg0: 8, arg1: 6, ..shape(9, 30, 20, 60, 40, 0xc0000000) };
        assert_eq!(f.draw(&[soft], &mut p), 1);
        let alpha = |x: usize, y: usize| p[y * 124 + x] >> 24;
        assert!(alpha(60, 40) > 150);
        assert!(alpha(60, 40) > alpha(60, 62));
        assert!(alpha(60, 62) > alpha(60, 70));
        assert!(alpha(60, 70) > 0);
        assert_eq!(alpha(60, 79) <= 2, true);
        assert!(p.iter().all(|v| v & 0x00ffffff == 0));
        assert_eq!(alpha(30, 20) < alpha(40, 30), true);
        let old = p.clone();
        let flat = RuiSceneOp { arg1: 0, ..soft };
        assert_eq!(f.draw(&[flat], &mut p), 0);
        let wide = RuiSceneOp { arg1: 257, ..soft };
        assert_eq!(f.draw(&[wide], &mut p), 0);
        assert_eq!(p, old);
    }
}
