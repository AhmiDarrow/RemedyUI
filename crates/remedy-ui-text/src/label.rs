//! A plain label shaped from a single bundled outline font. All coordinates are device pixels.

use crate::shape::{DEFAULT_LINE_HEIGHT, finish_layout, positioned_glyphs};
use crate::{Antialias, GlyphImage, GlyphRasterizer, Hinting, RunFont};
use alloc::{borrow::Cow, string::String, sync::Arc, vec};
#[cfg(target_os = "none")]
use core_maths::CoreFloat;
use parley::fontique::{Blob, Collection, CollectionOptions};
use parley::{
    Alignment, FontContext, FontFamily, FontFamilyName, Layout, LayoutContext, LineHeight,
    PositionedLayoutItem, StyleProperty,
};
use skrifa::FontRef;

/// A reusable shaping context for a single TrueType or OpenType family.
pub struct LabelFont {
    fonts: FontContext,
    layouts: LayoutContext<u32>,
    family: String,
}

impl LabelFont {
    /// Registers a bundled font in an isolated collection. No system fonts are consulted.
    pub fn from_static(data: &'static [u8]) -> Option<Self> {
        let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        let faces = collection.register_fonts(Blob::new(Arc::new(data)), None);
        let family = String::from(collection.family_name(faces.first()?.0)?);
        let fonts = FontContext { collection, source_cache: Default::default() };
        Some(Self { fonts, layouts: LayoutContext::new(), family })
    }

    /// Shapes and lays out an unwrapped, baseline-snapped label at the requested pixel size.
    pub fn shape(&mut self, text: &str, size: f32) -> Option<Label> {
        if !size.is_finite() || size <= 0.0 {
            return None;
        }
        let mut builder = self.layouts.ranged_builder(&mut self.fonts, text, 1.0, true);
        let families = vec![FontFamilyName::Named(Cow::Borrowed(self.family.as_str()))];
        builder.push_default(StyleProperty::FontFamily(FontFamily::List(Cow::Owned(families))));
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(DEFAULT_LINE_HEIGHT)));
        Some(Label(finish_layout(builder, text, Alignment::Start, None, 0.0)))
    }
}

/// A shaped layout whose positioned outline glyphs can be rasterized into any surface.
pub struct Label(Layout<u32>);

impl Label {
    /// Width and height in device pixels, using the same line metrics as a desktop paragraph.
    pub fn size(&self) -> [f32; 2] {
        [self.0.width(), self.0.height()]
    }

    /// Visits visible grayscale glyph masks at pixel offsets relative to the label's top-left.
    /// Spaces and other glyphs without an outline still contribute to layout.
    pub fn draw(&self, raster: &mut GlyphRasterizer, mut mask: impl FnMut(i32, i32, GlyphImage)) {
        for line in self.0.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else { continue };
                let face = run.run().font();
                let font = RunFont { data: face.data.clone(), index: face.index };
                let Ok(font_ref) = FontRef::from_index(font.bytes(), font.index()) else { continue };
                for g in positioned_glyphs(&run, 1.0) {
                    if let Some(image) = raster.outline_image(
                        &font,
                        &font_ref,
                        g.id,
                        run.run().font_size(),
                        0,
                        Hinting::Full,
                        Antialias::Grayscale,
                    ) {
                        mask(
                            (g.x.floor() as i32).saturating_add(image.left),
                            (g.y.round() as i32).saturating_sub(image.top),
                            image,
                        );
                    }
                }
            }
        }
    }
}
