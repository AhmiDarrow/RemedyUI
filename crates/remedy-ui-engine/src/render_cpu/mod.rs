//! RemedyUI's CPU renderer.
//!
//! Draws a [`DisplayList`] to premultiplied RGBA pixels with `vello_cpu` (multithreaded-ready,
//! SIMD) for shapes, paths, gradients, clips and layers, and RemedyUI's own hinted glyph
//! coverage for text: each glyph is rasterized once at its device size and subpixel bin,
//! cached as an alpha image, and drawn tinted with the run's color, in order with everything
//! else so clips and layers apply. Color glyphs (COLR, CBDT, sbix) are cached as
//! premultiplied RGBA and drawn with only the run's alpha, so the emoji's own colors stay.
//! It is the floor every machine can run, and the reference renderer for golden-image tests.
//! See `docs/design/04-rendering.md`.
//!
//! Corner radii in display lists are physical (`top_start` is top-left): widgets resolve
//! right-to-left before they paint.

mod composite;
mod matrix;
pub(crate) mod mip;
pub(crate) mod project;
mod record;
mod surface;

pub use composite::CpuCompositor;
pub use record::{CompositeTarget, LayerFilter, ProjectionGroup, record_ops};
pub use surface::{ImageKey, Surface};

use std::collections::HashMap;
use std::sync::Arc;

use crate::paint::{
    Affine, Blend, Brush, DisplayList, ExternalTexture, FilterBudget, GlyphRun, Image, Item, Path, PathEl,
    Sampling, Stroke, StrokeCap, StrokeJoin, VideoFrame,
};
use remedy_ui_core::{Color, CornerRadii, Point, Rect};
use remedy_ui_text::{Antialias, GlyphRasterizer, Hinting, size_64, subpixel_bin, tone, tone_coverage};
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{self, BezPath};
use vello_cpu::peniko::{self, ColorStop, Extend, ImageQuality, ImageSampler};
use vello_cpu::{Pixmap, RenderContext, Resources};

/// A rendered frame: premultiplied RGBA8 pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Width in device pixels.
    pub width: u32,
    /// Height in device pixels.
    pub height: u32,
    /// Premultiplied RGBA, row by row.
    pub pixels: Vec<u8>,
}

impl Frame {
    /// The pixel at (x, y), or `None` outside the frame.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let p = self.pixels.get(i..i + 4)?;
        Some([p.first().copied()?, p.get(1).copied()?, p.get(2).copied()?, p.get(3).copied()?])
    }
}

/// Why a frame could not be rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RenderError {
    /// A frame size is empty or cannot be allocated, or the frame or padded filter exceeds the viewport limits.
    BadSize,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the CPU renderer cannot allocate this frame or its viewport (including filter padding) is outside 1..={} by 1..={} pixels",
            RenderContext::MAX_WIDTH,
            RenderContext::MAX_HEIGHT
        )
    }
}

impl std::error::Error for RenderError {}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    font: u64,
    face: u32,
    glyph: u32,
    size_64: u32,
    bin: u8,
    hinting: Hinting,
    /// `Some(bgr)` for LCD coverage.
    lcd: Option<bool>,
    /// For a run drawn turned, skewed, mirrored or stretched unevenly: its transform's linear
    /// part in 1/4096ths, and the vertical subpixel bin (`bin` is the horizontal one).
    turn: Option<([i32; 4], u8)>,
    /// Packed RGBA of the run's color, only for color glyphs that may use the foreground
    /// palette entry. For coverage glyphs the text color's [`tone`], so a cache entry serves
    /// every color as light.
    fg: u32,
}

struct CachedGlyph {
    id: u64,
    /// For LCD glyphs, the additive color pass (see `glyph_run`).
    color_pass: Option<(u64, Arc<Pixmap>)>,
    image: Arc<Pixmap>,
    left: i32,
    top: i32,
    /// Premultiplied RGBA color glyph: tint only with the run's alpha, not its RGB.
    color: bool,
}

/// What the glyph cache may hold before it lets go of glyphs no longer drawn: text turned or
/// scaled a little more each frame makes new glyphs every frame.
const GLYPH_CACHE_BYTES: usize = 64 << 20;

/// What a cache entry counts for: its images' pixels, and the entry itself.
fn glyph_cost(g: &Option<CachedGlyph>) -> usize {
    let px = |p: &Pixmap| usize::from(p.width()) * usize::from(p.height()) * 4;
    let images = g.as_ref().map_or(0, |g| px(&g.image) + g.color_pass.as_ref().map_or(0, |(_, p)| px(p)));
    images + std::mem::size_of::<(GlyphKey, u64, Option<CachedGlyph>)>()
}

/// Draws display lists onto any [`Surface`], caching glyph coverage and image pixmaps between
/// frames. Both renderers use it, so they draw the same pixels.
pub struct Painter {
    raster: GlyphRasterizer,
    /// Rasterized glyphs (`None`: one that has no image), each with the draw that last used it.
    glyphs: HashMap<GlyphKey, (u64, Option<CachedGlyph>)>,
    /// The bytes of the cached glyphs' images, and how many they may come to before those
    /// the latest draws did not use are dropped.
    glyph_bytes: usize,
    glyph_budget: usize,
    /// Draws so far.
    draws: u64,
    /// App images by id: the converted pixmap, and the app's pixels it came from. When
    /// nothing holds those pixels any more the image is gone and its cache entry goes too.
    images: HashMap<u64, (std::sync::Weak<[u8]>, Arc<Pixmap>)>,
    /// Images dropped since the last [`Painter::take_evicted`], for caches downstream.
    evicted: Vec<u64>,
    /// Video streams drawn: the latest frame's id and bytes (gone when nothing holds them),
    /// and its CPU conversion once made.
    videos: HashMap<u64, VideoEntry>,
    /// Streams whose frames are all gone since the last [`Painter::take_evicted_videos`].
    evicted_videos: Vec<u64>,
    next_glyph: u64,
    /// Colour-matrix groups open and drawn in the current raster.
    matrices: matrix::Budget,
    /// Mipmaps of app images drawn scaled down, by the image's id, with its pixels (gone
    /// when the app drops the image).
    mips: HashMap<u64, (std::sync::Weak<[u8]>, mip::Levels)>,
}

impl std::fmt::Debug for Painter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Painter({} glyphs, {} images cached)", self.glyphs.len(), self.images.len())
    }
}

impl Default for Painter {
    fn default() -> Self {
        Self::new()
    }
}

/// The CPU renderer. Keep one per window: its painter caches glyphs and images between frames.
#[derive(Debug, Default)]
pub struct CpuRenderer {
    painter: Painter,
    /// A render context kept between rasters: making one allocates its strip and tile
    /// buffers, which costs more than drawing a small tile.
    ctx: Reused,
}

/// A [`RenderContext`] kept for reuse.
/// The contexts a renderer reuses: one on worker threads, and one on the calling thread.
/// Vello's threaded context cannot draw filter layers.
#[derive(Default)]
pub(crate) struct Reused {
    threaded: Option<RenderContext>,
    serial: Option<RenderContext>,
}

impl std::fmt::Debug for Reused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Reused(threaded: {}, serial: {})", self.threaded.is_some(), self.serial.is_some())
    }
}

impl Reused {
    /// A context of `w` × `h`, reset, reusing the last one's memory (and its worker
    /// threads: they are made once, with the first threaded context). With `serial`, draw
    /// on the calling thread.
    pub(crate) fn take(&mut self, w: u16, h: u16, serial: bool) -> RenderContext {
        let slot = if serial { &mut self.serial } else { &mut self.threaded };
        match slot.take() {
            Some(mut c) => {
                c.reset_and_resize(w, h);
                c
            }
            None => RenderContext::new_with(w, h, settings(if serial { 0 } else { threads() })),
        }
    }

    /// Keeps `ctx` (taken with the same `serial`) for the next [`take`](Self::take).
    pub(crate) fn keep(&mut self, ctx: RenderContext, serial: bool) {
        *(if serial { &mut self.serial } else { &mut self.threaded }) = Some(ctx);
    }
}

/// True when drawing `items` pushes a filter layer (a blur, a shadow, glass).
pub(crate) fn has_filters(items: &[Item]) -> bool {
    items.iter().any(|i| match i {
        Item::PushFilter(f) => !matches!(f, crate::paint::Filter::ColorMatrix { .. }),
        Item::Backdrop { .. } => true,
        _ => i.shadow_needs_filter(),
    })
}

fn color(c: Color) -> AlphaColor<Srgb> {
    AlphaColor::new([c.r, c.g, c.b, c.a])
}

fn kaffine(a: Affine) -> kurbo::Affine {
    let [x0, x1, x2, x3, x4, x5] = a.0;
    kurbo::Affine::new([
        f64::from(x0),
        f64::from(x1),
        f64::from(x2),
        f64::from(x3),
        f64::from(x4),
        f64::from(x5),
    ])
}

fn krect(r: Rect) -> kurbo::Rect {
    kurbo::Rect::new(f64::from(r.min.x), f64::from(r.min.y), f64::from(r.max.x), f64::from(r.max.y))
}

/// A rectangular clip on a single image can become its fill geometry if the
/// previous clip had no fractional coverage at the pixel edges.
fn pixel_aligned_clip(clip: Rect, image: Rect, t: Affine) -> bool {
    let [a, b, c, d, _, _] = t.0;
    if b != 0.0 || c != 0.0 || a <= 0.0 || d <= 0.0 || clip.is_empty() {
        return false;
    }
    if image.intersect(clip) != Some(clip) {
        return false;
    }
    let r = kaffine(t).transform_rect_bbox(krect(clip));
    [r.x0, r.y0, r.x1, r.y1].into_iter().all(|edge| edge.fract() == 0.0)
}

fn kpoint(p: Point) -> kurbo::Point {
    kurbo::Point::new(f64::from(p.x), f64::from(p.y))
}

/// Worker threads for CPU drawing ([`threads`]); `u16::MAX` until [`set_threads`] is called.
static THREADS: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(u16::MAX);

/// How many worker threads each window's CPU drawing uses: every core but one (at most 8),
/// or what [`set_threads`] chose. 0 draws on the calling thread alone. Without threads on
/// the platform (a browser page) it is always 0.
pub fn threads() -> u16 {
    if cfg!(all(target_arch = "wasm32", target_os = "unknown")) {
        return 0;
    }
    match THREADS.load(std::sync::atomic::Ordering::Relaxed) {
        u16::MAX => std::thread::available_parallelism()
            .map_or(0, |n| u16::try_from(n.get().saturating_sub(1)).unwrap_or(u16::MAX))
            .min(8),
        n => n,
    }
}

/// Sets how many worker threads CPU drawing uses from now on (contexts made after this):
/// 0 for the calling thread alone. Apps that must stay on one core, and tests that time
/// a single thread, set it.
pub fn set_threads(n: u16) {
    THREADS.store(n.min(u16::MAX - 1), std::sync::atomic::Ordering::Relaxed);
}

/// Render settings with `threads` workers and the best SIMD level this CPU has.
pub(crate) fn settings(threads: u16) -> vello_cpu::RenderSettings {
    vello_cpu::RenderSettings { num_threads: threads, ..vello_cpu::RenderSettings::default() }
}

/// A rounded rectangle as a path, corners fitted to the size (`top_start` is top-left).
pub fn rounded_path(rect: Rect, radii: CornerRadii) -> BezPath {
    rounded(rect, radii)
}

fn rounded(rect: Rect, radii: CornerRadii) -> BezPath {
    let r = radii.fit(rect.size());
    let rr = kurbo::RoundedRectRadii::new(
        f64::from(r.top_start),
        f64::from(r.top_end),
        f64::from(r.bottom_end),
        f64::from(r.bottom_start),
    );
    crate::raster::rounded_path(krect(rect), rr)
}

fn bezpath(path: &Path) -> BezPath {
    let mut b = BezPath::new();
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => b.move_to(kpoint(p)),
            PathEl::LineTo(p) => b.line_to(kpoint(p)),
            PathEl::QuadTo(c, p) => b.quad_to(kpoint(c), kpoint(p)),
            PathEl::CubicTo(c1, c2, p) => b.curve_to(kpoint(c1), kpoint(c2), kpoint(p)),
            PathEl::Close => b.close_path(),
        }
    }
    b
}

/// The stops as the rasterizer needs them: offsets within 0 to 1 and never going back (a
/// stop placed before the one ahead of it, or nowhere, sits on it, as CSS has it).
fn stops(s: &[crate::paint::Stop]) -> Vec<ColorStop> {
    let mut at = 0.0f32;
    s.iter()
        .map(|st| {
            // `max` drops a NaN offset for the place reached so far.
            at = st.offset.max(at).min(1.0);
            ColorStop::from((at, color(st.color)))
        })
        .collect()
}

fn set_brush<S: Surface>(ctx: &mut S, brush: &Brush) {
    match brush {
        Brush::Solid(c) => ctx.set_paint(color(*c)),
        // A gradient of no colors draws nothing.
        Brush::Linear { stops, .. }
        | Brush::Radial { stops, .. }
        | Brush::Elliptical { stops, .. }
        | Brush::Conic { stops, .. }
            if stops.is_empty() =>
        {
            ctx.set_paint(color(remedy_ui_core::Color::TRANSPARENT));
        }
        Brush::Linear { start, end, stops: s } => ctx.set_paint(peniko::Gradient {
            kind: peniko::LinearGradientPosition { start: kpoint(*start), end: kpoint(*end) }.into(),
            stops: stops(s).as_slice().into(),
            extend: Extend::Pad,
            ..Default::default()
        }),
        Brush::Radial { center, radius, stops: s } => ctx.set_paint(peniko::Gradient {
            kind: peniko::RadialGradientPosition {
                start_center: kpoint(*center),
                start_radius: 0.0,
                end_center: kpoint(*center),
                // No radius (zero, negative, not a number) is a hair-wide one, as for an
                // ellipse below; an endless one is one no target reaches the edge of.
                end_radius: if radius.is_nan() { 1e-3 } else { radius.clamp(1e-3, 1.0e9) },
            }
            .into(),
            stops: stops(s).as_slice().into(),
            extend: Extend::Pad,
            ..Default::default()
        }),
        Brush::Elliptical { center, radii, stops: s } => {
            // A unit circle stretched by the paint transform: the same in vello_cpu and vello_gpu.
            ctx.set_paint(peniko::Gradient {
                kind: peniko::RadialGradientPosition {
                    start_center: kurbo::Point::ZERO,
                    start_radius: 0.0,
                    end_center: kurbo::Point::ZERO,
                    end_radius: 1.0,
                }
                .into(),
                stops: stops(s).as_slice().into(),
                extend: Extend::Pad,
                ..Default::default()
            });
            // A flat ellipse has no inverse; a hair-thin one draws as CSS's degenerate case does.
            let (rx, ry) = (f64::from(radii.x.abs().max(1e-3)), f64::from(radii.y.abs().max(1e-3)));
            ctx.set_paint_transform(
                kurbo::Affine::translate((f64::from(center.x), f64::from(center.y)))
                    * kurbo::Affine::scale_non_uniform(rx, ry),
            );
        }
        Brush::Conic { center, start_angle, stops: s } => {
            // A full turn from 0, turned into place: vello measures angles in 0..2π, so a sweep
            // starting at a negative angle would lose the part before 0.
            ctx.set_paint(peniko::Gradient {
                kind: peniko::SweepGradientPosition {
                    center: kurbo::Point::ZERO,
                    start_angle: 0.0,
                    end_angle: std::f32::consts::TAU,
                }
                .into(),
                stops: stops(s).as_slice().into(),
                extend: Extend::Pad,
                ..Default::default()
            });
            ctx.set_paint_transform(
                kurbo::Affine::translate((f64::from(center.x), f64::from(center.y)))
                    * kurbo::Affine::rotate(f64::from(*start_angle)),
            );
        }
    }
}

/// The shortest dash pattern (the sum of its lengths, in the stroke's units) drawn dashed.
const MIN_DASH_PERIOD: f64 = 1e-3;

fn kstroke(s: &Stroke) -> kurbo::Stroke {
    let mut k = kurbo::Stroke::new(f64::from(s.width))
        .with_caps(match s.cap {
            StrokeCap::Butt => kurbo::Cap::Butt,
            StrokeCap::Round => kurbo::Cap::Round,
            StrokeCap::Square => kurbo::Cap::Square,
        })
        .with_join(match s.join {
            StrokeJoin::Miter => kurbo::Join::Miter,
            StrokeJoin::Round => kurbo::Join::Round,
            StrokeJoin::Bevel => kurbo::Join::Bevel,
        });
    // kurbo walks a path dash by dash: a negative or NaN length, or a pattern with no length
    // to speak of, never reaches the path's end. Such a stroke is drawn solid.
    let dashable = s.dashes.iter().all(|d| d.is_finite() && *d >= 0.0)
        && s.dashes.iter().map(|d| f64::from(*d)).sum::<f64>() >= MIN_DASH_PERIOD;
    if dashable {
        k = k.with_dashes(0.0, s.dashes.iter().map(|d| f64::from(*d)));
    }
    k
}

/// A video stream the painter has drawn.
struct VideoEntry {
    /// Its latest frame.
    id: u64,
    /// That frame's bytes; when nothing holds them the stream is gone.
    data: std::sync::Weak<[u8]>,
    /// The frame converted on the CPU, when the surface did not convert it.
    pixmap: Option<Arc<Pixmap>>,
}

/// Draws a GPU texture where the surface holds one (the GPU renderer); a surface without
/// textures (the CPU renderer) draws nothing for it.
fn texture_item<S: Surface>(ctx: &mut S, texture: &ExternalTexture, rect: Rect, radii: CornerRadii) {
    let Some(source) = ctx.texture_source(texture) else { return };
    ctx.set_paint(vello_cpu::Image {
        image: source,
        sampler: ImageSampler { quality: ImageQuality::Medium, ..Default::default() },
    });
    let sx = f64::from(rect.width()) / f64::from(texture.width.max(1));
    let sy = f64::from(rect.height()) / f64::from(texture.height.max(1));
    ctx.set_paint_transform(
        kurbo::Affine::translate((f64::from(rect.min.x), f64::from(rect.min.y)))
            * kurbo::Affine::scale_non_uniform(sx, sy),
    );
    ctx.fill_path(&rounded(rect, radii));
}

/// The vello filter for a display-list filter already bounded for drawing (by
/// [`FilterBudget::limit`]), or `None` when it changes nothing.
pub(crate) fn vello_filter(f: &crate::paint::Filter) -> Option<vello_cpu::filter_effects::Filter> {
    use vello_cpu::filter_effects::{EdgeMode, Filter, FilterPrimitive};
    let sigma = f.std_dev();
    let primitive = match f {
        crate::paint::Filter::Blur { .. } if sigma == 0.0 => return None,
        crate::paint::Filter::Blur { .. } => FilterPrimitive::GaussianBlur {
            std_deviation_x: sigma,
            std_deviation_y: sigma,
            edge_mode: EdgeMode::None,
        },
        crate::paint::Filter::DropShadow { offset, color: c, .. } => FilterPrimitive::DropShadow {
            dx: if offset.x.is_finite() { offset.x } else { 0.0 },
            dy: if offset.y.is_finite() { offset.y } else { 0.0 },
            std_deviation: sigma,
            color: color(*c),
            edge_mode: EdgeMode::None,
        },
        // vello runs no colour matrices (its CPU filter graph panics on them): matrix groups
        // are pictured and filtered by RemedyUI (`matrix.rs`), never handed to vello.
        crate::paint::Filter::ColorMatrix { .. } => return None,
    };
    Some(Filter::from_primitive(primitive))
}

/// The filter a backdrop of standard deviation `blur` draws its glass with, or `None` for no
/// blur, when no filter is around it. Both compositors use the same bound, so they blur
/// alike. `scale` is how much the glass's transform scales lengths (the blur is bounded by
/// [`PaintLimits::filter_std_dev`](crate::paint::PaintLimits::filter_std_dev); inside
/// filters, by what they leave: see [`FilterBudget`]).
pub fn backdrop_filter(blur: f32, scale: f32) -> Option<vello_cpu::filter_effects::Filter> {
    layer_filter(&crate::paint::Filter::Blur { radius: blur }, scale)
}

/// The vello filter a display-list filter is drawn with when no filter is around it, or
/// `None` when it changes nothing. Both compositors use the same bound, so they filter alike.
/// `scale` is how much the layer's transform scales lengths (inside filters, the bound is
/// what they leave: see [`FilterBudget`]).
pub fn layer_filter(f: &crate::paint::Filter, scale: f32) -> Option<vello_cpu::filter_effects::Filter> {
    vello_filter(&FilterBudget::full().limit(f, scale).0)
}

/// How far, in device pixels, filter `f` (already bounded for drawing) pushed under transform
/// `t` carries drawing.
fn filter_reach(f: &crate::paint::Filter, t: Affine) -> f32 {
    let k = t.scale_factor();
    let off = match f {
        crate::paint::Filter::DropShadow { offset, .. } => offset.x.abs().max(offset.y.abs()),
        crate::paint::Filter::Blur { .. } | crate::paint::Filter::ColorMatrix { .. } => 0.0,
    };
    let r = ((f.std_dev() * 3.0 + if off.is_finite() { off } else { 0.0 }) * k).ceil() + 1.0;
    if r.is_finite() { r } else { 0.0 }
}

fn grow(r: Rect, by: f32) -> Rect {
    Rect::new(r.min.x - by, r.min.y - by, r.max.x + by, r.max.y + by)
}

fn rgba8_len(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 {
        return None;
    }
    usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?.checked_mul(4)
}

/// Premultiplied RGBA8 pixels as a pixmap, or `None` if the sizes do not fit.
fn pixmap_from(width: u32, height: u32, rgba: Vec<u8>) -> Option<Pixmap> {
    let (w, h) = (u16::try_from(width).ok()?, u16::try_from(height).ok()?);
    if rgba.len() != rgba8_len(width, height)? {
        return None;
    }
    let mut p = Pixmap::new(w, h);
    p.data_as_u8_slice_mut().copy_from_slice(&rgba);
    Some(p)
}

fn size16(width: u32, height: u32) -> Result<(u16, u16), RenderError> {
    let w = u16::try_from(width).map_err(|_| RenderError::BadSize)?;
    let h = u16::try_from(height).map_err(|_| RenderError::BadSize)?;
    if w == 0 || h == 0 || w > RenderContext::MAX_WIDTH || h > RenderContext::MAX_HEIGHT {
        return Err(RenderError::BadSize);
    }
    Ok((w, h))
}

impl CpuRenderer {
    /// A renderer with empty caches.
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops cached glyphs and images (for memory pressure).
    pub fn clear_caches(&mut self) {
        self.painter.clear_caches();
        let _ = self.painter.take_evicted();
    }

    /// How many app images are cached (images the app dropped are freed on the next draw).
    pub fn cached_images(&self) -> usize {
        self.painter.cached_images()
    }

    /// Renders `list` at `scale` device pixels per logical pixel onto `background`.
    pub fn render(
        &mut self,
        list: &DisplayList,
        width: u32,
        height: u32,
        scale: f32,
        background: Color,
    ) -> Result<Frame, RenderError> {
        self.render_with(list, width, height, Affine::scale(scale, scale), background)
    }

    /// Renders `list` through `base` (list space to device pixels) onto `background`, which
    /// may be transparent (for tiles and snapshots).
    pub fn render_with(
        &mut self,
        list: &DisplayList,
        width: u32,
        height: u32,
        base: Affine,
        background: Color,
    ) -> Result<Frame, RenderError> {
        let target = self.render_pixmap(list, width, height, base, background)?;
        Ok(Frame { width, height, pixels: target.data_as_u8_slice().to_vec() })
    }

    pub(crate) fn render_pixmap(
        &mut self,
        list: &DisplayList,
        width: u32,
        height: u32,
        base: Affine,
        background: Color,
    ) -> Result<Pixmap, RenderError> {
        let mut target = Pixmap::new(0, 0);
        self.render_pixmap_into(list, width, height, base, background, &mut target)?;
        Ok(target)
    }

    pub(crate) fn render_pixmap_into(
        &mut self,
        list: &DisplayList,
        width: u32,
        height: u32,
        base: Affine,
        background: Color,
        target: &mut Pixmap,
    ) -> Result<(), RenderError> {
        let (w, h) = size16(width, height)?;
        // Ordinary compositor tiles are small. Flushing the worker pool for
        // each tile can cost more than drawing it on the calling thread.
        let serial = width * height <= 256 * 256 || has_filters(list.items());
        let mut ctx = self.ctx.take(w, h, serial);
        if background != Color::TRANSPARENT {
            ctx.set_paint(color(background));
            ctx.fill_rect(&kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h)));
        }
        let area = Rect::new(0.0, 0.0, f32::from(w), f32::from(h));
        self.painter.draw_within(&mut ctx, list, base, Some(area));
        // Only GPU renderers have downstream caches to notify about evictions.
        self.painter.evicted.clear();
        self.painter.evicted_videos.clear();
        if ctx.filter_bounds_exceeded() {
            self.ctx.keep(ctx, serial);
            return Err(RenderError::BadSize);
        }
        ctx.flush();
        if (target.width(), target.height()) != (w, h) {
            target.resize(w, h);
        }
        let mut resources = Resources::new();
        ctx.render(target, &mut resources);
        self.ctx.keep(ctx, serial);
        Ok(())
    }
}

impl Painter {
    /// A painter with empty caches.
    pub fn new() -> Self {
        Painter {
            raster: GlyphRasterizer::new(),
            glyphs: HashMap::new(),
            glyph_bytes: 0,
            glyph_budget: GLYPH_CACHE_BYTES,
            draws: 0,
            images: HashMap::new(),
            evicted: Vec::new(),
            videos: HashMap::new(),
            evicted_videos: Vec::new(),
            next_glyph: 0,
            matrices: matrix::Budget::default(),
            mips: HashMap::new(),
        }
    }

    /// Drops cached images the app no longer holds. Runs at the start of every draw.
    fn sweep_images(&mut self) {
        // An image's levels go with it; their own cache entries follow in the sweep below,
        // so a renderer frees what it uploaded for them.
        self.mips.retain(|_, (source, _)| source.strong_count() > 0);
        let before = self.images.len();
        let evicted = &mut self.evicted;
        self.images.retain(|id, (source, _)| {
            let live = source.strong_count() > 0;
            if !live {
                evicted.push(*id);
            }
            live
        });
        debug_assert!(self.images.len() + self.evicted.len() >= before);
        let gone = &mut self.evicted_videos;
        self.videos.retain(|stream, v| {
            let live = v.data.strong_count() > 0;
            if !live {
                gone.push(*stream);
            }
            live
        });
    }

    /// Video streams whose frames are all gone since the last call, so a renderer can free
    /// what it keeps for them.
    pub fn take_evicted_videos(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.evicted_videos)
    }

    /// The ids of images dropped from the cache since the last call, so a renderer can free
    /// what it uploaded for them.
    pub fn take_evicted(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.evicted)
    }

    /// How many app images are cached.
    pub fn cached_images(&self) -> usize {
        self.images.len()
    }

    /// Over its budget, the glyph cache keeps only what this draw and the one before it use:
    /// glyphs a turning or zooming text left behind go, what is on screen stays.
    fn sweep_glyphs(&mut self) {
        self.draws += 1;
        if self.glyph_bytes <= self.glyph_budget {
            return;
        }
        let oldest = self.draws.saturating_sub(1);
        self.glyphs.retain(|_, (used, _)| *used >= oldest);
        self.glyph_bytes = self.glyphs.values().map(|(_, g)| glyph_cost(g)).sum();
    }

    /// Drops cached glyphs and images (for memory pressure).
    pub fn clear_caches(&mut self) {
        self.glyphs.clear();
        self.glyph_bytes = 0;
        self.evicted.extend(self.images.keys().copied());
        self.images.clear();
        self.mips.clear();
        self.raster.clear();
    }

    /// Draws `list` onto `s` through `base` (list space to device pixels).
    pub fn draw<S: Surface>(&mut self, s: &mut S, list: &DisplayList, base: Affine) {
        self.draw_within(s, list, base, None);
    }

    /// Draws `list` onto `s` through `base`, skipping items that fall wholly outside `area`
    /// (device pixels; the target's size). A compositor tile draws only what crosses it, and
    /// what a filter can carry into it from around it.
    pub fn draw_within<S: Surface>(
        &mut self,
        s: &mut S,
        list: &DisplayList,
        base: Affine,
        area: Option<Rect>,
    ) {
        self.sweep_images();
        self.sweep_glyphs();
        self.matrices = matrix::Budget::default();
        let budget = FilterBudget::of(&self.matrices.limits);
        // Groups the list leaves open are closed: a list is drawn as a whole, balanced.
        self.draw_items(s, list.items(), base, area, 0, 0, budget, true);
        s.set_transform(kurbo::Affine::IDENTITY);
        s.reset_paint_transform();
    }

    /// Draws `inner` (a colour-matrix group's run, through `t`) into its picture `sub`: `size`
    /// pixels with its corner at `origin` of the surface around it.
    #[allow(clippy::too_many_arguments)]
    fn draw_picture<S: Surface>(
        &mut self,
        sub: &mut S,
        inner: &[Item],
        t: Affine,
        origin: [i32; 2],
        [w, h]: [u16; 2],
        groups: usize,
        left: FilterBudget,
    ) {
        let shift = Affine::translate(remedy_ui_core::Vec2::new(-(origin[0] as f32), -(origin[1] as f32)));
        let area = Rect::new(0.0, 0.0, f32::from(w), f32::from(h));
        // The picture is a surface of its own: its layers start from none.
        self.draw_items(sub, inner, t.then(shift), Some(area), groups + 1, 0, left, true);
    }

    /// Draws `items` through `base`. `outer_groups` is how many opacity, blend or filter
    /// groups are open around them (LCD text inside one falls back to grayscale), and
    /// `depth` how many surface layers, and `budget` what the filters around them leave the
    /// filters inside. With `close`, groups the items leave open are closed at the end (a
    /// backdrop's replay). At most [`PaintLimits::group_depth`](crate::paint::PaintLimits::group_depth) layers are open at once: a push past it
    /// opens none, and its pop closes none.
    #[allow(clippy::too_many_arguments)]
    fn draw_items<S: Surface>(
        &mut self,
        s: &mut S,
        items: &[Item],
        base: Affine,
        area: Option<Rect>,
        outer_groups: usize,
        depth: usize,
        budget: FilterBudget,
        close: bool,
    ) {
        let scale = base.scale_factor();
        let mut transforms = vec![base];
        // Open opacity/blend/filter groups: LCD text inside one falls back to grayscale.
        let mut groups = outer_groups;
        // The culling area: inside a filter group, grown by what the filter carries in.
        // With each, what the filter groups open around it leave the filters inside them.
        let mut areas = vec![(area, budget)];
        // The pushes open (clips and groups), innermost last: whether each opened a surface
        // layer (false past the group depth bound), so its pop closes one only if it did.
        let mut open: Vec<bool> = Vec::new();
        // Surface layers open, around the items and among them.
        let mut layers = depth;
        // Backdrop roots: where the innermost open group's content starts, and the transform
        // it starts under.
        let mut roots: Vec<(usize, Affine)> = vec![(0, base)];
        // Items before this were drawn together (a clipped image or a colour-matrix group).
        let mut resume = 0usize;
        for (i, item) in items.iter().enumerate() {
            if i < resume {
                continue;
            }
            let t = transforms.last().copied().unwrap_or(base);
            let (cull, left) = areas.last().copied().unwrap_or((area, budget));
            if layers < self.matrices.limits.group_depth
                && let [
                    Item::PushClip { rect: clip, radii: clip_radii },
                    Item::Image { image, rect, radii, sampling },
                    Item::PopClip,
                    ..,
                ] = items.get(i..).unwrap_or_default()
                && *clip_radii == CornerRadii::ZERO
                && *radii == CornerRadii::ZERO
                && pixel_aligned_clip(*clip, *rect, t)
            {
                resume = i + 3;
                if cull.is_some_and(|area| t.apply_rect(*clip).intersect(area).is_none_or(|r| r.is_empty())) {
                    continue;
                }
                s.set_transform(kaffine(t));
                s.reset_paint_transform();
                self.image(s, image, (*rect, *radii), *sampling, t, *clip);
                continue;
            }
            // Culling is conservative: transformed bounds are boxes around the item.
            if let (Some(area), Some(b)) = (cull, item.bounds())
                && t.apply_rect(b).intersect(area).is_none_or(|r| r.is_empty())
            {
                continue;
            }
            s.set_transform(kaffine(t));
            s.reset_paint_transform();
            match item {
                Item::FillRect { rect, radii, brush } => {
                    set_brush(s, brush);
                    if *radii == CornerRadii::ZERO {
                        s.fill_rect(&krect(*rect));
                    } else {
                        s.fill_path(&rounded(*rect, *radii));
                    }
                }
                Item::Border { rect, radii, width, color: c } => {
                    let inner = rect.deflate(remedy_ui_core::Insets::all(*width));
                    let r = radii.fit(rect.size());
                    let inner_r = CornerRadii {
                        top_start: (r.top_start - width).max(0.0),
                        top_end: (r.top_end - width).max(0.0),
                        bottom_end: (r.bottom_end - width).max(0.0),
                        bottom_start: (r.bottom_start - width).max(0.0),
                    };
                    let mut p = rounded(*rect, *radii);
                    p.extend(rounded(inner, inner_r));
                    s.set_fill_rule(peniko::Fill::EvenOdd);
                    s.set_paint(color(*c));
                    s.fill_path(&p);
                    s.set_fill_rule(peniko::Fill::NonZero);
                }
                Item::Shadow { color: c, .. } => {
                    let Some(shape) = item.shadow_shape() else { continue };
                    s.set_paint(color(*c));
                    if let Some(radius) = shape.uniform_radius() {
                        s.fill_blurred_rounded_rect(&krect(shape.rect), radius, shape.std_dev);
                    } else {
                        let path = rounded(shape.rect, shape.radii);
                        let blur = crate::paint::Filter::Blur { radius: shape.std_dev };
                        let (blur, _) = left.limit(&blur, t.scale_factor());
                        if layers < self.matrices.limits.group_depth
                            && let Some(filter) = vello_filter(&blur)
                        {
                            s.push_filter_layer(filter);
                            s.fill_path(&path);
                            s.pop_layer();
                        } else {
                            s.fill_path(&path);
                        }
                    }
                }
                Item::FillPath { path, brush, even_odd } => {
                    set_brush(s, brush);
                    s.set_fill_rule(if *even_odd { peniko::Fill::EvenOdd } else { peniko::Fill::NonZero });
                    s.fill_path(&bezpath(path));
                    s.set_fill_rule(peniko::Fill::NonZero);
                }
                Item::StrokePath { path, stroke, brush } => {
                    set_brush(s, brush);
                    s.set_stroke(kstroke(stroke));
                    s.stroke_path(&bezpath(path));
                }
                Item::Glyphs(run) => self.glyph_run(s, run, t, scale, groups == 0),
                Item::Image { image, rect, radii, sampling } => {
                    self.image(s, image, (*rect, *radii), *sampling, t, *rect)
                }
                Item::Video { frame, rect, radii } => self.video(s, frame, *rect, *radii),
                Item::Texture { texture, rect, radii } => texture_item(s, texture, *rect, *radii),
                // Past the depth bound a push opens nothing (it is remembered, so its pop
                // closes nothing): what it holds is drawn into the group around it.
                Item::PushClip { .. } | Item::PushLayer { .. } | Item::PushFilter(_)
                    if layers >= self.matrices.limits.group_depth =>
                {
                    open.push(false);
                }
                Item::PushClip { rect, radii } => {
                    s.push_clip_layer(&rounded(*rect, *radii));
                    open.push(true);
                    layers += 1;
                }
                // A pop with nothing open (a list with one pop too many) is skipped: the
                // surface's own layers are not the list's to close.
                Item::PopClip | Item::PopLayer | Item::PopFilter if open.is_empty() => {}
                // The pop of a push that opened nothing.
                Item::PopClip | Item::PopLayer | Item::PopFilter if open.last() == Some(&false) => {
                    open.pop();
                }
                Item::PopClip => {
                    s.pop_layer();
                    open.pop();
                    layers -= 1;
                }
                Item::PopLayer | Item::PopFilter => {
                    groups = groups.saturating_sub(1);
                    s.pop_layer();
                    open.pop();
                    layers -= 1;
                    if roots.len() > 1 {
                        roots.pop();
                    }
                    if matches!(item, Item::PopFilter) && areas.len() > 1 {
                        areas.pop();
                    }
                }
                Item::PushLayer { opacity, blend } => {
                    groups += 1;
                    let mode = match blend {
                        Blend::Normal => peniko::BlendMode::default(),
                        Blend::Multiply => peniko::BlendMode::from(peniko::Mix::Multiply),
                        Blend::Screen => peniko::BlendMode::from(peniko::Mix::Screen),
                        Blend::Plus => peniko::BlendMode::new(peniko::Mix::Normal, peniko::Compose::Plus),
                    };
                    s.push_group(mode, *opacity);
                    open.push(true);
                    layers += 1;
                    roots.push((i + 1, t));
                }
                Item::PushFilter(crate::paint::Filter::ColorMatrix { matrix })
                    if let Some(m) = self.matrices.admit(matrix) =>
                {
                    let end = matrix::group_end(items, i);
                    let inner = items.get(i + 1..end).unwrap_or(&[]);
                    let (sw, sh) = s.size();
                    let target = Rect::new(0.0, 0.0, f32::from(sw), f32::from(sh));
                    // Pictured as far as it is culled: inside a filter, past the surface's edges as
                    // far as the filter reads, so a blur around it reads the same picture in every
                    // tile (cut at the surface, a tile's edge would blur against nothing).
                    let drawn = matrix::drawn_box(inner, t, cull.unwrap_or(target));
                    let Some((origin, size)) = drawn.and_then(matrix::picture_at) else {
                        // Nothing of it shows here.
                        resume = end + 1;
                        continue;
                    };
                    self.matrices.depth += 1;
                    self.matrices.drawn += 1;
                    let ok = match matrix::inside(origin, size, s.size()) {
                        Some(rect) => s.color_matrix_group(rect, &m, &mut |sub| {
                            self.draw_picture(sub, inner, t, origin, size, groups, left);
                        }),
                        None => {
                            s.color_matrix_group_at(origin, size, &m, &mut |sub| {
                                self.draw_picture(sub, inner, t, origin, size, groups, left);
                            }) || {
                                // A surface that pictures nothing past its edges: what lies on it.
                                match drawn.and_then(|d| matrix::picture_rect(d, s.size())) {
                                    Some([x, y, w, h]) => {
                                        s.color_matrix_group([x, y, w, h], &m, &mut |sub| {
                                            let at = [i32::from(x), i32::from(y)];
                                            self.draw_picture(sub, inner, t, at, [w, h], groups, left);
                                        })
                                    }
                                    None => true,
                                }
                            }
                        }
                    };
                    self.matrices.depth -= 1;
                    if ok {
                        resume = end + 1;
                    } else {
                        // Drawn as a plain group, closed by its pop as any other.
                        groups += 1;
                        s.push_group(peniko::BlendMode::default(), 1.0);
                        open.push(true);
                        layers += 1;
                        roots.push((i + 1, t));
                        areas.push((cull, left));
                    }
                }
                Item::PushFilter(f) => {
                    groups += 1;
                    // Bounded with the filters around it: see `FilterBudget`.
                    let (f, inside) = left.limit(f, t.scale_factor());
                    match vello_filter(&f) {
                        Some(vf) => s.push_filter_layer(vf),
                        None => s.push_group(peniko::BlendMode::default(), 1.0),
                    }
                    open.push(true);
                    layers += 1;
                    roots.push((i + 1, t));
                    // What the group draws around the area can reach into it.
                    let reach = filter_reach(&f, t);
                    areas.push((cull.map(|a| grow(a, reach)), inside));
                }
                Item::Backdrop { rect, radii, blur } => {
                    let sigma = if blur.is_finite() { blur.max(0.0) } else { 0.0 };
                    let Some(&(start, root_t)) = roots.last() else { continue };
                    // Glass needs two layers of its own, and replays what is under it inside
                    // them: past the depth bound, or past the glass budget (each pane draws again
                    // what is under it, glass included), it is not drawn.
                    if (sigma == 0.0 && start == i)
                        || layers + 2 > self.matrices.limits.group_depth
                        || !self.matrices.admit_glass()
                    {
                        continue;
                    }
                    s.push_clip_layer(&rounded(*rect, *radii));
                    let f = crate::paint::Filter::Blur { radius: sigma };
                    // What is under the glass is drawn inside its blur, and inside the
                    // filters around it.
                    let (f, inside) = left.limit(&f, t.scale_factor());
                    match vello_filter(&f) {
                        Some(vf) => s.push_filter_layer(vf),
                        None => s.push_group(peniko::BlendMode::default(), 1.0),
                    }
                    // What lies under the glass, drawn again from the backdrop root, blurred.
                    let reach = filter_reach(&f, t);
                    let under = cull.map(|a| grow(a, reach));
                    if let Some(prefix) = items.get(start..i) {
                        self.matrices.glass_depth += 1;
                        self.draw_items(s, prefix, root_t, under, groups + 1, layers + 2, inside, true);
                        self.matrices.glass_depth -= 1;
                    }
                    s.set_transform(kaffine(t));
                    s.pop_layer();
                    s.pop_layer();
                }
                Item::PushTransform(a) => transforms.push(a.then(t)),
                Item::PopTransform => {
                    if transforms.len() > 1 {
                        transforms.pop();
                    }
                }
            }
        }
        if close {
            for _ in open.into_iter().filter(|&opened| opened) {
                s.pop_layer();
            }
        }
    }

    fn image<S: Surface>(
        &mut self,
        ctx: &mut S,
        image: &Image,
        (rect, radii): (Rect, CornerRadii),
        sampling: Sampling,
        transform: Affine,
        fill: Rect,
    ) {
        // Drawn smoothly at less than half its size: from the mipmap level drawn at more
        // than half its own.
        let level = (sampling == Sampling::Linear)
            .then(|| {
                let [a, b, c, d, ..] = transform.0;
                let sx = a.hypot(b) * rect.width().abs() / image.width.max(1) as f32;
                let sy = c.hypot(d) * rect.height().abs() / image.height.max(1) as f32;
                mip::level_for(sx.max(sy), mip::level_count(image.width, image.height))
            })
            .filter(|k| *k > 0)
            .and_then(|k| {
                let (_, levels) = self
                    .mips
                    .entry(image.id)
                    .or_insert_with(|| (Arc::downgrade(&image.pixels), mip::Levels::default()));
                levels.get(image, k)
            });
        let image = level.as_ref().unwrap_or(image);
        let pix = match self.images.get(&image.id) {
            Some((_, p)) => p.clone(),
            None => {
                let Some(p) = pixmap_from(image.width, image.height, image.pixels.to_vec()) else { return };
                let p = Arc::new(p);
                self.images.insert(image.id, (Arc::downgrade(&image.pixels), p.clone()));
                p
            }
        };
        let sx = f64::from(rect.width()) / f64::from(image.width.max(1));
        let sy = f64::from(rect.height()) / f64::from(image.height.max(1));
        let linear = sampling == Sampling::Linear;
        let Some(source) = ctx.image_source(ImageKey::Image(image.id), &pix, linear) else { return };
        ctx.set_paint(vello_cpu::Image {
            image: source,
            sampler: ImageSampler {
                quality: match sampling {
                    Sampling::Linear => ImageQuality::Medium,
                    Sampling::Nearest => ImageQuality::Low,
                },
                ..Default::default()
            },
        });
        ctx.set_paint_transform(
            kurbo::Affine::translate((f64::from(rect.min.x), f64::from(rect.min.y)))
                * kurbo::Affine::scale_non_uniform(sx, sy),
        );
        if radii == CornerRadii::ZERO {
            ctx.fill_rect(&krect(fill));
        } else {
            ctx.fill_path(&rounded(rect, radii));
        }
    }

    /// Draws a video frame: converted by the surface when it can, else here (once per frame).
    fn video<S: Surface>(&mut self, ctx: &mut S, frame: &VideoFrame, rect: Rect, radii: CornerRadii) {
        if !frame.is_valid() {
            return;
        }
        let entry = self.videos.entry(frame.stream).or_insert_with(|| VideoEntry {
            id: frame.id,
            data: Arc::downgrade(&frame.data),
            pixmap: None,
        });
        if entry.id != frame.id {
            *entry = VideoEntry { id: frame.id, data: Arc::downgrade(&frame.data), pixmap: None };
        }
        let source = match ctx.video_source(frame) {
            Some(s) => s,
            None => {
                let pix = match &entry.pixmap {
                    Some(p) => p.clone(),
                    None => {
                        let Some(p) =
                            frame.to_rgba().and_then(|rgba| pixmap_from(frame.width, frame.height, rgba))
                        else {
                            return;
                        };
                        let p = Arc::new(p);
                        entry.pixmap = Some(p.clone());
                        p
                    }
                };
                let Some(s) = ctx.image_source(ImageKey::Video(frame.stream, frame.id), &pix, true) else {
                    return;
                };
                s
            }
        };
        ctx.set_paint(vello_cpu::Image {
            image: source,
            sampler: ImageSampler { quality: ImageQuality::Medium, ..Default::default() },
        });
        let sx = f64::from(rect.width()) / f64::from(frame.width.max(1));
        let sy = f64::from(rect.height()) / f64::from(frame.height.max(1));
        ctx.set_paint_transform(
            kurbo::Affine::translate((f64::from(rect.min.x), f64::from(rect.min.y)))
                * kurbo::Affine::scale_non_uniform(sx, sy),
        );
        ctx.fill_path(&rounded(rect, radii));
    }

    /// Draws a glyph run. Grayscale runs draw each glyph's coverage as an alpha mask tinted
    /// with the run's color. LCD runs (axis-aligned, outside opacity and blend groups) blend
    /// each color channel with its own subpixel coverage `c` (times the color's alpha `a`) in
    /// two passes, exact over opaque pixels: a multiply pass with premultiplied
    /// `(m - c, alpha m)` (`m` the largest channel coverage) leaves `dst * (1 - c·a)`, then an
    /// additive pass of `(c, alpha m)` tinted by the color adds `color * c·a`. Images are valid
    /// premultiplied data (GPU pipelines rely on it). Coverage images are tinted at draw time
    /// and cached by tone when light hinting is used. Like every platform's subpixel text, LCD is for
    /// text over opaque content: over transparent pixels the result stays valid but its edges
    /// come out slightly too opaque.
    fn glyph_run<S: Surface>(&mut self, ctx: &mut S, run: &GlyphRun, t: Affine, scale: f32, flat: bool) {
        let [a, b, c, d, _, _] = t.0;
        let device_scale = ((a * a + b * b).sqrt() + (c * c + d * d).sqrt()) / 2.0;
        let px_size = run.size * if device_scale > 0.0 { device_scale } else { scale };
        // Bitmaps cached upright at one size only fit a plain uniform scale (and a move);
        // anything else is rasterized through the transform itself, in grayscale.
        let upright = b == 0.0 && c == 0.0 && a == d && a > 0.0;
        let lcd = match run.antialias {
            Antialias::Lcd { bgr } if upright && flat => Some(bgr),
            _ => None,
        };
        ctx.set_transform(kurbo::Affine::IDENTITY);
        let [r, g, bl, al] = [run.color.r, run.color.g, run.color.b, run.color.a];
        // Tint colors are unpremultiplied: (1, 1, 1, a) scales a premultiplied image by a.
        let alpha_tint = vello_cpu::Tint {
            color: AlphaColor::new([1.0, 1.0, 1.0, al]),
            mode: vello_cpu::TintMode::Multiply,
        };
        let color_tint =
            vello_cpu::Tint { color: AlphaColor::new([r, g, bl, al]), mode: vello_cpu::TintMode::Multiply };
        let mask_tint = vello_cpu::Tint { color: color(run.color), mode: vello_cpu::TintMode::AlphaMask };
        let hinting = if upright { run.hinting } else { Hinting::None };
        let tone = tone([r, g, bl], hinting);
        for (id, origin) in &run.glyphs {
            let dev = t.apply(*origin);
            let color_glyph = GlyphRasterizer::is_color_glyph(&run.font, *id);
            let bin = if color_glyph { 0 } else { subpixel_bin(dev.x, hinting) };
            let bins = f32::from(remedy_ui_text::SUBPIXEL_BINS);
            let turn = (!upright && !color_glyph).then(|| {
                let q = |v: f32| (v * 4096.0).round() as i32;
                let ybin = ((dev.y - dev.y.floor()) * bins).floor().clamp(0.0, bins - 1.0) as u8;
                ([q(a), q(b), q(c), q(d)], ybin)
            });
            // Color glyphs skip LCD; their cache key includes the run color when the glyph
            // may use the foreground palette entry.
            let lcd = if color_glyph { None } else { lcd };
            let fg = if color_glyph {
                let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
                q(r) << 24 | q(g) << 16 | q(bl) << 8 | q(al)
            } else {
                u32::from(tone)
            };
            let key = GlyphKey {
                font: run.font.id(),
                face: run.font.index(),
                glyph: *id,
                size_64: size_64(px_size),
                bin,
                hinting,
                lcd,
                turn,
                fg,
            };
            if !self.glyphs.contains_key(&key) {
                let aa = lcd.map_or(Antialias::Grayscale, |bgr| Antialias::Lcd { bgr });
                let img = match turn {
                    // The run's size in logical pixels, mapped by the whole linear part.
                    Some((_, ybin)) => self.raster.rasterize_transformed_foreground(
                        &run.font,
                        *id,
                        run.size,
                        [a, b, c, d],
                        (f32::from(bin) / bins, f32::from(ybin) / bins),
                        run.color,
                    ),
                    None if color_glyph && !upright => self.raster.rasterize_transformed_foreground(
                        &run.font,
                        *id,
                        run.size,
                        [a, b, c, d],
                        (dev.x - dev.x.floor(), dev.y - dev.y.floor()),
                        run.color,
                    ),
                    None => {
                        self.raster.rasterize_foreground(&run.font, *id, px_size, bin, hinting, aa, run.color)
                    }
                };
                let img = img.map(|mut g| {
                    tone_coverage(&mut g, tone);
                    g
                });
                let id = self.next_glyph;
                self.next_glyph += 2;
                let cached = img.and_then(|g| {
                    if g.is_color() {
                        pixmap_from(g.width, g.height, g.data).map(|p| CachedGlyph {
                            id,
                            color_pass: None,
                            image: Arc::new(p),
                            left: g.left,
                            top: g.top,
                            color: true,
                        })
                    } else if lcd.is_some() {
                        let px = g.data.as_chunks::<3>().0;
                        let multiply: Vec<u8> = px
                            .iter()
                            .flat_map(|&[cr, cg, cb]| {
                                let m = cr.max(cg).max(cb);
                                [m - cr, m - cg, m - cb, m]
                            })
                            .collect();
                        let add: Vec<u8> =
                            px.iter().flat_map(|&[cr, cg, cb]| [cr, cg, cb, cr.max(cg).max(cb)]).collect();
                        let first = pixmap_from(g.width, g.height, multiply)?;
                        let second = pixmap_from(g.width, g.height, add)?;
                        Some(CachedGlyph {
                            id,
                            color_pass: Some((id + 1, Arc::new(second))),
                            image: Arc::new(first),
                            left: g.left,
                            top: g.top,
                            color: false,
                        })
                    } else {
                        let rgba: Vec<u8> = g.data.iter().flat_map(|&v| [v, v, v, v]).collect();
                        pixmap_from(g.width, g.height, rgba).map(|p| CachedGlyph {
                            id,
                            color_pass: None,
                            image: Arc::new(p),
                            left: g.left,
                            top: g.top,
                            color: false,
                        })
                    }
                });
                self.glyph_bytes = self.glyph_bytes.saturating_add(glyph_cost(&cached));
                self.glyphs.insert(key, (self.draws, cached));
            }
            let draws = self.draws;
            let Some((used, glyph)) = self.glyphs.get_mut(&key) else { continue };
            *used = draws;
            let Some(gl) = glyph.as_ref() else { continue };
            // Saturating: an origin far outside any target must not overflow.
            let x = (dev.x.floor() as i32).saturating_add(gl.left) as f64;
            // A turned glyph's image already holds the origin's vertical fraction.
            let base_y =
                if turn.is_some() || (color_glyph && !upright) { dev.y.floor() } else { dev.y.round() };
            let y = (base_y as i32).saturating_sub(gl.top) as f64;
            let rect =
                kurbo::Rect::new(x, y, x + f64::from(gl.image.width()), y + f64::from(gl.image.height()));
            let sampler = ImageSampler { quality: ImageQuality::Low, ..Default::default() };
            let draw = |ctx: &mut S, key: ImageKey, image: &Arc<Pixmap>, tint, blend| {
                let Some(source) = ctx.image_source(key, image, false) else { return };
                ctx.set_tint(Some(tint));
                ctx.set_blend_mode(blend);
                ctx.set_paint(vello_cpu::Image { image: source, sampler });
                ctx.set_paint_transform(kurbo::Affine::translate((x, y)));
                ctx.fill_rect(&rect);
            };
            match &gl.color_pass {
                Some((add_id, add)) => {
                    let multiply = peniko::BlendMode::new(peniko::Mix::Multiply, peniko::Compose::SrcOver);
                    let plus = peniko::BlendMode::new(peniko::Mix::Normal, peniko::Compose::Plus);
                    draw(ctx, ImageKey::Glyph(gl.id), &gl.image, alpha_tint, multiply);
                    draw(ctx, ImageKey::Glyph(*add_id), add, color_tint, plus);
                }
                None if gl.color => {
                    draw(ctx, ImageKey::Glyph(gl.id), &gl.image, alpha_tint, peniko::BlendMode::default())
                }
                None => draw(ctx, ImageKey::Glyph(gl.id), &gl.image, mask_tint, peniko::BlendMode::default()),
            }
        }
        ctx.set_blend_mode(peniko::BlendMode::default());
        ctx.set_tint(None);
        ctx.reset_paint_transform();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::Stop;

    #[test]
    fn cpu_renderer_discards_image_and_video_eviction_notifications() {
        use crate::paint::{PixelFormat, Plane, YuvMatrix};

        let mut renderer = CpuRenderer::new();
        let rect = Rect::new(0.0, 0.0, 1.0, 1.0);
        for stream in 1..=4 {
            let mut list = DisplayList::new();
            list.push(Item::Image {
                image: Image::new(1, 1, Arc::from([255u8; 4])),
                rect,
                radii: CornerRadii::ZERO,
                sampling: Sampling::Nearest,
            });
            list.push(Item::Video {
                frame: VideoFrame {
                    stream,
                    id: 1,
                    width: 1,
                    height: 1,
                    format: PixelFormat::Rgba,
                    matrix: YuvMatrix::default(),
                    full_range: true,
                    planes: [Plane { offset: 0, stride: 4 }, Plane::default(), Plane::default()],
                    data: Arc::from([255u8; 4]),
                    gpu: None,
                },
                rect,
                radii: CornerRadii::ZERO,
            });
            assert!(renderer.render(&list, 1, 1, 1.0, Color::TRANSPARENT).is_ok());
            assert_eq!(renderer.cached_images(), 1);
            assert_eq!(renderer.painter.videos.len(), 1);
            assert!(renderer.painter.evicted.is_empty());
            assert!(renderer.painter.evicted_videos.is_empty());
        }
        assert!(renderer.render(&DisplayList::new(), 1, 1, 1.0, Color::TRANSPARENT).is_ok());
        assert_eq!(renderer.cached_images(), 0);
        assert!(renderer.painter.videos.is_empty());
        assert!(renderer.painter.evicted.is_empty());
        assert!(renderer.painter.evicted_videos.is_empty());
    }

    #[test]
    fn stops_never_go_back_or_leave_the_gradient() {
        let stop = |offset| Stop { offset, color: Color::BLACK };
        let fixed: Vec<f32> = stops(&[stop(-1.0), stop(0.6), stop(f32::NAN), stop(0.2), stop(f32::INFINITY)])
            .iter()
            .map(|s| s.offset)
            .collect();
        assert_eq!(fixed, [0.0, 0.6, 0.6, 0.6, 1.0]);
    }

    #[test]
    fn smooth_text_is_spaced_evenly_and_light_text_is_not_thin() {
        let mut fonts = remedy_ui_text::FontCollection::new();
        for face in remedy_ui_fonts::all() {
            let _ = fonts.add_static(face.data);
        }
        let mut engine = remedy_ui_text::TextEngine::new(fonts);
        let mut style = remedy_ui_text::TextStyle::default();
        style.size = 13.0;
        let text = remedy_ui_text::RichText::plain("l l l l l l l l l l l l"); // apart, so no two share a column
        let p = engine.layout(&text, &style, remedy_ui_text::ParagraphOptions::default());
        // The ink of each column, 0 to 255 a pixel, whatever the colors.
        let draw = |hinting, ink: Color, paper: Color| -> Vec<f32> {
            let mut list = DisplayList::new();
            for run in p.glyph_runs() {
                list.push(Item::Glyphs(GlyphRun {
                    font: run.font,
                    size: run.size,
                    color: ink,
                    glyphs: run.glyphs.iter().map(|g| (g.id, Point::new(4.0 + g.x, 4.0 + g.y))).collect(),
                    hinting,
                    antialias: Antialias::Grayscale,
                }));
            }
            let Ok(frame) = CpuRenderer::new().render(&list, 120, 28, 1.0, paper) else { unreachable!() };
            let back = paper.r * 255.0;
            let mut columns = vec![0.0; 120];
            for row in frame.pixels.as_chunks::<{ 120 * 4 }>().0 {
                for (sum, px) in columns.iter_mut().zip(row.iter().step_by(4)) {
                    *sum += (f32::from(*px) - back).abs();
                }
            }
            columns
        };
        // The distance between the middles of neighboring strokes, at its least and most.
        let spread = |ink: &[f32]| {
            let (mut mids, mut sum, mut at) = (Vec::new(), 0.0, 0.0);
            for (x, v) in ink.iter().enumerate() {
                if *v > 0.5 {
                    sum += v;
                    at += v * x as f32;
                } else if sum > 0.0 {
                    mids.push(at / sum);
                    (sum, at) = (0.0, 0.0);
                }
            }
            assert_eq!(mids.len(), 12, "twelve strokes");
            let gaps: Vec<f32> = mids.iter().zip(mids.iter().skip(1)).map(|(a, b)| b - a).collect();
            gaps.iter().copied().fold(0.0, f32::max) - gaps.iter().copied().fold(f32::MAX, f32::min)
        };
        let light = draw(Hinting::Light, Color::WHITE, Color::BLACK);
        let dark = draw(Hinting::Light, Color::BLACK, Color::WHITE);
        let full = draw(Hinting::Full, Color::WHITE, Color::BLACK);
        // Measured on the uncorrected strokes: the correction moves a stroke's weight, not its place.
        assert!(spread(&dark) <= 0.3, "to a quarter pixel: {}", spread(&dark));
        assert!(spread(&full) >= 0.9, "whole pixels cannot: {}", spread(&full));
        let total = |v: &[f32]| v.iter().sum::<f32>();
        assert!(total(&light) > total(&dark) * 1.04, "{} against {}", total(&light), total(&dark));
        assert_eq!(full, draw(Hinting::Full, Color::WHITE, Color::BLACK), "other modes are as they were");
    }

    #[test]
    fn a_text_turning_every_frame_does_not_fill_the_glyph_cache() {
        let mut fonts = remedy_ui_text::FontCollection::new();
        for face in remedy_ui_fonts::all() {
            let _ = fonts.add_static(face.data);
        }
        let mut engine = remedy_ui_text::TextEngine::new(fonts);
        let mut style = remedy_ui_text::TextStyle::default();
        style.size = 12.0;
        let text = remedy_ui_text::RichText::plain("HHHH");
        let p = engine.layout(&text, &style, remedy_ui_text::ParagraphOptions::default());
        let mut r = CpuRenderer::new();
        // Always over budget: only what the latest draws used may stay.
        r.painter.glyph_budget = 0;
        for step in 0..6u8 {
            let mut list = DisplayList::new();
            let turn = Affine::rotate(0.1 * f32::from(step.min(4)));
            list.push(Item::PushTransform(
                turn.then(Affine::translate(remedy_ui_core::Vec2::new(20.0, 20.0))),
            ));
            for run in p.glyph_runs() {
                list.push(Item::Glyphs(GlyphRun {
                    font: run.font,
                    size: run.size,
                    color: Color::BLACK,
                    glyphs: run.glyphs.iter().map(|g| (g.id, Point::new(g.x, g.y))).collect(),
                    hinting: Hinting::None,
                    antialias: Antialias::Grayscale,
                }));
            }
            list.push(Item::PopTransform);
            assert!(r.render(&list, 64, 64, 1.0, Color::WHITE).is_ok());
            let held = r.painter.glyphs.len();
            assert!(held > 0, "what was just drawn is kept");
            // Four glyphs a draw, each its own entry at most: this draw's and the last one's.
            assert!(held <= 8, "step {step}: {held} glyphs held");
        }
        // What the cache counts is what it holds.
        let bytes: usize = r.painter.glyphs.values().map(|(_, g)| glyph_cost(g)).sum();
        assert_eq!(r.painter.glyph_bytes, bytes);
    }
}
