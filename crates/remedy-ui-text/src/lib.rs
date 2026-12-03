//! RemedyUI text: fonts, shaping, bidi, line breaking, rich paragraphs and caret geometry.
//!
//! Text is shaped by HarfRust and laid out by parley (bidi by UAX #9, line breaking by
//! UAX #14, grapheme-safe carets), behind RemedyUI's own types so the engine underneath can
//! change without breaking apps. See `docs/design/05-text.md`.
//!
//! ```
//! use remedy_ui_text::*;
//!
//! let mut fonts = FontCollection::new();
//! for face in remedy_ui_fonts::all() {
//!     fonts.add_static(face.data)?;
//! }
//! let mut engine = TextEngine::new(fonts);
//! let text = RichText::new().text("Hello, ").styled("world", TextStylePatch::bold());
//! let options = ParagraphOptions::default().max_width(200.0);
//! let para = engine.layout(&text, &TextStyle::default(), options);
//! assert_eq!(para.lines().len(), 1);
//! assert!(para.width() > 0.0 && para.width() <= 200.0);
//! # Ok::<(), FontError>(())
//! ```

#![cfg_attr(target_os = "none", no_std)]

extern crate alloc;

pub mod label;
mod raster;
mod shape;
pub use raster::{
    Antialias, GlyphImage, GlyphImageFormat, GlyphRasterizer, Hinting, SUBPIXEL_BINS, size_64, subpixel_bin,
    tone, tone_coverage,
};
pub use shape::{PositionedGlyph, RunFont};

#[cfg(not(target_os = "none"))]
mod atlas;
#[cfg(not(target_os = "none"))]
mod casing;
#[cfg(not(target_os = "none"))]
mod code_edit;
#[cfg(not(target_os = "none"))]
mod color_glyph;
#[cfg(not(target_os = "none"))]
mod editing;
#[cfg(not(target_os = "none"))]
mod engine;
#[cfg(not(target_os = "none"))]
mod lazy;
#[cfg(not(target_os = "none"))]
mod pseudo;
#[cfg(not(target_os = "none"))]
mod rich;
#[cfg(not(target_os = "none"))]
mod rich_edit;
#[cfg(not(target_os = "none"))]
mod rich_html;
#[cfg(not(target_os = "none"))]
mod safety;
#[cfg(not(target_os = "none"))]
mod span_pad;
#[cfg(not(target_os = "none"))]
mod style;

/// True for locales written right to left (Arabic, Hebrew, Persian, Urdu, …). A script
/// subtag decides when there is one: `pa-Arab` (Punjabi in Shahmukhi) and `ks-Arab` are right
/// to left, `ug-Latn` and `az-Latn` are not; otherwise the language's usual script does.
///
/// ```
/// use remedy_ui_text::is_rtl_locale;
/// assert!(is_rtl_locale("ar-EG") && is_rtl_locale("he") && is_rtl_locale("pa-Arab-PK"));
/// assert!(!is_rtl_locale("en-US") && !is_rtl_locale("hi") && !is_rtl_locale("ug-Latn"));
/// ```
#[cfg(not(target_os = "none"))]
pub fn is_rtl_locale(locale: &str) -> bool {
    let mut parts = locale.split(['-', '_']);
    let lang = parts.next().unwrap_or("").to_ascii_lowercase();
    // A script subtag is four letters, right after the language.
    if let Some(script) = parts.next().filter(|s| s.len() == 4 && s.chars().all(|c| c.is_ascii_alphabetic()))
    {
        return matches!(
            script.to_ascii_lowercase().as_str(),
            "arab" | "aran" | "hebr" | "syrc" | "thaa" | "nkoo" | "adlm" | "rohg" | "mand" | "samr" | "mend"
        );
    }
    matches!(
        lang.as_str(),
        "ar" | "he"
            | "iw"
            | "fa"
            | "ur"
            | "ps"
            | "sd"
            | "ug"
            | "yi"
            | "dv"
            | "ckb"
            | "syr"
            | "ks"
            | "prs"
            | "arc"
            | "nqo"
            | "lrc"
            | "mzn"
            | "glk"
    )
}

#[cfg(not(target_os = "none"))]
pub use atlas::{AtlasEntry, AtlasStats, GlyphAtlas, GlyphKey, PAGE_SIZE, Page, PageRect};
#[cfg(not(target_os = "none"))]
pub use code_edit::{CodeEditor, Indent};
#[cfg(not(target_os = "none"))]
pub use color_glyph::is_color_glyph;
#[cfg(not(target_os = "none"))]
pub use editing::{
    Composition, SecretEditor, SecretString, TextChange, TextEditor, TextSelection, UNDO_PAUSE_MS,
    set_undo_pause_ms,
};
#[cfg(not(target_os = "none"))]
pub use engine::{
    Affinity, DEFAULT_SYMBOL_FALLBACKS, FontCollection, FontError, FontFile, GlyphRunInfo, LineInfo,
    Paragraph, ParagraphOptions, RunBackground, TextEngine, TextPosition,
};
#[cfg(not(target_os = "none"))]
pub use lazy::{
    LAZY_CHUNK_BYTES, LAZY_KEPT_PIECES, LAZY_MIN_BYTES, LazyLimits, lazy_limits, set_lazy_limits,
};
#[cfg(not(target_os = "none"))]
pub use pseudo::Pseudo;

/// Whether `text` reads right to left by its own first strong letter (Unicode's paragraph
/// rule, UAX #9 P2 and P3): Arabic or Hebrew first is right to left; Latin first, or no
/// letters at all, is left to right.
///
/// ```
/// use remedy_ui_text::text_is_rtl;
/// assert!(text_is_rtl("عام") && text_is_rtl("12 שלום"));
/// assert!(!text_is_rtl("GENERAL") && !text_is_rtl("42") && !text_is_rtl(""));
/// ```
#[cfg(not(target_os = "none"))]
pub fn text_is_rtl(text: &str) -> bool {
    lazy::base_direction(text)
}
#[cfg(not(target_os = "none"))]
pub use rich::{InlineObject, OBJECT_REPLACEMENT, RichText, Span};
#[cfg(not(target_os = "none"))]
pub use rich_edit::{
    Block, MAX_LEVEL, Mark, RichDoc, RichEditor, RichLook, RichView, SOFT_BREAK, max_list_level,
    set_max_list_level,
};
#[cfg(not(target_os = "none"))]
pub use rich_html::{from_html, to_html};
#[cfg(not(target_os = "none"))]
pub use safety::{Reveal, has_hidden_controls, looks_like, reveal_controls, skeleton};
#[cfg(not(target_os = "none"))]
pub use style::{
    Align, Direction, Feature, LineHeight, SpanBackground, TextStyle, TextStylePatch, TextTransform,
};
