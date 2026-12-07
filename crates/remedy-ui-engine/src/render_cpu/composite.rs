//! Executing compositor frame plans on the CPU: raster requested tiles, keep them, and
//! composite them with clips and opacity groups.

use std::collections::HashMap;
use std::sync::Arc;

use crate::compositor::{CompositeOp, FramePlan, LayerId, TileKey};
use remedy_ui_core::{Color, Rect};
use vello_cpu::kurbo;
use vello_cpu::peniko::{ImageQuality, ImageSampler};
use vello_cpu::{ImageSource, Pixmap, PixmapMut, RenderContext, Resources};

use crate::render_cpu::record::{CompositeTarget, record_ops};
use crate::render_cpu::{CpuRenderer, Frame, RenderError, color, size16};

// Worker reset and dispatch can cost more than drawing a small patch of cached tiles.
const SMALL_COMPOSITE_PIXELS: u32 = 128 * 128;

/// Runs [`FramePlan`]s: the CPU half of the compositor. Keep one per window; it holds the
/// rastered tiles between frames.
pub struct CpuCompositor {
    renderer: CpuRenderer,
    tiles: HashMap<(LayerId, TileKey), Arc<Pixmap>>,
    last_raster: (u64, std::time::Duration),
    /// Bytes of tiles held, for tools.
    gauge: remedy_ui_core::trace::gauges::Gauge,
    /// The last composited frame and its background, for reusing undamaged pixels.
    last: Option<(Frame, Color)>,
    /// The composite's render context, kept between frames.
    ctx: crate::render_cpu::Reused,
    /// Scratch pixels for damaged rectangles, reused between presents.
    scratch: Pixmap,
    /// Device-pixel rectangles written by the last present.
    damage: Vec<Rect>,
    /// Pixels composited by the latest present.
    composited: u64,
    /// Projected layers' pictures.
    projections: crate::render_cpu::project::Kept,
}

impl std::fmt::Debug for CpuCompositor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CpuCompositor({} tiles, {:?})", self.tiles.len(), self.renderer)
    }
}

impl Default for CpuCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuCompositor {
    /// A compositor with no tiles.
    pub fn new() -> Self {
        CpuCompositor {
            renderer: CpuRenderer::new(),
            tiles: HashMap::new(),
            last_raster: (0, std::time::Duration::ZERO),
            gauge: remedy_ui_core::trace::gauges::Gauge::new("cpu tiles"),
            last: None,
            ctx: crate::render_cpu::Reused::default(),
            scratch: Pixmap::new(0, 0),
            damage: Vec::new(),
            composited: 0,
            projections: Default::default(),
        }
    }

    /// Tiles held.
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// Bytes of tile pixels held, projected layers' pictures included.
    pub fn tile_bytes(&self) -> usize {
        self.tiles.values().map(|p| p.data_as_u8_slice().len()).sum::<usize>() + self.projections.bytes()
    }

    /// Projected layers' pictures the latest present drew, and those it reused unchanged.
    pub fn projection_stats(&self) -> (u32, u32) {
        (self.projections.drawn, self.projections.reused)
    }

    /// What the latest [`present`](Self::present) rastered: pixels, and the time it took.
    /// Hand it to [`Compositor::record_raster`](crate::compositor::Compositor::record_raster)
    /// so zooms raster within the frame budget on this machine.
    pub fn last_raster(&self) -> (u64, std::time::Duration) {
        self.last_raster
    }

    /// Drops glyph and image caches; tiles are freed through the plan's `released` list.
    pub fn clear_caches(&mut self) {
        self.renderer.clear_caches();
    }

    /// Whether the retained frame needs a full redraw due to a new size, background, or missing frame.
    pub fn needs_full_redraw(&self, width: u32, height: u32, background: Color) -> bool {
        self.last.as_ref().is_none_or(|(frame, color)| {
            (frame.width, frame.height) != (width, height) || *color != background
        })
    }

    /// Frees released tiles, rasters requested ones, and composites the frame onto
    /// `background`. The frame is complete; the plan's damage says which part a bridge needs
    /// to present.
    pub fn present(
        &mut self,
        plan: &FramePlan,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<Frame, RenderError> {
        self.present_frame(plan, width, height, background).cloned()
    }

    /// [`present`](Self::present) without copying the frame: the compositor keeps it (the
    /// next frame starts from it), and this borrows it. What a bridge presents every frame.
    pub fn present_frame(
        &mut self,
        plan: &FramePlan,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<&Frame, RenderError> {
        self.present_frame_with_damage(plan, width, height, background).map(|(frame, _)| frame)
    }

    /// Borrows the complete frame and the device-pixel rectangles rasterized into it.
    pub fn present_frame_with_damage(
        &mut self,
        plan: &FramePlan,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<(&Frame, &[Rect]), RenderError> {
        let _raster = remedy_ui_core::phase!("raster").entered();
        // Tiles are freed and rastered whatever the frame's size: the plan lists each once.
        for key in &plan.released {
            self.tiles.remove(key);
        }
        self.projections.begin(plan);
        let started = remedy_ui_core::time::Instant::now();
        let tile_raster = remedy_ui_core::phase!("cpu_tile_raster").entered();
        let mut pixels = 0u64;
        for req in &plan.raster {
            pixels += req.pixels();
            let key = (req.layer, req.key);
            if let Some(pixmap) = self.tiles.get_mut(&key).and_then(Arc::get_mut) {
                self.renderer.render_pixmap_into(
                    &req.content,
                    req.width,
                    req.height,
                    req.raster_transform(),
                    Color::TRANSPARENT,
                    pixmap,
                )?;
            } else {
                let pixmap = self.renderer.render_pixmap(
                    &req.content,
                    req.width,
                    req.height,
                    req.raster_transform(),
                    Color::TRANSPARENT,
                )?;
                self.tiles.insert(key, Arc::new(pixmap));
            }
        }
        drop(tile_raster);
        self.last_raster = (pixels, started.elapsed());
        let (w, h) = size16(width, height)?;
        let stride = usize::from(w) * 4;
        let frame_len = stride.checked_mul(usize::from(h)).ok_or(RenderError::BadSize)?;

        // Keep the last frame and composite each redraw rectangle into it. A new size
        // or background, the first frame, or damage over most of the window draws it all.
        let reuse = !self.needs_full_redraw(width, height, background);
        // A rectangle costs the CPU about its pixels: no fixed cost to save by merging.
        let damage = plan.redraw_rects(width, height, reuse, 0.0);
        let mut frame = match self.last.take() {
            Some((f, _)) if (f.width, f.height) == (width, height) => f.pixels,
            _ => {
                let mut pixels = Vec::new();
                pixels.try_reserve_exact(frame_len).map_err(|_| RenderError::BadSize)?;
                pixels.resize(frame_len, 0);
                pixels
            }
        };
        self.composited = 0;
        if !damage.is_empty() {
            let _composite = remedy_ui_core::phase!("cpu_composite").entered();
            // Only a redraw that reaches a filter needs the single-threaded context.
            // The walker culls these same bounds before entering a filter or replaying glass.
            let filter_regions: Vec<_> = plan
                .ops
                .iter()
                .filter_map(|op| match op {
                    CompositeOp::PushFilter { region, .. } => Some(*region),
                    CompositeOp::Backdrop { transform, rect, .. } => Some(transform.apply_rect(*rect)),
                    _ => None,
                })
                .collect();
            let mut resources = Resources::new();
            for &r in &damage {
                let (x0, y0) = (r.min.x.max(0.0) as u16, r.min.y.max(0.0) as u16);
                let (x1, y1) =
                    (r.max.x.ceil().min(f32::from(w)) as u16, r.max.y.ceil().min(f32::from(h)) as u16);
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let (rw, rh) = (x1 - x0, y1 - y0);
                self.composited += u64::from(rw) * u64::from(rh);
                let area = Rect::new(f32::from(x0), f32::from(y0), f32::from(x1), f32::from(y1));
                let serial = u32::from(rw) * u32::from(rh) <= SMALL_COMPOSITE_PIXELS
                    || filter_regions
                        .iter()
                        .any(|region| region.intersect(area).is_some_and(|overlap| !overlap.is_empty()));
                let ctx = self.record(plan, background, area, rw, rh, serial);
                if ctx.filter_bounds_exceeded() {
                    self.ctx.keep(ctx, serial);
                    return Err(RenderError::BadSize);
                }
                // Full-width damage is contiguous in the retained frame. Narrower regions
                // use scratch pixels because the retained frame has a wider stride.
                if rw == w {
                    let rows = frame
                        .get_mut(usize::from(y0) * stride..usize::from(y1) * stride)
                        .ok_or(RenderError::BadSize)?;
                    let target = PixmapMut::new(w, rh, rows).ok_or(RenderError::BadSize)?;
                    ctx.render(target, &mut resources);
                    self.ctx.keep(ctx, serial);
                    continue;
                }
                if (self.scratch.width(), self.scratch.height()) != (rw, rh) {
                    self.scratch.resize(rw, rh);
                }
                ctx.render(&mut self.scratch, &mut resources);
                self.ctx.keep(ctx, serial);
                let src = self.scratch.data_as_u8_slice();
                let row = usize::from(rw) * 4;
                for y in 0..usize::from(rh) {
                    let dst = ((usize::from(y0) + y) * usize::from(w) + usize::from(x0)) * 4;
                    if let (Some(d), Some(s)) =
                        (frame.get_mut(dst..dst + row), src.get(y * row..(y + 1) * row))
                    {
                        d.copy_from_slice(s);
                    }
                }
            }
        }
        self.gauge.set(self.tile_bytes() as u64);
        let (last, _) = self.last.insert((Frame { width, height, pixels: frame }, background));
        self.damage = damage;
        Ok((last, &self.damage))
    }

    /// Pixels the latest [`present`](Self::present) composited: the whole window on a full
    /// frame, only the damage (and a pixel around it) otherwise.
    pub fn last_composited(&self) -> u64 {
        self.composited
    }

    /// Records the composite of the part of the frame inside `area` (device pixels, `w` × `h`)
    /// into a (reused) render context. What lies outside it is left out: tiles that miss it,
    /// and whole clipped subtrees whose clip misses it.
    fn record(
        &mut self,
        plan: &FramePlan,
        background: Color,
        area: Rect,
        w: u16,
        h: u16,
        serial: bool,
    ) -> RenderContext {
        let shift = kurbo::Affine::translate((-f64::from(area.min.x), -f64::from(area.min.y)));
        let mut ctx = self.ctx.take(w, h, serial);
        ctx.set_paint(color(background));
        ctx.fill_rect(&kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h)));
        let mut rec = Recorder { ctx: &mut ctx, tiles: &self.tiles, projections: &mut self.projections };
        record_ops(&mut rec, &plan.ops, 0, area, false, shift, background);
        ctx.flush();
        ctx
    }
}

/// The CPU's [`CompositeTarget`]: a render context, and the tiles it draws from.
struct Recorder<'a> {
    ctx: &'a mut RenderContext,
    tiles: &'a HashMap<(LayerId, TileKey), Arc<Pixmap>>,
    projections: &'a mut crate::render_cpu::project::Kept,
}

impl CompositeTarget for Recorder<'_> {
    fn set_transform(&mut self, transform: kurbo::Affine) {
        self.ctx.set_transform(transform);
    }
    fn push_clip_rect(&mut self, rect: &kurbo::Rect) {
        self.ctx.push_clip_rect(rect);
    }
    fn push_clip_path(&mut self, path: &kurbo::BezPath) {
        self.ctx.push_clip_path(path);
    }
    fn pop_clip(&mut self) {
        self.ctx.pop_clip();
    }
    fn push_clip_layer(&mut self, path: &kurbo::BezPath) {
        self.ctx.push_clip_layer(path);
    }
    fn push_opacity_layer(&mut self, opacity: f32) {
        self.ctx.push_opacity_layer(opacity);
    }
    fn push_filter_layer(&mut self, filter: crate::render_cpu::LayerFilter) {
        self.ctx.push_filter_layer(filter);
    }
    fn pop_layer(&mut self) {
        self.ctx.pop_layer();
    }
    fn fill_color(&mut self, rect: &kurbo::Rect, c: Color) {
        self.ctx.set_paint(color(c));
        self.ctx.fill_rect(rect);
    }
    fn clear(&mut self, path: &kurbo::BezPath) {
        // A layer clipped to the path, composited with Clear: nothing is left inside it.
        let copy = vello_cpu::peniko::BlendMode::new(
            vello_cpu::peniko::Mix::Normal,
            vello_cpu::peniko::Compose::Clear,
        );
        self.ctx.push_layer(Some(path), Some(copy), None, None, None);
        self.ctx.set_paint(color(Color::BLACK));
        self.ctx.fill_path(path);
        self.ctx.pop_layer();
    }
    fn fill_tile(
        &mut self,
        tile: (LayerId, TileKey),
        paint_transform: kurbo::Affine,
        exact: bool,
        part: &kurbo::Rect,
    ) {
        let Some(pix) = self.tiles.get(&tile) else { return };
        self.ctx.set_paint(vello_cpu::Image {
            image: ImageSource::Pixmap(pix.clone()),
            sampler: ImageSampler {
                quality: if exact { ImageQuality::Low } else { ImageQuality::Medium },
                ..Default::default()
            },
        });
        self.ctx.set_paint_transform(paint_transform);
        self.ctx.fill_rect(part);
        self.ctx.reset_paint_transform();
    }
    fn size(&self) -> (u16, u16) {
        (self.ctx.width(), self.ctx.height())
    }
    fn color_matrix_group(
        &mut self,
        [x, y, w, h]: [u16; 4],
        matrix: &remedy_ui_core::ColorMatrix,
        draw: &mut dyn FnMut(&mut Self),
    ) -> bool {
        self.color_matrix_group_at([i32::from(x), i32::from(y)], [w, h], matrix, draw)
    }
    fn color_matrix_group_at(
        &mut self,
        origin: [i32; 2],
        [w, h]: [u16; 2],
        matrix: &remedy_ui_core::ColorMatrix,
        draw: &mut dyn FnMut(&mut Self),
    ) -> bool {
        if w == 0 || h == 0 {
            return true;
        }
        let outer =
            std::mem::replace(&mut *self.ctx, RenderContext::new_with(w, h, crate::render_cpu::settings(0)));
        draw(self);
        let picture = std::mem::replace(&mut *self.ctx, outer);
        if let Some(pix) = crate::render_cpu::matrix::finish(self.ctx, picture, matrix) {
            crate::render_cpu::matrix::place(self.ctx, ImageSource::Pixmap(Arc::new(pix)), origin, [w, h]);
        }
        true
    }
    fn projection_group(
        &mut self,
        group: &crate::render_cpu::ProjectionGroup<'_>,
        draw: &mut dyn FnMut(&mut Self),
    ) {
        use crate::render_cpu::project;
        let [x, y, w, h] = group.rect;
        let (pw, ph) = group.size;
        let (Some(inv), Ok(pw16), Ok(ph16)) = (group.matrix.inverse(), u16::try_from(pw), u16::try_from(ph))
        else {
            return;
        };
        if w == 0 || h == 0 || pw == 0 || ph == 0 {
            return;
        }
        let target =
            Rect::new(f32::from(x), f32::from(y), f32::from(x) + f32::from(w), f32::from(y) + f32::from(h));
        let need = project::levels_needed(&group.matrix, target, pw, ph);
        let levels = match self.projections.get(group) {
            Some(levels) => levels,
            None => {
                let outer = std::mem::replace(
                    &mut *self.ctx,
                    RenderContext::new_with(pw16, ph16, crate::render_cpu::settings(0)),
                );
                draw(self);
                let mut picture = std::mem::replace(&mut *self.ctx, outer);
                self.ctx.merge_filter_bounds_error(&picture);
                if picture.filter_bounds_exceeded() {
                    return;
                }
                picture.flush();
                let mut pix = Pixmap::new(pw16, ph16);
                picture.render(&mut pix, &mut Resources::new());
                let pixels = pix.data_as_u8_slice().to_vec();
                self.projections.put(group, project::Levels::new(pw, ph, pixels, 0))
            }
        };
        Arc::make_mut(levels).ensure(need);
        let mut out = Pixmap::new(w, h);
        project::warp(
            levels,
            &inv,
            out.data_as_u8_slice_mut(),
            u32::from(w),
            (f32::from(x), f32::from(y)),
            need,
        );
        out.set_may_have_transparency(true);
        crate::render_cpu::matrix::place(
            self.ctx,
            ImageSource::Pixmap(Arc::new(out)),
            [i32::from(x), i32::from(y)],
            [w, h],
        );
    }
}
