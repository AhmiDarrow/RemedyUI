use super::{log, present, wait_key};
use alloc::sync::Arc;
use remedy_ui_engine::raster::{Image, ImageSource, Pixmap, RenderContext, kurbo, peniko};
use remedy_ui_text::{
    GlyphRasterizer,
    label::{Label, LabelFont},
};

const FONT: &[u8] = include_bytes!("../../crates/remedy-ui-fonts/fonts/RemedySansUI-Regular.ttf");

fn draw(scene: &mut RenderContext, label: &Label, raster: &mut GlyphRasterizer) {
    label.draw(raster, |x, y, glyph| {
        let mut image = Pixmap::new(glyph.width as u16, glyph.height as u16);
        let (pixels, _) = image.data_as_u8_slice_mut().as_chunks_mut::<4>();
        for (v, pixel) in glyph.data.iter().zip(pixels) {
            pixel.fill(*v);
        }
        let (x, y) = (f64::from(x) + 16.0, f64::from(y) + 24.0);
        scene.set_paint(Image {
            image: ImageSource::Pixmap(Arc::new(image)),
            sampler: peniko::ImageSampler { quality: peniko::ImageQuality::Low, ..Default::default() },
        });
        scene.set_paint_transform(kurbo::Affine::translate((x, y)));
        scene.fill_rect(&kurbo::Rect::new(x, y, x + f64::from(glyph.width), y + f64::from(glyph.height)));
    });
    scene.reset_paint_transform();
}

pub(super) fn run(id: usize, x: usize, y: usize) -> Option<()> {
    let mut font = LabelFont::from_static(FONT)?;
    let mut raster = GlyphRasterizer::new();
    for (frame, (text, key)) in [("office AV", 30), ("AV office", 1)].into_iter().enumerate() {
        let label = font.shape(text, 28.0)?;
        present(id, |scene| draw(scene, &label, &mut raster))?;
        let [w, h] = label.size();
        log(format_args!("frame={}|x={x}|y={y}|label=1|width={}|height={}", frame + 1, w as u32, h as u32));
        wait_key(id, key)?;
    }
    Some(())
}
