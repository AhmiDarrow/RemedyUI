//! Compare plain outline labels against the full desktop text pipeline.
use remedy_ui_text::{
    Antialias, FontCollection, GlyphRasterizer, Hinting, ParagraphOptions, RichText, TextEngine, TextStyle,
    label::LabelFont,
};

const FONT: &[u8] = include_bytes!("../../remedy-ui-fonts/fonts/RemedySansUI-Regular.ttf");

#[test]
fn outline_labels_match_desktop_paragraph_metrics_positions_and_masks()
-> Result<(), Box<dyn std::error::Error>> {
    let mut fonts = FontCollection::new();
    fonts.add_static(FONT)?;
    let mut engine = TextEngine::new(fonts);
    let mut labels = LabelFont::from_static(FONT).ok_or("invalid fixture font")?;
    let mut raster = GlyphRasterizer::new();
    for text in ["office AV", "AV office", "A\u{301}g", "one\ntwo", "  ", ""] {
        let mut style = TextStyle::default();
        style.size = 28.0;
        let desktop = engine.layout(&RichText::new().text(text), &style, ParagraphOptions::default());
        let label = labels.shape(text, style.size).ok_or("invalid label")?;
        assert_eq!(label.size(), [desktop.width(), desktop.height()], "{text:?}");
        let mut expected = Vec::new();
        for run in desktop.glyph_runs() {
            for g in run.glyphs {
                if let Some(img) =
                    raster.rasterize(&run.font, g.id, run.size, 0, Hinting::Full, Antialias::Grayscale)
                {
                    expected.push((g.x.floor() as i32 + img.left, g.y.round() as i32 - img.top, img));
                }
            }
        }
        let mut actual = Vec::new();
        label.draw(&mut raster, |x, y, img| actual.push((x, y, img)));
        assert_eq!(actual, expected, "{text:?}");
    }
    Ok(())
}
