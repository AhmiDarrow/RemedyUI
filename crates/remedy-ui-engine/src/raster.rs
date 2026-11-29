//! The engine's low-level software rasterizer for clients that draw paths directly.
//! On freestanding targets it uses an allocator and software math, with no worker threads.

use kurbo::{BezPath, Rect, RoundedRect, RoundedRectRadii, Shape};
pub use vello_cpu::{Image, ImageSource, Pixmap, RenderContext, Resources, Tint, TintMode, kurbo, peniko};

/// Converts a rectangle with fitted physical corner radii into the path the CPU
/// renderer fills or clips against.
pub fn rounded_path(rect: Rect, radii: RoundedRectRadii) -> BezPath {
    if radii == RoundedRectRadii::from_single_radius(0.0) {
        rect.to_path(0.1)
    } else {
        RoundedRect::from_rect(rect, radii).to_path(0.1)
    }
}
