//! Executing compositor frame plans on the GPU: tiles live in textures, the composite samples
//! them, and a lost device is rebuilt from the retained layer tree.

use std::collections::HashMap;
#[cfg(windows)]
use std::sync::{Mutex, PoisonError};

use crate::compositor::{CompositeOp, Compositor, FramePlan, LayerId, TileKey, TileRequest};
use crate::paint::Affine;
#[cfg(windows)]
use crate::render_cpu::CpuRenderer;
use crate::render_cpu::{CompositeTarget, Frame, record_ops};
use remedy_ui_core::{Color, Rect, Vec2};
use vello_gpu::kurbo;
use vello_gpu::peniko::{ImageQuality, ImageSampler};
use vello_gpu::{ImageSource, Scene, TextureId, TextureRegion};

use crate::render_gpu::renderer::size16;
use crate::render_gpu::{GpuContext, GpuError, GpuRenderer, LadderOptions};

#[cfg(all(feature = "webgl-worker", target_arch = "wasm32", target_os = "unknown"))]
mod worker;
#[cfg(all(feature = "webgl-worker", target_arch = "wasm32", target_os = "unknown"))]
pub use worker::WorkerWebGl;

/// A window's rastered tiles. Each window keeps its own: layer ids are per window.
#[derive(Default)]
pub(crate) struct TileSet(
    pub(crate) HashMap<(LayerId, TileKey), Tile>,
    /// Projected layers' pictures.
    pub(crate) crate::render_gpu::project::Kept,
);

impl TileSet {
    /// Forgets every tile and picture (a new device).
    pub(crate) fn clear(&mut self) {
        self.0.clear();
        self.1.clear();
    }
}

pub(crate) struct Tile {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    id: TextureId,
}

/// Binding ids of app textures a composite samples directly
/// ([`CompositeOp::Texture`]): the registration id with the top bit set, apart from tiles
/// (counting up from 1) and colour-matrix pictures (counting down from just under the top).
const DIRECT_TEXTURES: u64 = 1 << 62;

/// Tiles at most this many pixels on a side are rastered together in an atlas.
const ATLAS_TILE: u32 = 256;
/// Maximum width and height of an atlas page.
const ATLAS_WIDTH: u32 = 1024;
const ATLAS_HEIGHT: u32 = 2048;

type AtlasTile<'a> = (&'a TileRequest, [u32; 4]);

/// Packs tiles of one layer at their original offsets when they cover most of a small rectangle.
/// One draw then paints the whole atlas instead of replaying and clipping the list for every tile.
fn pack_layer<'a>(tiles: &[&'a TileRequest]) -> Option<(Vec<AtlasTile<'a>>, Affine)> {
    let first = tiles.first()?;
    let mut base = first.raster_transform();
    for tile in tiles {
        if tile.layer != first.layer
            || tile.raster_scale != first.raster_scale
            || !std::sync::Arc::ptr_eq(&tile.content, &first.content)
        {
            return None;
        }
        let [_, _, _, _, x, y] = tile.raster_transform().0;
        base.0[4] = base.0[4].max(x);
        base.0[5] = base.0[5].max(y);
    }
    let (mut width, mut height, mut pixels) = (0, 0, 0u64);
    let mut page = Vec::with_capacity(tiles.len());
    for &tile in tiles {
        let transform = tile.raster_transform();
        let dx = base.0[4] - transform.0[4];
        let dy = base.0[5] - transform.0[5];
        if !(0.0..ATLAS_HEIGHT as f32).contains(&dx) || !(0.0..ATLAS_HEIGHT as f32).contains(&dy) {
            return None;
        }
        let (x, y) = (dx as u32, dy as u32);
        // A rounded offset would shift the tile's sample positions.
        if dx != x as f32 || dy != y as f32 || transform.then(Affine::translate(Vec2::new(dx, dy))) != base {
            return None;
        }
        width = width.max(x + tile.width);
        height = height.max(y + tile.height);
        pixels += tile.pixels();
        page.push((tile, [x, y, tile.width, tile.height]));
    }
    let area = u64::from(width) * u64::from(height);
    (width <= ATLAS_HEIGHT && height <= ATLAS_HEIGHT && area <= pixels.saturating_mul(2))
        .then_some((page, base))
}

#[cfg(windows)]
fn dx12_cpu_tiles(renderer: &GpuRenderer) -> Option<(Mutex<CpuRenderer>, vello_cpu::Pixmap)> {
    (renderer.context().adapter.get_info().backend == wgpu::Backend::Dx12
        && std::env::var("REMEDY_DX12_TILE_RASTER").as_deref() != Ok("gpu"))
    .then(|| (Mutex::new(CpuRenderer::new()), vello_cpu::Pixmap::new(0, 0)))
}

/// Runs [`FramePlan`]s on the GPU. Keep one per window.
pub struct GpuCompositor {
    pub(super) renderer: GpuRenderer,
    ladder: LadderOptions,
    tiles: TileSet,
    next_id: u64,
    generation: u64,
    /// The atlas small tiles are rastered in, kept between frames.
    atlas: Option<wgpu::Texture>,
    /// Keeps the compositor `Sync`. Exclusive access uses `Mutex::get_mut` without locking.
    #[cfg(windows)]
    cpu_tiles: Option<(Mutex<CpuRenderer>, vello_cpu::Pixmap)>,
    /// The frame [`present_to_frame`](Self::present_to_frame) keeps: only damage is drawn
    /// into it again.
    retained: Option<wgpu::Texture>,
    /// Pixels the latest damage-aware present composited.
    composited: u64,
    pub(super) last_raster_time: Option<std::time::Duration>,
    /// Bytes of tiles and of uploaded images held, for tools.
    gauges: (remedy_ui_core::trace::gauges::Gauge, remedy_ui_core::trace::gauges::Gauge),
    /// Watches presents: one that hangs lets this device go ([`crate::render_gpu::health`]).
    watchdog: crate::render_gpu::health::PresentWatchdog,
}

#[cfg(all(test, windows))]
#[test]
fn gpu_compositor_is_sync() {
    fn require_sync<T: Sync>() {}
    require_sync::<GpuCompositor>();
}

impl std::fmt::Debug for GpuCompositor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GpuCompositor({} tiles, {:?})", self.tiles.0.len(), self.renderer)
    }
}

/// What one more damaged rectangle costs the GPU, in pixels it composites in the same time
/// (a tuning constant): each is a scene, an encoding and a submit of its own. Measured on an
/// RTX 3080 at 4K: about 0.12 ms a rectangle, while compositing costs about 0.13 ms a million
/// pixels.
const RENDER_COST_PIXELS: f32 = 1_000_000.0;

/// The rectangles of `plan` to draw again ([`FramePlan::redraw_rects`]) as whole pixels
/// `(x0, y0, x1, y1)` within a `w` × `h` frame.
fn damage_rects(plan: &FramePlan, w: u16, h: u16, kept: bool) -> Vec<(u16, u16, u16, u16)> {
    plan.redraw_rects(u32::from(w), u32::from(h), kept, RENDER_COST_PIXELS)
        .into_iter()
        .filter_map(|r| {
            let (x0, y0) = (r.min.x.max(0.0) as u16, r.min.y.max(0.0) as u16);
            let (x1, y1) = (r.max.x.ceil().min(f32::from(w)) as u16, r.max.y.ceil().min(f32::from(h)) as u16);
            (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
        })
        .collect()
}

/// A GPU scene cannot erase what was already in the render target. With holes, clear the
/// target to transparent and draw the window background inside the scene instead.
fn clear_color(plan: &FramePlan, background: Color) -> Color {
    if background.a > 0.0 && plan.ops.iter().any(|op| matches!(op, CompositeOp::Clear { .. })) {
        Color::TRANSPARENT
    } else {
        background
    }
}

/// Records the composite of the part of the frame inside `area` (device pixels) as a scene of
/// `w` × `h` whose origin is `area`'s corner. A backdrop that reaches the frame's start
/// uses the original window background regardless of how the target was initialized.
fn compose(
    tiles: &mut TileSet,
    plan: &FramePlan,
    area: Rect,
    (w, h): (u16, u16),
    background: Color,
    clear: Color,
    pictures: Pictures<'_>,
) -> (Scene, vello_gpu::TextureBindings) {
    let mut rec = Recorder {
        scene: Scene::new(w, h),
        bindings: vello_gpu::TextureBindings::new(),
        tiles: &tiles.0,
        projections: &mut tiles.1,
        pictures,
        next_picture: u64::MAX - 1,
    };
    if clear != background {
        rec.fill_color(&kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h)), background);
    }
    let shift = kurbo::Affine::translate((-f64::from(area.min.x), -f64::from(area.min.y)));
    record_ops(&mut rec, &plan.ops, 0, area, false, shift, background);
    (rec.scene, rec.bindings)
}

/// The GPU's [`CompositeTarget`]: a scene, the tiles it draws from, and the textures it binds.
struct Recorder<'a> {
    scene: Scene,
    bindings: vello_gpu::TextureBindings,
    tiles: &'a HashMap<(LayerId, TileKey), Tile>,
    projections: &'a mut crate::render_gpu::project::Kept,
    pictures: Pictures<'a>,
    /// The id the next colour-matrix picture is bound under, counting down from the top
    /// (tiles count up from 1).
    next_picture: u64,
}

/// What renders a composite's colour-matrix groups to pictures: the renderer drawing the
/// composite (whose target format is `format`) and the matrix pass.
struct Pictures<'a> {
    ctx: &'a GpuContext,
    vello: &'a mut vello_gpu::Renderer,
    resources: &'a mut vello_gpu::Resources,
    matrix: &'a crate::render_gpu::matrix::MatrixPass,
    project: &'a crate::render_gpu::project::ProjectPass,
    format: wgpu::TextureFormat,
}

impl CompositeTarget for Recorder<'_> {
    fn set_transform(&mut self, transform: kurbo::Affine) {
        self.scene.set_transform(transform);
    }
    fn push_clip_rect(&mut self, rect: &kurbo::Rect) {
        self.scene.push_clip_rect(rect);
    }
    fn push_clip_path(&mut self, path: &kurbo::BezPath) {
        self.scene.push_clip_path(path);
    }
    fn pop_clip(&mut self) {
        self.scene.pop_clip();
    }
    fn push_clip_layer(&mut self, path: &kurbo::BezPath) {
        self.scene.push_clip_layer(path);
    }
    fn push_opacity_layer(&mut self, opacity: f32) {
        self.scene.push_opacity_layer(opacity);
    }
    fn push_filter_layer(&mut self, filter: crate::render_cpu::LayerFilter) {
        self.scene.push_filter_layer(filter);
    }
    fn pop_layer(&mut self) {
        self.scene.pop_layer();
    }
    fn fill_color(&mut self, rect: &kurbo::Rect, c: Color) {
        self.scene
            .set_paint(vello_gpu::color::AlphaColor::<vello_gpu::color::Srgb>::new([c.r, c.g, c.b, c.a]));
        self.scene.fill_rect(rect);
    }
    fn clear(&mut self, path: &kurbo::BezPath) {
        // A layer clipped to the path, composited with Clear: nothing is left inside it.
        let copy = vello_gpu::peniko::BlendMode::new(
            vello_gpu::peniko::Mix::Normal,
            vello_gpu::peniko::Compose::Clear,
        );
        self.scene.push_layer(Some(path), Some(copy), None, None, None);
        self.scene
            .set_paint(vello_gpu::color::AlphaColor::<vello_gpu::color::Srgb>::new([0.0, 0.0, 0.0, 1.0]));
        self.scene.fill_path(path);
        self.scene.pop_layer();
    }
    fn fill_tile(
        &mut self,
        tile: (LayerId, TileKey),
        paint_transform: kurbo::Affine,
        exact: bool,
        part: &kurbo::Rect,
    ) {
        let Some(tile) = self.tiles.get(&tile) else { return };
        self.bindings.insert(tile.id, tile.view.clone());
        self.scene.set_paint(vello_gpu::Image {
            image: ImageSource::external_texture(tile.id, TextureRegion::Full, true),
            sampler: ImageSampler {
                quality: if exact { ImageQuality::Low } else { ImageQuality::Medium },
                ..Default::default()
            },
        });
        self.scene.set_paint_transform(paint_transform);
        self.scene.fill_rect(part);
        self.scene.reset_paint_transform();
    }
    fn fill_texture(
        &mut self,
        texture: &crate::paint::ExternalTexture,
        paint_transform: kurbo::Affine,
        path: &kurbo::BezPath,
        opacity: f32,
        blend: crate::paint::Blend,
    ) {
        // A registration the app has dropped, or one of another size than the item says
        // (its texture was made again), draws nothing until the next picture names it.
        let Some(reg) = self.pictures.ctx.textures.get(texture.id) else { return };
        if (reg.width, reg.height) != (texture.width, texture.height) {
            return;
        }
        let id = TextureId(DIRECT_TEXTURES | texture.id);
        self.bindings.insert(id, reg.view);
        self.scene.set_paint(vello_gpu::Image {
            image: ImageSource::external_texture(id, TextureRegion::Full, true),
            sampler: ImageSampler { quality: ImageQuality::Medium, ..Default::default() },
        });
        use vello_gpu::peniko::{BlendMode, Compose, Mix};
        let mode = match blend {
            crate::paint::Blend::Normal => None,
            crate::paint::Blend::Multiply => Some(BlendMode::from(Mix::Multiply)),
            crate::paint::Blend::Screen => Some(BlendMode::from(Mix::Screen)),
            crate::paint::Blend::Plus => Some(BlendMode::new(Mix::Normal, Compose::Plus)),
        };
        let group = mode.is_some() || opacity < 1.0;
        if group {
            self.scene.push_layer(Some(path), mode, (opacity < 1.0).then_some(opacity), None, None);
        }
        self.scene.set_paint_transform(paint_transform);
        self.scene.fill_path(path);
        self.scene.reset_paint_transform();
        if group {
            self.scene.pop_layer();
        }
    }
    fn size(&self) -> (u16, u16) {
        (self.scene.width(), self.scene.height())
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
        let outer = std::mem::replace(&mut self.scene, Scene::new(w, h));
        draw(self);
        let picture = std::mem::replace(&mut self.scene, outer);
        let p = &mut self.pictures;
        // A failure here is a lost device, which the frame reports when it is submitted.
        if let Ok(texture) =
            p.matrix.picture(p.ctx, p.vello, p.resources, &picture, p.format, &self.bindings, matrix)
        {
            let id = TextureId(self.next_picture);
            self.next_picture -= 1;
            self.bindings.insert(id, texture.create_view(&wgpu::TextureViewDescriptor::default()));
            crate::render_gpu::matrix::place(&mut self.scene, id, origin, [w, h]);
        }
        true
    }
    fn projection_group(
        &mut self,
        group: &crate::render_cpu::ProjectionGroup<'_>,
        draw: &mut dyn FnMut(&mut Self),
    ) {
        let (Ok(pw), Ok(ph)) = (u16::try_from(group.size.0), u16::try_from(group.size.1)) else { return };
        let project = self.pictures.project;
        let ctx = self.pictures.ctx;
        // The picture is drawn (when not kept) into a scene of its own, then rendered.
        let mut kept = std::mem::take(self.projections);
        let warped = crate::render_gpu::project::draw(project, ctx, &mut kept, group, &mut || {
            let outer = std::mem::replace(&mut self.scene, Scene::new(pw, ph));
            draw(self);
            let picture = std::mem::replace(&mut self.scene, outer);
            let p = &mut self.pictures;
            crate::render_gpu::project::render_picture(
                p.ctx,
                p.vello,
                p.resources,
                &picture,
                p.format,
                &self.bindings,
            )
        });
        *self.projections = kept;
        if let Some(texture) = warped {
            let id = TextureId(self.next_picture);
            self.next_picture -= 1;
            self.bindings.insert(id, texture.create_view(&wgpu::TextureViewDescriptor::default()));
            let [x, y, w, h] = group.rect;
            crate::render_gpu::matrix::place(&mut self.scene, id, [i32::from(x), i32::from(y)], [w, h]);
        }
    }
}

/// A graphics adapter as people read it ([`GpuCompositor::adapter`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdapterSummary {
    /// The device's name ("NVIDIA GeForce RTX 3080").
    pub name: String,
    /// The maker's PCI vendor id (0x10DE NVIDIA, 0x1002 AMD, 0x8086 Intel), 0 when unknown.
    pub vendor: u32,
    /// The driver's name and version, where the platform says.
    pub driver: String,
    /// The graphics API in use ("Vulkan", "Dx12", "Metal", "Gl").
    pub api: String,
    /// A software rasterizer (no graphics card).
    pub software: bool,
}

impl GpuCompositor {
    /// A compositor on `renderer`. `ladder` is how a replacement device is found after a loss.
    pub fn new(renderer: GpuRenderer, ladder: LadderOptions) -> Self {
        let watchdog = crate::render_gpu::health::PresentWatchdog::new(renderer.context());
        #[cfg(windows)]
        let cpu_tiles = dx12_cpu_tiles(&renderer);
        GpuCompositor {
            watchdog,
            renderer,
            ladder,
            tiles: TileSet::default(),
            next_id: 1,
            generation: 0,
            atlas: None,
            #[cfg(windows)]
            cpu_tiles,
            retained: None,
            composited: 0,
            last_raster_time: None,
            gauges: (
                remedy_ui_core::trace::gauges::Gauge::new("gpu tiles"),
                remedy_ui_core::trace::gauges::Gauge::new("gpu images"),
            ),
        }
    }

    /// Host-side tile raster time from the latest surface draw, including submission.
    /// Returns `None` if the draw did not reach the tile stage.
    pub fn last_raster_time(&self) -> Option<std::time::Duration> {
        self.last_raster_time
    }

    /// The renderer.
    pub fn renderer(&self) -> &GpuRenderer {
        &self.renderer
    }

    /// The graphics adapter drawing: its name, maker, driver and the graphics API used, for a
    /// "drawing with" line in an app's settings or a bug report.
    pub fn adapter(&self) -> AdapterSummary {
        let i = self.renderer.context().adapter.get_info();
        AdapterSummary {
            name: i.name,
            vendor: i.vendor,
            driver: [i.driver, i.driver_info]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" "),
            api: format!("{:?}", i.backend),
            software: i.device_type == wgpu::DeviceType::Cpu,
        }
    }

    /// Bumped on every device rebuild; surfaces from an older device rebuild themselves.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Tiles held.
    pub fn tile_count(&self) -> usize {
        self.tiles.0.len()
    }

    /// Frees what this compositor and its device keep only to go faster next time (the small
    /// tiles' atlas, the read back's staging buffer), when the system asks for memory back.
    /// Tiles go through the compositor's own [`Compositor::trim_memory`].
    pub fn trim_memory(&mut self) {
        self.atlas = None;
        #[cfg(windows)]
        if let Some((cpu, pixels)) = &mut self.cpu_tiles {
            cpu.get_mut().unwrap_or_else(PoisonError::into_inner).clear_caches();
            *pixels = vello_cpu::Pixmap::new(0, 0);
        }
        self.renderer.context().trim_memory();
    }

    /// True when the device is gone and [`recover`](Self::recover) must run before drawing:
    /// lost, or let go after a present hung ([`crate::render_gpu::health`]); recovering then walks the
    /// ladder past the hung backend.
    pub fn is_lost(&self) -> bool {
        self.renderer.ctx.is_lost()
    }

    /// The present watchdog (tests shorten its threshold).
    #[doc(hidden)]
    pub fn watchdog(&self) -> &crate::render_gpu::health::PresentWatchdog {
        &self.watchdog
    }

    /// After a present: a hang lets the device go, as a loss does.
    pub(crate) fn after_present(&self) {
        if self.watchdog.hung() && !self.renderer.ctx.is_lost() {
            self.renderer.ctx.force_loss();
        }
    }

    /// Rebuilds after a device loss: a new device from the ladder, new pipelines, and every
    /// tile rastered again from the compositor's retained layer tree on the next frame. The
    /// app is not involved.
    pub fn recover(&mut self, compositor: &mut Compositor) -> Result<(), GpuError> {
        self.recover_device()?;
        compositor.invalidate_tiles();
        Ok(())
    }

    /// Rebuilds the device after a loss. Every window's compositor must then forget its
    /// tiles ([`Compositor::invalidate_tiles`]); window surfaces rebuild themselves on their
    /// next present.
    pub fn recover_device(&mut self) -> Result<(), GpuError> {
        // The process's shared device, replaced: content embedded from the app moves to the
        // same new device.
        let ctx = GpuContext::shared(&self.ladder)?;
        let store = self.renderer_store();
        self.renderer = GpuRenderer::new(ctx, store);
        #[cfg(windows)]
        {
            self.cpu_tiles = dx12_cpu_tiles(&self.renderer);
        }
        self.watchdog = crate::render_gpu::health::PresentWatchdog::new(self.renderer.context());
        self.tiles.clear();
        self.atlas = None;
        self.retained = None;
        self.generation += 1;
        Ok(())
    }

    fn renderer_store(&self) -> Option<crate::render_gpu::PipelineCacheStore> {
        self.renderer.store_ref().cloned()
    }

    /// Frees released tiles, rasters requested ones, and composites the whole frame into
    /// `target` (whose earlier content is not kept).
    pub fn present(
        &mut self,
        plan: &FramePlan,
        target: &wgpu::Texture,
        background: Color,
    ) -> Result<(), GpuError> {
        let mut tiles = std::mem::take(&mut self.tiles);
        let watchdog = self.watchdog.clone();
        let clear = clear_color(plan, background);
        let done = watchdog.watch(|| {
            let prepared = self.prepare(&mut tiles, plan, target.width(), target.height(), background, clear);
            prepared.and_then(|(scene, bindings)| self.renderer.submit(&scene, clear, target, &bindings))
        });
        self.tiles = tiles;
        self.after_present();
        done
    }

    /// Pixels the latest [`present_to_frame`](Self::present_to_frame) or window present
    /// composited: the whole frame on a full redraw, only the damage (and a pixel around it)
    /// otherwise.
    pub fn last_composited(&self) -> u64 {
        self.composited
    }

    /// Rasters the plan's tiles and composites its damage into `frame`, the frame kept between
    /// presents (made, or made again at a new size, as needed: then all of it is drawn). Only
    /// the damaged rectangles are drawn, each as a scene of its own size placed at its corner,
    /// with the rest of the frame left as it was; damage over most of the frame draws it all.
    /// `with` is the renderer for `format` (a window's), or `None` for this compositor's own.
    /// Returns the rectangles drawn, `(x0, y0, x1, y1)` in pixels.
    #[allow(clippy::too_many_arguments, reason = "a frame's target and its renderer")]
    pub(crate) fn render_damage(
        &mut self,
        tiles: &mut TileSet,
        plan: &FramePlan,
        frame: &mut Option<wgpu::Texture>,
        format: wgpu::TextureFormat,
        (width, height): (u32, u32),
        background: Color,
        with: Option<(&mut vello_gpu::Renderer, &mut vello_gpu::Resources)>,
    ) -> Result<Vec<(u16, u16, u16, u16)>, GpuError> {
        if self.is_lost() {
            return Err(GpuError::Lost);
        }
        let (w, h) = size16(width, height)?;
        self.last_raster_time = None;
        let started = (!plan.raster.is_empty()).then(remedy_ui_core::time::Instant::now);
        remedy_ui_core::phase!("gpu_tile_raster").in_scope(|| self.raster(tiles, plan))?;
        tiles.1.begin(plan);
        self.last_raster_time = Some(started.map_or(std::time::Duration::ZERO, |time| time.elapsed()));
        let _composite = remedy_ui_core::phase!("gpu_composite_submit").entered();
        let reuse = frame
            .as_ref()
            .is_some_and(|f| (f.width(), f.height()) == (width, height) && f.format() == format);
        if !reuse {
            *frame = Some(self.renderer.context().device.create_texture(&wgpu::TextureDescriptor {
                label: Some("RemedyUI frame"),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }));
        }
        let Some(target) = frame.as_ref() else { return Err(GpuError::BadSize) };
        let rects = damage_rects(plan, w, h, reuse);
        self.composited = 0;
        if rects.is_empty() {
            self.measure(tiles);
            return Ok(rects);
        }
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let ctx = self.renderer.context().clone();
        let clear = clear_color(plan, background);
        let (vello, resources) = match with {
            Some((v, r)) => (v, r),
            None => (&mut self.renderer.vello, &mut self.renderer.resources),
        };
        for &(x0, y0, x1, y1) in &rects {
            let (rw, rh) = (x1 - x0, y1 - y0);
            self.composited += u64::from(rw) * u64::from(rh);
            let area = Rect::new(f32::from(x0), f32::from(y0), f32::from(x1), f32::from(y1));
            let rect = [vello_gpu::RectU16 { x0, y0, x1, y1 }];
            let color = vello_gpu::color::AlphaColor::new([clear.r, clear.g, clear.b, clear.a]);
            let mut options = vello_gpu::RenderOptions::default();
            options.target_init = if (rw, rh) == (w, h) {
                vello_gpu::TargetInit::Clear(vello_gpu::ClearSettings::Viewport { color })
            } else {
                vello_gpu::TargetInit::Clear(vello_gpu::ClearSettings::Rects { color, rects: &rect })
            };
            // A scene of the rectangle's own size, placed at its corner: the GPU draws only it.
            options.offset = (i32::from(x0), i32::from(y0));
            let pictures = Pictures {
                ctx: &ctx,
                vello,
                resources,
                matrix: &self.renderer.matrix,
                project: &self.renderer.project,
                format,
            };
            let (scene, bindings) = compose(tiles, plan, area, (rw, rh), background, clear, pictures);
            crate::render_gpu::renderer::submit_scene_with(
                &ctx,
                vello,
                resources,
                &scene,
                &view,
                &bindings,
                options,
                |_| {},
            )?;
        }
        self.measure(tiles);
        Ok(rects)
    }

    /// Updates the gauges of what this compositor holds on the GPU: the tiles of the set in
    /// use and the images uploaded.
    fn measure(&self, tiles: &TileSet) {
        let bytes: u64 = tiles
            .0
            .values()
            .map(|t| {
                let s = t.texture.size();
                u64::from(s.width) * u64::from(s.height) * 4
            })
            .sum();
        self.gauges.0.set(bytes + tiles.1.bytes());
        self.gauges.1.set(self.renderer.image_bytes());
    }

    /// Frees released tiles, rasters requested ones, and records the composite of a
    /// `width` × `height` frame over `background` (the target's clear color, which glass at
    /// the frame's start blurs too).
    pub(crate) fn prepare(
        &mut self,
        tiles: &mut TileSet,
        plan: &FramePlan,
        width: u32,
        height: u32,
        background: Color,
        clear: Color,
    ) -> Result<(Scene, vello_gpu::TextureBindings), GpuError> {
        if self.is_lost() {
            return Err(GpuError::Lost);
        }
        self.raster(tiles, plan)?;
        tiles.1.begin(plan);
        let (w, h) = size16(width, height)?;
        let r = &mut self.renderer;
        let pictures = Pictures {
            ctx: &r.ctx,
            vello: &mut r.vello,
            resources: &mut r.resources,
            matrix: &r.matrix,
            project: &r.project,
            format: crate::render_gpu::FORMAT,
        };
        let area = Rect::new(0.0, 0.0, f32::from(w), f32::from(h));
        let out = compose(tiles, plan, area, (w, h), background, clear, pictures);
        self.measure(tiles);
        Ok(out)
    }

    /// Rasters the plan's tile requests. A tile drawn again at the same size keeps its texture.
    /// Small tiles (an animated sprite's, a blinking caret's) are drawn together into one
    /// atlas in a single render and copied out, since every render has a fixed cost that
    /// dwarfs a small tile's pixels; large ones render on their own.
    fn raster(&mut self, tiles: &mut TileSet, plan: &FramePlan) -> Result<(), GpuError> {
        // During zoom, old scales often release textures of the same size as the incoming
        // tiles. Reuse those allocations within this frame and drop any unused textures.
        let mut released: HashMap<(u32, u32), Vec<Tile>> = HashMap::new();
        for key in &plan.released {
            if let Some(tile) = tiles.0.remove(key)
                && !plan.raster.is_empty()
            {
                let size = (tile.texture.width(), tile.texture.height());
                released.entry(size).or_default().push(tile);
            }
        }
        let mut small = Vec::new();
        for req in &plan.raster {
            // A texture of the right size: the tile's own when it has one.
            let reuse = tiles
                .0
                .get(&(req.layer, req.key))
                .is_some_and(|t| (t.texture.width(), t.texture.height()) == (req.width, req.height));
            if !reuse {
                let tile = match released.get_mut(&(req.width, req.height)).and_then(Vec::pop) {
                    Some(reused) => reused,
                    None => {
                        let texture = self.renderer.create_target(req.width, req.height)?;
                        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                        let id = TextureId(self.next_id);
                        self.next_id += 1;
                        Tile { texture, view, id }
                    }
                };
                tiles.0.insert((req.layer, req.key), tile);
            }
            #[cfg(windows)]
            // DX12 can spend seconds encoding Vello draws for growing text layers. Keep
            // those on the CPU, but batch image tiles on the GPU to avoid resampling and
            // uploading each tile on the UI thread.
            if let Some((cpu, pixels)) = &mut self.cpu_tiles
                && let Some(tile) = tiles.0.get(&(req.layer, req.key))
                && !req.content.items().iter().any(|item| {
                    matches!(item, crate::paint::Item::Texture { .. } | crate::paint::Item::Video { .. })
                })
                && (req.content.items().iter().any(|item| matches!(item, crate::paint::Item::Glyphs(_)))
                    || !req
                        .content
                        .items()
                        .iter()
                        .any(|item| matches!(item, crate::paint::Item::Image { .. })))
            {
                let _upload = remedy_ui_core::phase!("dx12_cpu_tile_upload").entered();
                let cpu = cpu.get_mut().unwrap_or_else(PoisonError::into_inner);
                cpu.render_pixmap_into(
                    &req.content,
                    req.width,
                    req.height,
                    req.raster_transform(),
                    Color::TRANSPARENT,
                    pixels,
                )
                .map_err(|e| GpuError::Render(e.to_string()))?;
                crate::render_gpu::images::upload(
                    &self.renderer.context().queue,
                    &tile.texture,
                    0,
                    0,
                    pixels,
                );
                continue;
            }
            // Filters blur on a grid that starts at the corner of what is drawn: a tile with
            // one draws on its own, at its own corner, like the CPU's.
            if req.width <= ATLAS_TILE && req.height <= ATLAS_TILE && !req.content.has_filters() {
                small.push(req);
            } else if let Some(tile) = tiles.0.get(&(req.layer, req.key)) {
                self.renderer.draw(
                    &req.content,
                    req.raster_transform(),
                    Color::TRANSPARENT,
                    &tile.texture,
                )?;
            }
        }
        if small.len() < 2 {
            for req in small {
                if let Some(tile) = tiles.0.get(&(req.layer, req.key)) {
                    self.renderer.draw(
                        &req.content,
                        req.raster_transform(),
                        Color::TRANSPARENT,
                        &tile.texture,
                    )?;
                }
            }
            return Ok(());
        }
        let (pages, shared) = if let Some((page, base)) = pack_layer(&small) {
            (vec![page], Some(base))
        } else {
            // Shelf packing into atlas pages ATLAS_WIDTH wide, a pixel apart.
            let mut pages: Vec<Vec<AtlasTile<'_>>> = vec![Vec::new()];
            let (mut x, mut y, mut shelf) = (0, 0, 0);
            for req in small {
                if x + req.width > ATLAS_WIDTH {
                    x = 0;
                    y += shelf + 1;
                    shelf = 0;
                }
                if y + req.height > ATLAS_HEIGHT {
                    pages.push(Vec::new());
                    (x, y, shelf) = (0, 0, 0);
                }
                if let Some(page) = pages.last_mut() {
                    page.push((req, [x, y, req.width, req.height]));
                }
                x += req.width + 1;
                shelf = shelf.max(req.height);
            }
            (pages, None)
        };
        for page in &pages {
            let Some((first, _)) = page.first() else { continue };
            let height = page.iter().map(|(_, [_, y, _, h])| y + h).max().unwrap_or(1).max(1);
            let width = page.iter().map(|(_, [x, _, w, _])| x + w).max().unwrap_or(1).max(1);
            let atlas = match self.atlas.take() {
                Some(a) if a.width() >= width && a.height() >= height => a,
                // Keep the capacity that already fit on either axis so differently
                // shaped pages don't make the atlas oscillate between allocations.
                previous => {
                    let width = width.next_power_of_two().max(previous.as_ref().map_or(0, |a| a.width()));
                    let height = height.next_power_of_two().max(previous.as_ref().map_or(0, |a| a.height()));
                    self.renderer.create_target(width, height)?
                }
            };
            let jobs = match shared {
                Some(base) => vec![(&*first.content, base, [0, 0, width, height])],
                None => page.iter().map(|(r, slot)| (&*r.content, r.raster_transform(), *slot)).collect(),
            };
            // Encode the atlas copies after its draw in the same submission.
            self.renderer.draw_many(&jobs, &atlas, (width, height), |encoder| {
                for (req, [x, y, w, h]) in page {
                    let Some(tile) = tiles.0.get(&(req.layer, req.key)) else { continue };
                    encoder.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &atlas,
                            mip_level: 0,
                            origin: wgpu::Origin3d { x: *x, y: *y, z: 0 },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: &tile.texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 },
                    );
                }
            })?;
            self.atlas = Some(atlas);
        }
        Ok(())
    }

    /// Presents into the frame this compositor keeps and reads it back (tests, snapshots,
    /// thumbnails). Like a window, it draws only the plan's damage into what the previous
    /// call drew (all of it the first time, or at a new size), so hand it every plan.
    pub fn present_to_frame(
        &mut self,
        plan: &FramePlan,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<Frame, GpuError> {
        self.present_to_kept(plan, width, height, background)?;
        let Some(t) = &self.retained else { return Err(GpuError::BadSize) };
        self.renderer.read_back(t)
    }

    /// [`present_to_frame`](Self::present_to_frame) without the read back: the frame stays
    /// on the GPU (measuring compositing alone, or drawing ahead of a later snapshot).
    pub fn present_to_kept(
        &mut self,
        plan: &FramePlan,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<(), GpuError> {
        let watchdog = self.watchdog.clone();
        let done = watchdog.watch(|| self.present_to_kept_unwatched(plan, width, height, background));
        self.after_present();
        done
    }

    /// Prepares pipelines and renderer resources with real window content without acquiring a
    /// swapchain image. The scratch frame and its tiles are released when the warmup returns.
    pub fn warm_frame(
        &mut self,
        plan: &FramePlan,
        size: (u32, u32),
        background: Color,
    ) -> Result<(), GpuError> {
        self.render_damage(
            &mut TileSet::default(),
            plan,
            &mut None,
            crate::render_gpu::FORMAT,
            size,
            background,
            None,
        )
        .map(drop)
    }

    fn present_to_kept_unwatched(
        &mut self,
        plan: &FramePlan,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<(), GpuError> {
        let mut tiles = std::mem::take(&mut self.tiles);
        let mut retained = self.retained.take();
        let done = self.render_damage(
            &mut tiles,
            plan,
            &mut retained,
            crate::render_gpu::FORMAT,
            (width, height),
            background,
            None,
        );
        self.tiles = tiles;
        self.retained = retained;
        done.map(drop)
    }
}
