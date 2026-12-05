//! A font from outside (a theme, a document, a web font: TrueType, OpenType, WOFF, WOFF2):
//! read, laid out with text in several scripts, and every glyph it gives rasterized.
#![no_main]
use libfuzzer_sys::fuzz_target;
use remedy_ui_text::{
    Antialias, FontCollection, FontFile, GlyphRasterizer, Hinting, ParagraphOptions, RichText, TextEngine,
    TextStyle,
};

fuzz_target!(|data: &[u8]| {
    let Ok(file) = FontFile::from_vec(data.to_vec()) else { return };
    let mut fonts = FontCollection::new();
    let Ok(families) = fonts.add_file(&file) else { return };
    let mut style = TextStyle::default();
    style.families = families.into_iter().take(2).collect();
    let p = TextEngine::new(fonts).layout(
        &RichText::plain("Hello fi ffl 123 — مرحبا 日本語 👍🏽 a\u{301}"),
        &style,
        ParagraphOptions::default(),
    );
    let mut raster = GlyphRasterizer::new();
    for run in p.glyph_runs().iter().take(4) {
        for g in run.glyphs.iter().take(16) {
            for hinting in [Hinting::None, Hinting::Full] {
                let _ = raster.rasterize(&run.font, g.id, 24.0, 0, hinting, Antialias::Grayscale);
            }
        }
    }
});
