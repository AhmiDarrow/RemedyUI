use parley::{Alignment, AlignmentOptions, Layout, RangedBuilder, fontique::Blob, layout::GlyphRun};

pub(crate) const DEFAULT_LINE_HEIGHT: f32 = 1.33;

/// A positioned glyph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    /// Glyph id in its font.
    pub id: u32,
    /// Position of the glyph origin (on the baseline), from the paragraph's top-left.
    pub x: f32,
    /// Baseline position.
    pub y: f32,
}

/// The font a run is drawn with: the font file's bytes (shared, not copied), the face
/// index within it, and a stable id for caches.
#[derive(Clone)]
pub struct RunFont {
    pub(crate) data: Blob<u8>,
    pub(crate) index: u32,
}

impl RunFont {
    /// The font file's bytes.
    pub fn bytes(&self) -> &[u8] {
        self.data.data()
    }

    /// The face index within a collection file (0 for a single font).
    pub fn index(&self) -> u32 {
        self.index
    }

    /// An id that is the same for the same font bytes, for glyph caches.
    pub fn id(&self) -> u64 {
        self.data.id()
    }
}

impl core::fmt::Debug for RunFont {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "RunFont(id {}, face {}, {} bytes)", self.id(), self.index, self.bytes().len())
    }
}

/// Breaks `layout`'s lines at `max_advance`, its first line's top at `y0`: parley rounds each
/// line's top from the sum of the unrounded heights above it, so a piece laid out from the
/// sum the lines before it reach is placed exactly where a whole layout places it.
pub(crate) fn break_lines(layout: &mut Layout<u32>, max_advance: Option<f32>, y0: f64) {
    let mut lines = layout.break_lines();
    lines.state_mut().set_line_y(y0);
    lines.break_remaining(max_advance.unwrap_or(f32::MAX));
}

pub(crate) fn finish_layout(
    builder: RangedBuilder<'_, u32>,
    text: &str,
    alignment: Alignment,
    max_width: Option<f32>,
    y0: f64,
) -> Layout<u32> {
    let mut layout = builder.build(text);
    layout.set_alignment(alignment, AlignmentOptions::default());
    break_lines(&mut layout, max_width, y0);
    layout
}

pub(crate) fn positioned_glyphs<'a>(
    run: &GlyphRun<'a, u32>,
    scale: f32,
) -> impl Iterator<Item = PositionedGlyph> + 'a + use<'a> {
    run.positioned_glyphs().map(move |g| PositionedGlyph { id: g.id, x: g.x / scale, y: g.y / scale })
}
