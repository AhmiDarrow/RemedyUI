//! Presentation of CPU frames on opaque XRGB8888 surfaces, without allocation or OS services.

use core::ops::Range;

/// A checked view of tightly packed premultiplied RGBA8 pixels.
pub struct RgbaFrame<'a> {
    width: usize,
    height: usize,
    pixels: &'a [[u8; 4]],
}

impl<'a> RgbaFrame<'a> {
    /// Borrows a nonempty frame whose byte count matches its dimensions.
    pub fn new(width: usize, height: usize, data: &'a [u8]) -> Option<Self> {
        let (pixels, tail) = data.as_chunks::<4>();
        if width == 0 || height == 0 || width.checked_mul(height)? != pixels.len() || !tail.is_empty() {
            return None;
        }
        Some(Self { width, height, pixels })
    }

    /// Copies the half-open damage rectangle to the same coordinates of an opaque
    /// framebuffer. Each word is `0x00RRGGBB`. Transparent pixels reveal `backdrop`
    /// (red, green, blue). Premultiplied channels blend over it in byte space.
    ///
    /// `stride` is in words. Padding and pixels outside the rectangle are preserved.
    /// Invalid bounds, stride or storage return `None` before changing the destination.
    pub fn copy_xrgb(
        &self,
        dest: &mut [u32],
        stride: usize,
        x: Range<usize>,
        y: Range<usize>,
        backdrop: [u8; 3],
    ) -> Option<()> {
        let needed = (self.height - 1).checked_mul(stride)?.checked_add(self.width)?;
        if stride < self.width
            || dest.len() < needed
            || x.start > x.end
            || x.end > self.width
            || y.start > y.end
            || y.end > self.height
        {
            return None;
        }
        for row in y {
            let src_start = row * self.width;
            let dst_start = row * stride;
            let src = self.pixels.get(src_start + x.start..src_start + x.end)?;
            let dst = dest.get_mut(dst_start + x.start..dst_start + x.end)?;
            if backdrop == [0; 3] {
                for (out, pixel) in dst.iter_mut().zip(src) {
                    *out = u32::from_be_bytes(*pixel) >> 8;
                }
            } else {
                let [br, bg, bb] = backdrop;
                for (out, &[r, g, b, a]) in dst.iter_mut().zip(src) {
                    let blend = |channel: u8, back: u8| {
                        let uncovered = u16::from(255 - a) * u16::from(back);
                        channel.saturating_add(((uncovered + 127) / 255) as u8)
                    };
                    *out = u32::from_be_bytes([0, blend(r, br), blend(g, bg), blend(b, bb)]);
                }
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presents_cpu_renderer_output() -> Result<(), remedy_ui_engine::render_cpu::RenderError> {
        use remedy_ui_core::Color;
        use remedy_ui_engine::{paint::DisplayList, render_cpu::CpuRenderer};

        let rendered = CpuRenderer::new().render(&DisplayList::new(), 2, 1, 1.0, Color::rgb8(18, 52, 86))?;
        let frame = RgbaFrame::new(rendered.width as usize, rendered.height as usize, &rendered.pixels);
        let mut words = [0u32; 2];
        assert_eq!(frame.and_then(|f| f.copy_xrgb(&mut words, 2, 0..2, 0..1, [0; 3])), Some(()));
        assert_eq!(words, [0x123456; 2]);
        Ok(())
    }

    #[test]
    fn stride_damage_and_alpha() {
        let pixels = [0, 0, 0, 0, 18, 52, 86, 255, 4, 5, 6, 255, 32, 8, 0, 128];
        let Some(frame) = RgbaFrame::new(2, 2, &pixels) else { unreachable!() };
        let mut words = [u32::MAX; 5];
        assert_eq!(frame.copy_xrgb(&mut words, 3, 1..2, 0..2, [255, 0, 100]), Some(()));
        assert_eq!(words, [u32::MAX, 0x123456, u32::MAX, u32::MAX, 0x9f0832]);
        assert_eq!(frame.copy_xrgb(&mut words, 3, 0..2, 0..2, [0; 3]), Some(()));
        assert_eq!(words, [0, 0x123456, u32::MAX, 0x040506, 0x200800]);
        assert_eq!(frame.copy_xrgb(&mut words, 3, 0..1, 0..1, [22, 33, 44]), Some(()));
        assert_eq!(words.first(), Some(&0x16212c));
    }

    #[test]
    fn invalid_geometry_leaves_destination_untouched() {
        assert!(RgbaFrame::new(2, 2, &[0; 15]).is_none());
        assert!(RgbaFrame::new(2, 2, &[0; 17]).is_none());
        assert!(RgbaFrame::new(usize::MAX, 2, &[]).is_none());
        let Some(frame) = RgbaFrame::new(2, 2, &[0; 16]) else { unreachable!() };
        let mut words = [9; 4];
        for (stride, x, y) in
            [(1, 0..2, 0..2), (3, 0..2, 0..2), (usize::MAX, 0..2, 0..2), (2, 0..3, 0..2), (2, 0..2, 0..3)]
        {
            assert!(frame.copy_xrgb(&mut words, stride, x, y, [0; 3]).is_none());
        }
        assert_eq!(frame.copy_xrgb(&mut words, 2, 2..2, 0..2, [0; 3]), Some(()));
        assert_eq!(words, [9; 4]);
    }
}
