//! The compositor: takes commits, owns scroll offsets and compositor animations, decides
//! which tiles to raster, and plans each frame with its damage.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::paint::{Affine, DisplayList};
use remedy_ui_core::input::{ScrollAxis, ScrollPhysics};
use remedy_ui_core::motion::{Animation, Motion};
use remedy_ui_core::{CornerRadii, Point, Rect, Size, Vec2};

use crate::compositor::damage::Damage;
use crate::compositor::layer::{Layer, LayerId, LayerTree, Scrollbars};
use crate::compositor::tiles::{Cell, LayerTiles, RasterBudget, TileKey, quantize_scale, tile_pixels};

/// One step of drawing a frame from rastered tiles.
#[derive(Clone, Debug, PartialEq)]
// Exhaustive on purpose: the compositor's operations, which every compositor backend must apply completely, so a new kind is a major change.
#[cfg_attr(feature = "web-worker-transport", derive(serde::Serialize, serde::Deserialize))]
pub enum CompositeOp {
    /// Clips what follows to `rect` with `radii`, both in the space `transform` maps to device
    /// pixels.
    PushClip {
        /// Clip space to device pixels.
        transform: Affine,
        /// The clip box.
        rect: Rect,
        /// Its corners.
        radii: CornerRadii,
    },
    /// Ends the latest clip.
    PopClip,
    /// Starts a group drawn at `opacity`.
    PushOpacity(f32),
    /// Ends the latest group.
    PopOpacity,
    /// Starts drawing what follows, up to the matching [`PopFilter`](CompositeOp::PopFilter),
    /// through `filter` as one picture: a layer's [`filters`](crate::compositor::Layer::filters).
    PushFilter {
        /// The layer's space to device pixels (the filter's lengths are in its units).
        transform: Affine,
        /// The filter.
        filter: crate::paint::Filter,
        /// Everything the group can draw, filter included, in device pixels. A renderer
        /// draws the group's whole source within it whatever part of the frame it draws, so
        /// the filter comes out the same.
        region: Rect,
    },
    /// Ends the latest filter group.
    PopFilter,
    /// Frosted glass: blurs what the ops since the backdrop root drew (the start of the frame,
    /// or the innermost [`PushOpacity`](CompositeOp::PushOpacity) group still open, see
    /// [`CompositeOp::backdrop_root`]) and draws it inside `rect` with `radii`, at `opacity`,
    /// before the layer's content.
    Backdrop {
        /// Glass space to device pixels (the blur is in this space's units).
        transform: Affine,
        /// The glass.
        rect: Rect,
        /// Its corners.
        radii: CornerRadii,
        /// The blur's standard deviation.
        blur: f32,
        /// The glass layer's own opacity, which fades its backdrop with it.
        opacity: f32,
    },
    /// Draws a rastered tile: its pixels cover `rect` in the space `transform` maps to device
    /// pixels, and the part of it inside `area` is drawn. A tile of the current scale draws
    /// whole (`area == rect`); a tile of an earlier scale standing in during a zoom draws
    /// only where the missing tile would be.
    Tile {
        /// The layer.
        layer: LayerId,
        /// The tile.
        key: TileKey,
        /// Content space to device pixels.
        transform: Affine,
        /// The tile's content area.
        rect: Rect,
        /// Device pixels per content unit the tile was rastered at.
        raster_scale: f32,
        /// The part of `rect` to draw (content space).
        area: Rect,
    },
    /// Fills `rect` with `radii` in `color`, in the space `transform` maps to device pixels:
    /// a scroll bar's track or thumb, drawn by the compositor over its container.
    Fill {
        /// Fill space to device pixels.
        transform: Affine,
        /// The box.
        rect: Rect,
        /// Its corners.
        radii: CornerRadii,
        /// The color.
        color: remedy_ui_core::Color,
    },
    /// Clears `rect` with `radii` to transparent, in the space `transform` maps to device
    /// pixels: a [`hole`](crate::compositor::Layer::hole), where what is under the window shows.
    Clear {
        /// Hole space to device pixels.
        transform: Affine,
        /// The box.
        rect: Rect,
        /// Its corners.
        radii: CornerRadii,
    },
    /// Draws a GPU texture the app rendered ([`Item::Texture`](crate::paint::Item::Texture))
    /// straight into the frame, scaled to `rect` in the space `transform` maps to device
    /// pixels: a layer whose whole content is one such texture (an effect or a video frame
    /// at a fraction of the window's size) is never rastered into tiles, so a new picture in
    /// it costs only the composite. Only the GPU renderer draws it.
    Texture {
        /// The texture and the picture in it.
        texture: crate::paint::ExternalTexture,
        /// Content space to device pixels.
        transform: Affine,
        /// Where the texture goes, in content space.
        rect: Rect,
        /// Its corners.
        radii: CornerRadii,
        /// Drawn at this opacity.
        opacity: f32,
        /// How it combines with what is under it.
        blend: crate::paint::Blend,
    },
    /// Starts a layer drawn through a perspective or 3D transform
    /// ([`Projection`](crate::compositor::Projection)): what follows, up to the matching
    /// [`PopProjection`](CompositeOp::PopProjection), is drawn flat into a transparent
    /// picture of its own, `width` × `height` pixels, and that picture is mapped onto the
    /// frame through `matrix` with perspective-correct, anisotropic filtering. The ops inside
    /// are in the picture's pixels (its top-left corner is 0, 0), not the frame's, and are
    /// all drawn whatever part of the frame is drawn, so a renderer can keep the picture
    /// while the ops inside do not change and only map it again.
    PushProjection {
        /// The projected layer.
        layer: LayerId,
        /// The picture's pixels to device pixels.
        matrix: remedy_ui_core::Projective,
        /// The picture's width in pixels.
        width: u32,
        /// The picture's height in pixels.
        height: u32,
        /// Where the mapped picture can draw, in device pixels (within the clips around it).
        region: Rect,
    },
    /// Ends the latest projected layer: its picture is mapped onto the frame.
    PopProjection,
}

impl CompositeOp {
    /// Where the picture a backdrop at `ops[at]` blurs starts: just after the innermost
    /// [`PushOpacity`](CompositeOp::PushOpacity) or [`PushFilter`](CompositeOp::PushFilter)
    /// still open there, or 0 (the start of the frame, background included).
    pub fn backdrop_root(ops: &[CompositeOp], at: usize) -> usize {
        let mut open: Vec<(bool, usize)> = Vec::new();
        for (i, op) in ops.iter().take(at).enumerate() {
            match op {
                CompositeOp::PushClip { .. } => open.push((false, i)),
                CompositeOp::PushOpacity(_)
                | CompositeOp::PushFilter { .. }
                | CompositeOp::PushProjection { .. } => open.push((true, i)),
                CompositeOp::PopClip
                | CompositeOp::PopOpacity
                | CompositeOp::PopFilter
                | CompositeOp::PopProjection => {
                    open.pop();
                }
                CompositeOp::Tile { .. }
                | CompositeOp::Texture { .. }
                | CompositeOp::Backdrop { .. }
                | CompositeOp::Fill { .. }
                | CompositeOp::Clear { .. } => {}
            }
        }
        open.iter().rev().find(|(group, _)| *group).map_or(0, |(_, i)| i + 1)
    }

    /// The index in `ops` of the [`PopProjection`](CompositeOp::PopProjection) closing the
    /// projected layer opened at `at`, or `ops.len()` when none does.
    pub fn projection_end(ops: &[CompositeOp], at: usize) -> usize {
        let mut depth = 0usize;
        for (k, op) in ops.iter().enumerate().skip(at + 1) {
            match op {
                CompositeOp::PushProjection { .. } => depth += 1,
                CompositeOp::PopProjection if depth == 0 => return k,
                CompositeOp::PopProjection => depth -= 1,
                _ => {}
            }
        }
        ops.len()
    }

    /// How far a filter pushed under `transform` carries drawing past where it is drawn, in
    /// device pixels: three standard deviations and its offset, scaled to the device, and one
    /// pixel more.
    pub fn filter_reach(transform: &Affine, filter: &crate::paint::Filter) -> f32 {
        let filter = &filter.limited(transform.scale_factor());
        let off = match filter {
            crate::paint::Filter::DropShadow { offset, .. } => offset.x.abs().max(offset.y.abs()),
            crate::paint::Filter::Blur { .. } | crate::paint::Filter::ColorMatrix { .. } => 0.0,
        };
        let off = if off.is_finite() { off } else { 0.0 };
        let r = ((filter.std_dev() * 3.0 + off) * transform.scale_factor()).ceil() + 1.0;
        if r.is_finite() { r } else { 0.0 }
    }

    /// How far past its glass a backdrop reads what is under it, in device pixels: three
    /// standard deviations of its blur, scaled to the device, and one pixel more.
    pub fn backdrop_reach(transform: &Affine, blur: f32) -> f32 {
        let b = crate::paint::Filter::Blur { radius: blur }.limited(transform.scale_factor()).std_dev();
        let r = (b * 3.0 * transform.scale_factor()).ceil() + 1.0;
        if r.is_finite() { r } else { 0.0 }
    }
}

/// Rectangles redrawing glass start on this grid of device pixels: a blur shrinks its source
/// by halves on a grid that starts at the corner of what is drawn, so glass drawn from a
/// rectangle starting elsewhere would come out a level or two different.
const GLASS_GRID: f32 = 64.0;

fn clipped_damage(rects: impl Iterator<Item = Rect>, viewport: Rect) -> Vec<Rect> {
    let mut out = Damage::new();
    for r in rects.filter_map(|r| r.intersect(viewport)) {
        out.add(r);
    }
    out.into_rects()
}

impl FramePlan {
    /// The rectangles a renderer that keeps the last frame draws again, in whole device pixels
    /// of a `width` × `height` frame: the damage with a pixel more around each rectangle (a
    /// filtered tile may touch the pixel past its box), or the whole frame when there is no
    /// frame to keep (`kept` false: the first frame, a new size) or the damage covers most of
    /// it. Rectangles that draw glass ([`CompositeOp::Backdrop`]) or a filter group
    /// ([`CompositeOp::PushFilter`]) start on a 64-pixel grid,
    /// so the glass comes out exactly as in a full frame. Both compositors use it, so a frame
    /// drawn from damage is the same frame on either.
    ///
    /// `render_cost` is what drawing one more rectangle costs a renderer, in the pixels it
    /// could draw in that time: when one rectangle around them all costs less than drawing
    /// them one by one, that one is drawn instead.
    pub fn redraw_rects(&self, width: u32, height: u32, kept: bool, render_cost: f32) -> Vec<Rect> {
        let full = Rect::new(0.0, 0.0, width as f32, height as f32);
        if !kept || self.damage.area() >= full.size().area() * 0.6 {
            return vec![full];
        }
        if self.damage.is_empty() {
            return Vec::new();
        }
        // Inside a projected layer, ops are in its picture's pixels, and the picture is drawn
        // whole whatever part of the frame is: they read nothing of the frame.
        let mut flat = 0usize;
        let glass: Vec<Rect> = self
            .ops
            .iter()
            .filter_map(|op| match op {
                CompositeOp::PushProjection { .. } => {
                    flat += 1;
                    None
                }
                CompositeOp::PopProjection => {
                    flat = flat.saturating_sub(1);
                    None
                }
                _ if flat > 0 => None,
                CompositeOp::Backdrop { transform, rect, blur, .. } => {
                    let g = transform.apply_rect(*rect);
                    let r = CompositeOp::backdrop_reach(transform, *blur);
                    Some(Rect::new(g.min.x - r, g.min.y - r, g.max.x + r, g.max.y + r))
                }
                CompositeOp::PushFilter { region, .. } => Some(*region),
                _ => None,
            })
            .collect();
        // A rect that draws any of glass draws all it reads (a part of a blur is not the same
        // as that part of the whole blur), starting on the grid. Merged rects can newly reach
        // glass that no damage touched, so this holds for them too.
        let touches = |r: Rect, g: &Rect| g.intersect(r).is_some_and(|i| !i.is_empty());
        let snap = |mut r: Rect| {
            let touched = glass.iter().any(|g| touches(r, g));
            loop {
                let grown = glass.iter().filter(|g| touches(r, g)).fold(r, |r, g| r.union(*g));
                if grown == r {
                    break;
                }
                r = grown;
            }
            if touched {
                r.min.x = (r.min.x / GLASS_GRID).floor() * GLASS_GRID;
                r.min.y = (r.min.y / GLASS_GRID).floor() * GLASS_GRID;
            }
            r
        };
        let expanded = self
            .damage
            .rects()
            .iter()
            .map(|r| Rect::new(r.min.x - 1.0, r.min.y - 1.0, r.max.x + 1.0, r.max.y + 1.0));
        let rects = if glass.is_empty() {
            // Clipping to whole-pixel frame bounds and merging is already stable after one pass.
            clipped_damage(expanded, full)
        } else {
            // A snapped rect that merges with an unsnapped neighbour can start off the grid
            // again. Snapping only moves corners out, so this ends.
            let mut rects: Vec<_> = expanded.collect();
            loop {
                let next = clipped_damage(rects.iter().copied().map(snap), full);
                if next == rects {
                    break rects;
                }
                rects = next;
            }
        };
        // Each rect is a render of its own: one around them all is cheaper when the renders it
        // saves cost more than the pixels it adds (spinners, carets and badges over a window).
        if let Some(all) = rects.iter().copied().reduce(Rect::union) {
            let all = snap(all).intersect(full).unwrap_or(full);
            let apart: f32 = rects.iter().map(|r| r.size().area()).sum();
            let saved = (rects.len() - 1) as f32 * render_cost;
            if saved > all.size().area() - apart {
                return vec![all];
            }
        }
        rects
    }
}

/// A tile to raster before compositing this frame.
#[derive(Clone, Debug)]
pub struct TileRequest {
    /// The layer.
    pub layer: LayerId,
    /// The tile.
    pub key: TileKey,
    /// The content area to draw (in content space).
    pub rect: Rect,
    /// Device pixels per content unit.
    pub raster_scale: f32,
    /// Pixel width of the tile image.
    pub width: u32,
    /// Pixel height of the tile image.
    pub height: u32,
    /// What to draw.
    pub content: Arc<DisplayList>,
    /// True when the tile is on screen now (raster these first); false for prefetch.
    pub visible: bool,
}

impl TileRequest {
    /// The tile's size in pixels.
    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    /// The transform that maps content space into this tile's pixels.
    pub fn raster_transform(&self) -> Affine {
        Affine::translate(Vec2::new(-self.rect.min.x, -self.rect.min.y))
            .then(Affine::scale(self.raster_scale, self.raster_scale))
    }
}

/// Everything a renderer needs for one frame.
#[derive(Clone, Debug, Default)]
pub struct FramePlan {
    /// Tiles to raster first, visible ones before prefetch.
    pub raster: Vec<TileRequest>,
    /// Tiles the renderer may free.
    pub released: Vec<(LayerId, TileKey)>,
    /// The composite, back to front.
    pub ops: Vec<CompositeOp>,
    /// What changed since the previous plan, in device pixels.
    pub damage: Damage,
    /// True while scrolling or animations still move, or a zoom is still rastering its new
    /// scale: request another frame.
    pub animating: bool,
    /// Visible tiles shown by stand-ins of an earlier scale this frame, rastering in later
    /// frames within the [`RasterBudget`].
    pub pending: usize,
    /// Ambient loops are on screen and running: draw the next frame this much later (at the
    /// ambient rate, not every vsync). `None` when nothing loops or loops are paused.
    pub wake_in: Option<Duration>,
}

#[derive(Clone, Debug)]
struct Overrides {
    opacity: Animation<f32>,
    offset: Animation<Vec2>,
    scale: Animation<f32>,
}

impl Overrides {
    fn new() -> Self {
        Overrides {
            opacity: Animation::new(1.0),
            offset: Animation::new(Vec2::ZERO),
            scale: Animation::new(1.0),
        }
    }

    fn settled(&self, now: Duration) -> bool {
        self.opacity.is_settled(now) && self.offset.is_settled(now) && self.scale.is_settled(now)
    }
}

#[derive(Clone, Debug)]
struct Scroller {
    x: ScrollAxis,
    y: ScrollAxis,
    /// Where the content's start shows ([`Layer::scroll_origin`](crate::compositor::Layer)).
    origin: Vec2,
    snap: Option<crate::compositor::ScrollSnap>,
    /// The viewport size, for how near a proximity snap point must be.
    viewport: Size,
    /// A wheel gesture on a snapping container: the offset it started at, and the first frame
    /// since its latest delta.
    wheel: Option<(Vec2, Option<Duration>)>,
    /// Moving onto a snap point: where to, and the animation once a frame has started it.
    glide: Option<(Vec2, Option<Animation<Vec2>>)>,
    /// The keys of the snap points it rests on, so a relayout keeps them.
    snapped: [Option<u64>; 2],
    /// The offset in the last frame, and when it last moved (overlay scroll bars show then).
    seen: Vec2,
    moved_at: Option<Duration>,
}

/// The snap point an axis settles on, moving from `from` to `rest`, and its key. `directional`
/// (a fling, wheel gesture or key step) takes the next point that way when the nearest is
/// where it started, and stops at a `scroll-snap-stop: always` point on the way. `None` when
/// no point is within `threshold`.
fn snap_target(
    points: &[crate::compositor::SnapPoint],
    max: f32,
    from: f32,
    rest: f32,
    threshold: Option<f32>,
    directional: bool,
) -> Option<(f32, u64)> {
    let clamped = || points.iter().map(|p| (p.offset.clamp(0.0, max), p.key, p.always));
    let nearest = |to: f32, it: &mut dyn Iterator<Item = (f32, u64, bool)>| {
        it.min_by(|a, b| (a.0 - to).abs().total_cmp(&(b.0 - to).abs()))
    };
    let mut t = nearest(rest, &mut clamped())?;
    let dir = (rest - from).signum();
    if directional && (rest - from).abs() >= 0.5 {
        if (t.0 - from).abs() < 0.5
            && let Some(a) = nearest(from, &mut clamped().filter(|p| (p.0 - from) * dir >= 0.5))
        {
            t = a;
        }
        // Never past a point that must not be skipped.
        let between = |p: &(f32, u64, bool)| p.2 && (p.0 - from) * dir >= 0.5 && (t.0 - p.0) * dir >= 0.5;
        if let Some(stop) = nearest(from, &mut clamped().filter(between)) {
            t = stop;
        }
    }
    threshold.is_none_or(|d| (t.0 - rest).abs() <= d).then_some((t.0, t.1))
}

impl Scroller {
    /// Settles on the snap points for moving from `from` to `rest` (defaults: where it is,
    /// and where any fling would stop): glides there, or jumps when `!animate`. Axes with no
    /// snap point near (proximity) go to `rest` when one was given and keep any fling
    /// otherwise.
    fn settle(&mut self, from: Option<Vec2>, rest: Option<Vec2>, directional: bool, animate: bool) {
        let Some(snap) = &self.snap else { return };
        let from = from.unwrap_or(Vec2::new(self.x.offset, self.y.offset));
        let threshold = |extent: f32| (!snap.mandatory).then_some(extent * snap.proximity);
        let mut to = Vec2::new(self.x.offset, self.y.offset);
        let mut glides = false;
        let [sx, sy] = &mut self.snapped;
        let axes = [
            (&mut self.x, &snap.x, threshold(self.viewport.width), from.x, rest.map(|r| r.x), &mut to.x, sx),
            (&mut self.y, &snap.y, threshold(self.viewport.height), from.y, rest.map(|r| r.y), &mut to.y, sy),
        ];
        for (a, points, threshold, from, asked, to, snapped) in axes {
            let rest = asked.map_or_else(|| a.rest(), |r| r.clamp(0.0, a.max));
            match snap_target(points, a.max, from, rest, threshold, directional) {
                Some((t, key)) => {
                    a.velocity = 0.0;
                    *to = t;
                    glides = true;
                    *snapped = Some(key);
                }
                None => {
                    *snapped = None;
                    if asked.is_some() {
                        a.velocity = 0.0;
                        *to = rest;
                        glides = true;
                    }
                }
            }
        }
        self.glide = None;
        if glides && animate {
            self.glide = Some((to, None));
        } else if glides {
            self.x.offset = to.x;
            self.y.offset = to.y;
        }
    }

    /// Stops any glide and forgets the snap points it rested on (the user or code moved it).
    fn unsnap(&mut self) {
        self.glide = None;
        self.snapped = [None, None];
    }

    /// After a relayout: rests again on the snap points it rested on, wherever they moved;
    /// a mandatory container that lost its point settles on the nearest.
    fn resnap(&mut self, old: Option<&crate::compositor::ScrollSnap>) {
        let Some(snap) = &self.snap else { return };
        if old == Some(snap) || self.wheel.is_some() || self.x.velocity != 0.0 || self.y.velocity != 0.0 {
            return;
        }
        let find = |pts: &[crate::compositor::SnapPoint], key: Option<u64>, max: f32| {
            key.and_then(|k| pts.iter().find(|p| p.key == k)).map(|p| p.offset.clamp(0.0, max))
        };
        let x = find(&snap.x, self.snapped[0], self.x.max);
        let y = find(&snap.y, self.snapped[1], self.y.max);
        // The point it rested on is gone, or the container just started snapping (a drag in
        // progress has no point and is left alone).
        let first = old.is_none();
        let lost = |key: Option<u64>, found: Option<f32>| (key.is_some() || first) && found.is_none();
        let lost = (!snap.x.is_empty() && lost(self.snapped[0], x))
            || (!snap.y.is_empty() && lost(self.snapped[1], y));
        if snap.mandatory && lost {
            self.settle(None, None, false, false);
            return;
        }
        let to = Vec2::new(x.unwrap_or(self.x.offset), y.unwrap_or(self.y.offset));
        match &mut self.glide {
            Some((target, anim)) => {
                // Still on its way: head for where the points are now.
                *target = Vec2::new(x.unwrap_or(target.x), y.unwrap_or(target.y));
                *anim = None;
            }
            None => {
                self.x.offset = to.x;
                self.y.offset = to.y;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Drawn {
    transform: [f32; 6],
    /// The picture-to-device map of a projected layer.
    projection: Option<[f32; 9]>,
    opacity: f32,
    clip: Option<Rect>,
    version: u64,
    order: usize,
    raster_scale: f32,
    bounds: Option<Rect>,
    backdrop: Option<crate::compositor::layer::Backdrop>,
    filters: Vec<crate::paint::Filter>,
    hole: bool,
}

/// The compositor for one window. Single-threaded apps and tests drive it on the UI thread;
/// threaded ones hand commits over through a [`Mailbox`](crate::compositor::Mailbox).
#[derive(Debug)]
pub struct Compositor {
    tree: LayerTree,
    width: u32,
    height: u32,
    scale: f32,
    physics: ScrollPhysics,
    scrollers: HashMap<LayerId, Scroller>,
    /// Scroll containers that follow others: (follower, link).
    follows: Vec<(LayerId, crate::compositor::layer::ScrollFollow)>,
    overrides: HashMap<LayerId, Overrides>,
    grids: HashMap<LayerId, LayerTiles>,
    budget: RasterBudget,
    reused_tiles: usize,
    drawn: HashMap<LayerId, Drawn>,
    scroll_hits: Vec<(LayerId, Rect, f32)>,
    released: Vec<(LayerId, TileKey)>,
    full_damage: bool,
    last_frame: Option<Duration>,
    reduced_motion: bool,
    /// The ambient rate loops run at; `None` holds them where they are.
    ambient: Option<Duration>,
    /// Loop time: advances only while loops run, so a pause never makes them jump.
    ambient_t: Duration,
    ambient_last: Option<Duration>,
    /// The scroll bars drawn in the last frame, by container: their device box and look.
    bars: HashMap<LayerId, (Rect, [u32; 9])>,
}

/// What a layer's children are walked within: its parent's content-to-device transform,
/// static scale, opacity and clip (device pixels).
#[derive(Clone, Copy)]
struct Within {
    transform: Affine,
    static_scale: f32,
    opacity: f32,
    clip: Rect,
}

/// A layer being walked: what its children are walked within, and what to close after them.
struct Entered {
    within: Within,
    /// Whether the walk was inside a scroll container before the layer.
    was_scrolling: bool,
    /// Where the layer's `PushFilter`s are in the plan, to fill in their region.
    filter_at: usize,
    /// How far its filters carry drawing (device pixels).
    reach: f32,
    /// Whether it pushed an opacity group.
    grouped: bool,
    /// Its local space to device pixels (its scroll bars are drawn there).
    local_to_device: Affine,
    /// A projected layer: the walk's viewport before it, restored after its children.
    projected: Option<Rect>,
}

struct Walk<'a> {
    now: Duration,
    viewport: Rect,
    plan: &'a mut FramePlan,
    drawn: HashMap<LayerId, Drawn>,
    hits: Vec<(LayerId, Rect, f32)>,
    order: usize,
    /// Inside a scroll container: content near the viewport is about to show, so prefetch.
    scrolling: bool,
    /// Pixels this frame may raster at new scales.
    allowance: u64,
    /// Pixels rastered at new scales this frame.
    spent: u64,
    /// Device areas where a tile replaced its stand-in.
    replaced: Damage,
    /// The time ambient loops are sampled at.
    loop_t: Duration,
    /// A layer with ambient loops showed this frame.
    looping: bool,
    /// Prefetch tiles at a new scale left for a later frame.
    deferred: usize,
    reused_tiles: usize,
    /// What reads beyond where it draws: glass (its box in device pixels and how far past it
    /// it reads) and filter groups (their region, and 0). Damage in what one reads damages all
    /// of it.
    backdrops: Vec<(Rect, f32)>,
    /// How far the filter groups being walked carry drawing (device pixels): a layer's
    /// damage inside them is grown by it.
    grow: f32,
    /// For each filter group being walked, the area its layers draw so far (device pixels).
    regions: Vec<Option<Rect>>,
    /// Scroll bars drawn this frame, by container: their device box and look.
    bars: HashMap<LayerId, (Rect, [u32; 9])>,
    /// Layers whose content changed only in part since they were last drawn: the device
    /// area of the change (`None`: nowhere on screen).
    changed: HashMap<LayerId, Option<Rect>>,
    /// The projected layers being walked, outermost first: where each draws, in the pixels of
    /// the space it is drawn into (the frame's for the first, its parent's picture's for one
    /// nested in it). Inside one, layers draw in its picture's pixels, and what they draw or
    /// change is on the frame wherever the outermost draws.
    flat: Vec<Rect>,
}

impl Walk<'_> {
    /// `r`, in the space layers are drawn in now, as an area of the frame: itself, or inside
    /// a projected layer, all of where the outermost one draws. Only the outermost region is
    /// in frame pixels: one nested in another is in that one's picture's pixels.
    fn on_frame(&self, r: Rect) -> Rect {
        self.flat.first().copied().unwrap_or(r)
    }
}

/// How much sharper than its static scale a projected layer's picture is drawn, for the most
/// a tilt magnifies it (`ratio`): one, √2 or 2, so a picture is drawn again only as the
/// magnification crosses a step, and one at rest is pixel for pixel.
fn projection_sharpening(ratio: f32) -> f32 {
    // Slight magnification reads bilinearly as well as it would from a sharper picture, and
    // costs a quarter of the pixels; past it, the picture is drawn sharper in steps.
    if !ratio.is_finite() || ratio <= 1.125 {
        1.0
    } else if ratio <= std::f32::consts::SQRT_2 {
        std::f32::consts::SQRT_2
    } else {
        2.0
    }
}

/// The largest side of a projected layer's picture, in pixels (what every GPU samples).
pub(crate) const PROJECTION_MAX_SIDE: f32 = 4096.0;

fn snap(a: Affine) -> Affine {
    let [x0, x1, x2, x3, x4, x5] = a.0;
    if x1 == 0.0 && x2 == 0.0 { Affine([x0, 0.0, 0.0, x3, x4.round(), x5.round()]) } else { a }
}

impl Compositor {
    /// A compositor for a window `width` × `height` device pixels at `scale` device pixels per
    /// logical pixel, scrolling with `physics`.
    pub fn new(width: u32, height: u32, scale: f32, physics: ScrollPhysics) -> Self {
        Compositor {
            tree: LayerTree::default(),
            width,
            height,
            scale: quantize_scale(scale),
            physics,
            scrollers: HashMap::new(),
            follows: Vec::new(),
            overrides: HashMap::new(),
            grids: HashMap::new(),
            budget: RasterBudget::default(),
            reused_tiles: 0,
            drawn: HashMap::new(),
            scroll_hits: Vec::new(),
            released: Vec::new(),
            full_damage: true,
            last_frame: None,
            reduced_motion: false,
            ambient: Some(Duration::from_secs(1) / 30),
            ambient_t: Duration::ZERO,
            ambient_last: None,
            bars: HashMap::new(),
        }
    }

    /// The window size in device pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Device pixels per logical pixel.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The committed tree.
    pub fn tree(&self) -> &LayerTree {
        &self.tree
    }

    /// Follows the system's reduced-motion setting: compositor animations jump to their end.
    pub fn set_reduced_motion(&mut self, on: bool) {
        self.reduced_motion = on;
        for o in self.overrides.values_mut() {
            o.opacity.set_reduced_motion(on);
            o.offset.set_reduced_motion(on);
            o.scale.set_reduced_motion(on);
        }
    }

    /// Sets the rate ambient loops ([`AmbientLoop`](crate::compositor::AmbientLoop)) run at: a frame
    /// every `interval` while one shows, or `None` to hold them still and ask for no frames
    /// (the window is hidden, ambient motion is off). Default: 30 frames a second.
    pub fn set_ambient(&mut self, interval: Option<Duration>) {
        self.ambient = interval.filter(|d| !d.is_zero());
    }

    /// The rate ambient loops run at.
    pub fn ambient(&self) -> Option<Duration> {
        self.ambient
    }

    /// Resizes the window. The next frame redraws everything.
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        self.width = width;
        self.height = height;
        self.scale = quantize_scale(scale);
        self.full_damage = true;
    }

    /// Adopts a committed tree. Scroll offsets and animations of layers that remain are kept;
    /// state and tiles of layers that are gone are dropped.
    pub fn commit(&mut self, tree: LayerTree) {
        let mut alive = HashMap::new();
        let mut follows = Vec::new();
        tree.for_each(|l| {
            let snap = l.scroll_snap.clone();
            // An origin that is not a number would make the offset one, for good.
            let o = l.scroll_origin;
            let origin = if o.x.is_finite() && o.y.is_finite() { o } else { Vec2::ZERO };
            alive.insert(l.id, (l.scroll.is_some(), l.max_scroll(), origin, snap, l.bounds.size()));
            if let Some(f) = l.scroll_follow {
                follows.push((l.id, f));
            }
        });
        self.follows = follows;
        self.scrollers.retain(|id, _| alive.get(id).is_some_and(|a| a.0));
        for (&id, (scrolls, max, origin, snap, viewport)) in &mut alive {
            let (max, origin, viewport) = (*max, *origin, *viewport);
            if !*scrolls {
                continue;
            }
            let physics = self.physics;
            let s = self.scrollers.entry(id).or_insert_with(|| {
                // A new container opens at the start of its content.
                let mut s = Scroller {
                    x: ScrollAxis::new(max.x, physics),
                    y: ScrollAxis::new(max.y, physics),
                    origin,
                    snap: None,
                    viewport,
                    wheel: None,
                    glide: None,
                    snapped: [None, None],
                    seen: Vec2::ZERO,
                    moved_at: None,
                };
                s.x.offset = origin.x.clamp(0.0, s.x.max);
                s.y.offset = origin.y.clamp(0.0, s.y.max);
                s.seen = Vec2::new(s.x.offset, s.y.offset);
                s
            });
            // Content that grew past the start (to the left, right to left) keeps what was
            // shown where it was.
            if s.origin != origin {
                s.x.offset = (s.x.offset + origin.x - s.origin.x).max(0.0);
                s.y.offset = (s.y.offset + origin.y - s.origin.y).max(0.0);
                s.origin = origin;
            }
            s.x.max = max.x;
            s.y.max = max.y;
            let old = std::mem::replace(&mut s.snap, snap.take());
            s.viewport = viewport;
            s.x.offset = s.x.offset.min(max.x);
            s.y.offset = s.y.offset.min(max.y);
            s.resnap(old.as_ref());
        }
        self.overrides.retain(|id, _| alive.contains_key(id));
        let released = &mut self.released;
        self.grids.retain(|id, g| {
            let keep = alive.contains_key(id);
            if !keep {
                released.extend(g.all_keys().into_iter().map(|k| (*id, k)));
            }
            keep
        });
        self.tree = tree;
    }

    /// The scroll offset of a scrolling layer.
    pub fn scroll_offset(&self, id: LayerId) -> Option<Vec2> {
        self.scrollers.get(&id).map(|s| Vec2::new(s.x.offset, s.y.offset))
    }

    /// Jumps a scrolling layer to `offset` (clamped). Returns false for a layer that does not
    /// scroll, and for an offset that is not a number, which moves nothing.
    pub fn set_scroll_offset(&mut self, id: LayerId, offset: Vec2) -> bool {
        // An offset once NaN stays NaN through every later move.
        if offset.x.is_nan() || offset.y.is_nan() {
            return false;
        }
        let Some(s) = self.scrollers.get_mut(&id) else { return false };
        s.unsnap();
        s.x.offset = offset.x.clamp(0.0, s.x.max);
        s.y.offset = offset.y.clamp(0.0, s.y.max);
        s.x.velocity = 0.0;
        s.y.velocity = 0.0;
        true
    }

    /// Scrolls a layer by `delta` content units, as a drag or wheel does. A delta that is not
    /// finite moves nothing.
    pub fn scroll_by(&mut self, id: LayerId, delta: Vec2) -> bool {
        if !(delta.x.is_finite() && delta.y.is_finite()) {
            return false;
        }
        let Some(s) = self.scrollers.get_mut(&id) else { return false };
        s.unsnap();
        s.x.drag(delta.x);
        s.y.drag(delta.y);
        true
    }

    /// Starts a fling on a scrolling layer with a release velocity in content units per second.
    /// A snapping container ([`Layer::scroll_snap`](crate::compositor::Layer)) glides straight to the snap
    /// point for where the fling would rest; a fling of zero (a drag released without speed)
    /// settles where it is. A velocity that is not finite moves nothing.
    pub fn fling(&mut self, id: LayerId, velocity: Vec2) -> bool {
        if !(velocity.x.is_finite() && velocity.y.is_finite()) {
            return false;
        }
        let Some(s) = self.scrollers.get_mut(&id) else { return false };
        s.unsnap();
        s.x.fling(velocity.x);
        s.y.fling(velocity.y);
        s.settle(None, None, true, true);
        true
    }

    /// Scrolls a layer to `offset` as code does (CSS `scrollTo`): a snapping container jumps to
    /// the snap point nearest it; any other jumps there as
    /// [`set_scroll_offset`](Self::set_scroll_offset) does.
    pub fn scroll_to_snapped(&mut self, id: LayerId, offset: Vec2) -> bool {
        self.snapped_move(id, offset, false)
    }

    /// Scrolls a layer toward `offset` as a key step, page or focus move does: a snapping
    /// container glides to the snap point nearest it, or the next one that way when that is
    /// where it is, never past a `scroll-snap-stop: always` point; any other jumps there.
    pub fn scroll_step(&mut self, id: LayerId, offset: Vec2) -> bool {
        self.snapped_move(id, offset, true)
    }

    fn snapped_move(&mut self, id: LayerId, offset: Vec2, step: bool) -> bool {
        // A glide to NaN would never arrive.
        if offset.x.is_nan() || offset.y.is_nan() {
            return false;
        }
        let Some(s) = self.scrollers.get_mut(&id) else { return false };
        if s.snap.is_none() {
            return self.set_scroll_offset(id, offset);
        }
        s.unsnap();
        s.x.velocity = 0.0;
        s.y.velocity = 0.0;
        s.settle(None, Some(offset), step, step);
        true
    }

    /// Routes a wheel or touchpad scroll as [`scroll_at`](Self::scroll_at) does; once the
    /// wheel has been still a moment ([`ScrollSnap::wheel_idle`](crate::compositor::ScrollSnap)), a
    /// snapping container settles on a snap point.
    pub fn wheel_at(&mut self, point: Point, delta: Vec2) -> Option<LayerId> {
        let before: HashMap<LayerId, Vec2> = self
            .scrollers
            .iter()
            .filter(|(_, s)| s.snap.is_some())
            .map(|(id, s)| (*id, s.wheel.map_or(Vec2::new(s.x.offset, s.y.offset), |w| w.0)))
            .collect();
        let id = self.scroll_at(point, delta)?;
        if let (Some(s), Some(start)) = (self.scrollers.get_mut(&id), before.get(&id)) {
            s.wheel = Some((*start, None));
        }
        Some(id)
    }

    /// Routes a wheel or touchpad scroll at `point` (device pixels) by `delta` (device pixels):
    /// the innermost scroll container under the point that can still move that way takes it,
    /// and an exhausted inner one hands it outward. Returns the layer that scrolled.
    pub fn scroll_at(&mut self, point: Point, delta: Vec2) -> Option<LayerId> {
        if !(delta.x.is_finite() && delta.y.is_finite()) {
            return None;
        }
        let hits: Vec<(LayerId, f32)> = self
            .scroll_hits
            .iter()
            .rev()
            .filter(|(_, r, _)| r.contains(point))
            .map(|(id, _, s)| (*id, *s))
            .collect();
        for (id, scale) in hits {
            // A pane that follows another on an axis passes that axis to its leader, so the
            // wheel over a frozen column scrolls the whole table.
            let follow = self.follows.iter().find(|(f, _)| *f == id).map(|(_, l)| *l);
            if let Some(f) = follow {
                let d = Vec2::new(delta.x / scale, delta.y / scale);
                let led = Vec2::new(if f.x { d.x } else { 0.0 }, if f.y { d.y } else { 0.0 });
                let own = Vec2::new(if f.x { 0.0 } else { d.x }, if f.y { 0.0 } else { d.y });
                let mut moved = None;
                if (led.x != 0.0 || led.y != 0.0) && self.scroll_by(f.leader, led) {
                    moved = Some(f.leader);
                }
                if (own.x != 0.0 || own.y != 0.0) && self.scroll_by(id, own) {
                    moved = moved.or(Some(id));
                }
                if moved.is_some() {
                    return moved;
                }
                continue;
            }
            let Some(s) = self.scrollers.get_mut(&id) else { continue };
            let d = Vec2::new(delta.x / scale, delta.y / scale);
            let can = |a: &ScrollAxis, d: f32| (d > 0.0 && a.offset < a.max) || (d < 0.0 && a.offset > 0.0);
            if can(&s.x, d.x) || can(&s.y, d.y) {
                s.unsnap();
                s.x.drag(d.x);
                s.y.drag(d.y);
                return Some(id);
            }
        }
        None
    }

    fn overrides(&mut self, id: LayerId) -> &mut Overrides {
        let reduced = self.reduced_motion;
        self.overrides.entry(id).or_insert_with(|| {
            let mut o = Overrides::new();
            o.opacity.set_reduced_motion(reduced);
            o.offset.set_reduced_motion(reduced);
            o.scale.set_reduced_motion(reduced);
            o
        })
    }

    /// Animates a layer's opacity multiplier (1 is the committed opacity) on the compositor.
    pub fn animate_opacity(&mut self, id: LayerId, target: f32, motion: Motion, now: Duration) {
        self.overrides(id).opacity.animate_to(target.clamp(0.0, 1.0), motion, now);
    }

    /// Animates an extra offset (logical pixels in the parent's space) on the compositor.
    pub fn animate_offset(&mut self, id: LayerId, target: Vec2, motion: Motion, now: Duration) {
        self.overrides(id).offset.animate_to(target, motion, now);
    }

    /// Animates an extra scale about the layer's center on the compositor. Tiles keep their
    /// raster scale while it runs and are shown scaled.
    pub fn animate_scale(&mut self, id: LayerId, target: f32, motion: Motion, now: Duration) {
        self.overrides(id).scale.animate_to(target, motion, now);
    }

    /// True while a fling, overscroll return or compositor animation still moves.
    pub fn is_animating(&self, now: Duration) -> bool {
        let moving = |a: &ScrollAxis| a.velocity != 0.0 || a.offset < 0.0 || a.offset > a.max;
        self.scrollers
            .values()
            .any(|s| moving(&s.x) || moving(&s.y) || s.wheel.is_some() || s.glide.is_some())
            || self.overrides.values().any(|o| !o.settled(now))
    }

    /// Marks the whole window changed, keeping the rastered tiles: the next frame presents all
    /// of it (the platform did not keep what the window showed, as when it comes back into
    /// sight on X11).
    pub fn damage_all(&mut self) {
        self.full_damage = true;
    }

    /// Forgets every rastered tile without releasing it (the renderer lost them, as with a
    /// lost GPU device): the next frame rasters what it shows again and redraws everything.
    pub fn invalidate_tiles(&mut self) {
        self.grids.clear();
        self.released.clear();
        self.full_damage = true;
    }

    /// Frees every tile outside the latest frame's prefetch area, and every tile of an
    /// earlier scale standing in for a zoom (for memory pressure). The next plan lists them in
    /// `released`.
    pub fn trim_memory(&mut self) {
        for (id, lt) in &mut self.grids {
            for g in lt.older.drain(..) {
                self.released.extend(g.keys().map(|k| (*id, k)));
            }
            let g = &mut lt.current;
            let wanted = &g.wanted;
            let gone: Vec<Cell> = g.valid.keys().filter(|k| !wanted.contains(**k)).copied().collect();
            for c in gone {
                g.valid.remove(&c);
                self.released.push((*id, g.key(c)));
            }
        }
    }

    /// Sets the raster time a frame may spend on tiles at a new scale during a zoom, while
    /// tiles of the old scale stand in (default
    /// [`DEFAULT_ZOOM_RASTER_TIME`](crate::compositor::DEFAULT_ZOOM_RASTER_TIME)).
    pub fn set_zoom_raster_time(&mut self, per_frame: Duration) {
        self.budget.per_frame = per_frame;
    }

    /// Tells the compositor what rastering cost: `pixels` (the plan's requests) took `took`.
    /// Whoever runs the plans reports every frame that rastered, so the zoom budget fits
    /// this machine.
    pub fn record_raster(&mut self, pixels: u64, took: Duration) {
        self.budget.record(pixels, took);
    }

    /// The zoom raster budget and the cost it has measured.
    pub fn raster_budget(&self) -> RasterBudget {
        self.budget
    }

    /// Cached tile draws in the latest frame plan, including older-scale stand-ins.
    /// A tile drawn in multiple pieces counts once per draw.
    pub fn last_reused_tiles(&self) -> usize {
        self.reused_tiles
    }

    /// Plans the frame for presentation time `now`: steps scroll physics, samples
    /// animations, lists the tiles to raster and the composite, and computes damage.
    pub fn frame(&mut self, now: Duration) -> FramePlan {
        let _composite = remedy_ui_core::phase!("composite").entered();
        let dt = self.last_frame.map_or(0.0, |l| now.saturating_sub(l).as_secs_f32());
        self.last_frame = Some(now);
        let mut animating = false;
        let reduced = self.reduced_motion;
        for s in self.scrollers.values_mut() {
            animating |= s.x.step(dt);
            animating |= s.y.step(dt);
            // A wheel gesture that ended settles now.
            if let Some((start, since)) = &mut s.wheel {
                let idle = s.snap.as_ref().map_or(Duration::ZERO, |n| n.wheel_idle);
                if now.saturating_sub(*since.get_or_insert(now)) >= idle {
                    let start = *start;
                    s.wheel = None;
                    s.settle(Some(start), None, true, true);
                }
                animating = true;
            }
            if let Some((to, anim)) = &mut s.glide {
                let motion = s.snap.as_ref().map_or(Motion::Instant, |n| n.motion);
                let (x, y) = (s.x.offset, s.y.offset);
                let a = anim.get_or_insert_with(|| {
                    let mut a = Animation::new(Vec2::new(x, y));
                    a.set_reduced_motion(reduced);
                    a.animate_to(*to, motion, now);
                    a
                });
                let at = if a.is_settled(now) { *to } else { a.sample(now) };
                s.x.offset = at.x.clamp(0.0, s.x.max);
                s.y.offset = at.y.clamp(0.0, s.y.max);
                if at == *to {
                    s.glide = None;
                }
                animating = true;
            }
        }
        // Overlay scroll bars show from when the content moves.
        for s in self.scrollers.values_mut() {
            let at = Vec2::new(s.x.offset, s.y.offset);
            if at != s.seen {
                s.seen = at;
                s.moved_at = Some(now);
            }
        }
        // Followers take their leaders' offsets now, so both move in this frame.
        for (id, f) in &self.follows {
            let Some((lx, ly)) = self.scrollers.get(&f.leader).map(|l| (l.x.offset, l.y.offset)) else {
                continue;
            };
            if let Some(s) = self.scrollers.get_mut(id) {
                if f.x {
                    s.x.offset = lx.clamp(0.0, s.x.max);
                    s.x.velocity = 0.0;
                }
                if f.y {
                    s.y.offset = ly.clamp(0.0, s.y.max);
                    s.y.velocity = 0.0;
                }
            }
        }
        animating |= self.overrides.values().any(|o| !o.settled(now));
        if self.ambient.is_some() {
            if let Some(last) = self.ambient_last {
                self.ambient_t += now.saturating_sub(last);
            }
            self.ambient_last = Some(now);
        } else {
            self.ambient_last = None;
        }
        // Under reduced motion loops rest at their start.
        let loop_t = if self.reduced_motion { Duration::ZERO } else { self.ambient_t };

        let viewport = Rect::new(0.0, 0.0, self.width as f32, self.height as f32);
        let mut plan = FramePlan { animating, ..FramePlan::default() };
        let mut walk = Walk {
            now,
            viewport,
            plan: &mut plan,
            drawn: HashMap::new(),
            hits: Vec::new(),
            order: 0,
            scrolling: false,
            allowance: self.budget.pixels(),
            spent: 0,
            replaced: Damage::new(),
            deferred: 0,
            reused_tiles: 0,
            loop_t,
            looping: false,
            backdrops: Vec::new(),
            grow: 0.0,
            regions: Vec::new(),
            bars: HashMap::new(),
            changed: HashMap::new(),
            flat: Vec::new(),
        };
        let base = Affine::scale(self.scale, self.scale);
        let roots = self.tree.roots.clone();
        for root in &roots {
            let within = Within { transform: base, static_scale: self.scale, opacity: 1.0, clip: viewport };
            self.walk(root, within, &mut walk);
        }
        let Walk {
            drawn, hits, mut replaced, deferred, looping, backdrops, bars, changed, reused_tiles, ..
        } = walk;
        self.reused_tiles = reused_tiles;
        // Scroll bars that moved, faded, showed or went are damage where they were and are.
        for (id, now_bar) in &bars {
            if self.bars.get(id) != Some(now_bar) {
                replaced.add(now_bar.0);
                if let Some(old) = self.bars.get(id) {
                    replaced.add(old.0);
                }
            }
        }
        for (id, old) in &self.bars {
            if !bars.contains_key(id) {
                replaced.add(old.0);
            }
        }
        self.bars = bars;
        plan.animating |= plan.pending > 0 || deferred > 0;
        plan.wake_in = if looping && !self.reduced_motion { self.ambient } else { None };

        let mut damage = Damage::new();
        if self.full_damage {
            damage.add(viewport);
            self.full_damage = false;
        } else {
            for (id, new) in &drawn {
                match self.drawn.get(id) {
                    Some(old) if old == new => {}
                    // Only the content moved on, and only in part: that part is damage.
                    Some(old)
                        if let Some(c) = changed.get(id)
                            && Drawn { version: new.version, ..old.clone() } == *new =>
                    {
                        c.iter().for_each(|b| damage.add(*b));
                    }
                    Some(old) => {
                        old.bounds.into_iter().chain(new.bounds).for_each(|b| damage.add(b));
                    }
                    None => new.bounds.into_iter().for_each(|b| damage.add(b)),
                }
            }
            for (id, old) in &self.drawn {
                if !drawn.contains_key(id) {
                    old.bounds.into_iter().for_each(|b| damage.add(b));
                }
            }
        }
        damage.merge(&replaced);
        // Glass shows what is under it, blurred: a change within its reach changes the glass.
        // Glass over glass passes it on, so repeat until nothing more is added.
        let mut added = vec![false; backdrops.len()];
        loop {
            let mut grew = false;
            for ((glass, reach), done) in backdrops.iter().zip(added.iter_mut()) {
                let reads = Rect::new(
                    glass.min.x - reach,
                    glass.min.y - reach,
                    glass.max.x + reach,
                    glass.max.y + reach,
                );
                if !*done && damage.rects().iter().any(|d| d.intersect(reads).is_some_and(|r| !r.is_empty()))
                {
                    // The glass and all it reads: a rectangle drawn again holds the blur's
                    // whole source, so the glass comes out as in a full frame.
                    damage.add(reads.intersect(viewport).unwrap_or(*glass));
                    *done = true;
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        damage.clip_to(viewport);
        plan.damage = damage;
        plan.released = std::mem::take(&mut self.released);
        plan.raster.sort_by_key(|r| !r.visible);
        self.drawn = drawn;
        self.scroll_hits = hits;
        plan
    }

    /// Walks `root` and the layers under it, parents before children, with an explicit stack
    /// rather than recursion: a layer tree nesting thousands deep is walked on any thread's
    /// stack.
    fn walk(&mut self, root: &Layer, parent: Within, w: &mut Walk<'_>) {
        let Some(first) = self.enter(root, parent, w) else { return };
        // The layers being walked, outermost first: each, the next child to walk, and what
        // its children are walked within and it closes after them.
        let mut stack: Vec<(&Layer, usize, Entered)> = vec![(root, 0, first)];
        while let Some((layer, next, entered)) = stack.last_mut() {
            let within = entered.within;
            match layer.children.get(*next) {
                Some(child) => {
                    *next += 1;
                    if let Some(e) = self.enter(child, within, w) {
                        stack.push((child, 0, e));
                    }
                }
                None => {
                    let Some((layer, _, entered)) = stack.pop() else { break };
                    self.leave(layer, entered, w);
                }
            }
        }
    }

    /// Walks `layer` itself, within its parent: its ops, tiles and what it draws. `None` when
    /// it is invisible (wholly transparent or clipped away), and nothing of it or its
    /// children is walked; otherwise what its children are walked within and what
    /// [`leave`](Self::leave) closes after them.
    fn enter(&mut self, layer: &Layer, parent: Within, w: &mut Walk<'_>) -> Option<Entered> {
        let Within {
            transform: parent,
            static_scale: parent_static_scale,
            opacity: parent_opacity,
            clip: parent_clip,
        } = parent;
        let (o_opacity, o_offset, o_scale) = match self.overrides.get(&layer.id) {
            Some(o) => (o.opacity.sample(w.now), o.offset.sample(w.now), o.scale.sample(w.now)),
            None => (1.0, Vec2::ZERO, 1.0),
        };
        let (l_affine, l_opacity) = if layer.ambient.is_empty() {
            (Affine::IDENTITY, 1.0)
        } else {
            crate::compositor::AmbientLoop::sample(&layer.ambient, w.loop_t)
        };
        let opacity = (layer.opacity * o_opacity * l_opacity).clamp(0.0, 1.0);
        let total_opacity = parent_opacity * opacity;
        if total_opacity <= 0.0 {
            // A pulse fading through zero must still come back.
            w.looping |= l_opacity <= 0.0 && parent_opacity > 0.0;
            return None;
        }
        let c = layer.local_box().center();
        let scale_about_center = Affine::translate(Vec2::new(-c.x, -c.y))
            .then(Affine::scale(o_scale, o_scale))
            .then(Affine::translate(c.to_vec2()));
        // A sticky layer moves with its container's scroll offset, in the same frame.
        let stuck = layer.sticky.map_or(Vec2::ZERO, |st| {
            st.offset(st.scroller.and_then(|id| self.scroll_offset(id)).unwrap_or(Vec2::ZERO))
        });
        let place = scale_about_center
            .then(Affine::translate(Vec2::new(
                layer.bounds.min.x + o_offset.x + stuck.x,
                layer.bounds.min.y + o_offset.y + stuck.y,
            )))
            .then(parent);
        let before = layer.transform.then(l_affine);
        let scroll = self.scroll_offset(layer.id).unwrap_or(Vec2::ZERO);
        // A projection: an affine one (no depth to it) is folded into the layer's transform;
        // a layer turned away with its back hidden is not drawn, nor is anything in it.
        let mut projected = None;
        let mut before = before;
        if let Some(p) = layer.projection {
            if !p.shows() {
                return None;
            }
            match p.matrix.to_affine() {
                Some(a) => before = before.then(Affine(a)),
                None => projected = Some(p.matrix),
            }
        }
        let mut static_scale = parent_static_scale * layer.transform.scale_factor();
        let (local_to_device, entered_flat) = match projected {
            None => (before.then(place), None),
            Some(m) => {
                // The layer as seen: its local space (after `before`) through the projection,
                // then placed. It is drawn flat into a picture covering its box and what it
                // draws past it, at the resolution the tilt magnifies it to.
                let to_device = m.then(&remedy_ui_core::Projective::from_affine(place.0));
                let local = layer.local_box();
                let drawn = match (layer.clip, layer.content_extent()) {
                    (None, Some(e)) => {
                        let e = e.translate(Vec2::new(-scroll.x, -scroll.y));
                        // Far-flung content is cut a box's size beyond the box.
                        let reach = Rect::new(
                            local.min.x - local.width(),
                            local.min.y - local.height(),
                            local.max.x + local.width(),
                            local.max.y + local.height(),
                        );
                        local.union(e.intersect(reach).unwrap_or(local))
                    }
                    _ => local,
                };
                let source = before.apply_rect(drawn);
                if source.is_empty() || !source.width().is_finite() || !source.height().is_finite() {
                    return None;
                }
                let corners = [
                    source.min,
                    Point::new(source.max.x, source.min.y),
                    source.max,
                    Point::new(source.min.x, source.max.y),
                    source.center(),
                ];
                let most =
                    corners.iter().filter_map(|c| to_device.magnification_at(*c)).fold(0.0f32, f32::max);
                let base = parent_static_scale.max(f32::MIN_POSITIVE);
                let side = source.width().max(source.height()).max(1.0);
                let k = (base * projection_sharpening(most / base))
                    .min(PROJECTION_MAX_SIDE / side)
                    .max(1.0 / 64.0);
                let k = quantize_scale(k);
                let (pw, ph) = (
                    (source.width() * k).ceil().max(1.0) as u32,
                    (source.height() * k).ceil().max(1.0) as u32,
                );
                // Local (after `before`) to the picture's pixels, and back.
                let to_picture =
                    Affine::translate(Vec2::new(-source.min.x, -source.min.y)).then(Affine::scale(k, k));
                let from_picture = remedy_ui_core::Projective::scale(1.0 / k, 1.0 / k)
                    .then(&remedy_ui_core::Projective::translate(source.min.x, source.min.y));
                let matrix = from_picture.then(&to_device);
                let screen = parent_clip.intersect(w.viewport);
                let region = screen.zip(to_device.map_rect(source)).and_then(|(s, d)| {
                    let d = Rect::new(
                        d.min.x.floor() - 1.0,
                        d.min.y.floor() - 1.0,
                        d.max.x.ceil() + 1.0,
                        d.max.y.ceil() + 1.0,
                    );
                    d.intersect(s)
                });
                let region = region.filter(|r| !r.is_empty())?;
                let picture = Rect::new(0.0, 0.0, pw as f32, ph as f32);
                // What of the picture shows: the frame's visible part mapped back, when the whole
                // of it is in front of the eye; else all of it.
                let shows = matrix
                    .inverse()
                    .and_then(|inv| {
                        let [a, b, c, d] = inv.map_quad(region)?;
                        let b = [b, c, d].into_iter().fold(Rect::from_points(a, a), |r, p| {
                            Rect::from_points(
                                Point::new(r.min.x.min(p.x), r.min.y.min(p.y)),
                                Point::new(r.max.x.max(p.x), r.max.y.max(p.y)),
                            )
                        });
                        let b = Rect::new(b.min.x - 2.0, b.min.y - 2.0, b.max.x + 2.0, b.max.y + 2.0);
                        b.intersect(picture)
                    })
                    .unwrap_or(picture);
                w.plan.ops.push(CompositeOp::PushProjection {
                    layer: layer.id,
                    matrix,
                    width: pw,
                    height: ph,
                    region,
                });
                static_scale = k * layer.transform.scale_factor();
                (before.then(to_picture), Some((region, picture, shows, matrix)))
            }
        };
        let content_to_device = Affine::translate(Vec2::new(-scroll.x, -scroll.y)).then(local_to_device);
        // A drifting loop moves by fractions of a pixel: snapping it would step.
        let content_to_device =
            if layer.ambient.is_empty() { snap(content_to_device) } else { content_to_device };
        let raster_scale = quantize_scale(static_scale);
        // Inside a projected layer, its picture is the frame and what of it shows the viewport.
        let (parent_clip, outer_viewport) = match entered_flat {
            Some((region, picture, shows, _)) => {
                w.flat.push(region);
                (picture, Some(std::mem::replace(&mut w.viewport, shows)))
            }
            None => (parent_clip, None),
        };

        let clip = match layer.clip {
            Some(_) => match local_to_device.apply_rect(layer.local_box()).intersect(parent_clip) {
                Some(r) if !r.is_empty() => r,
                _ => {
                    // Nothing of it shows: undo what a projection opened.
                    if let Some(v) = outer_viewport {
                        w.viewport = v;
                        w.flat.pop();
                        w.plan.ops.push(CompositeOp::PopProjection);
                    }
                    return None;
                }
            },
            None => parent_clip,
        };
        let order = w.order;
        w.order += 1;

        if layer.scroll.is_some() {
            w.hits.push((layer.id, w.on_frame(clip), static_scale.max(f32::MIN_POSITIVE)));
        }
        if let Some(radii) = layer.clip {
            w.plan.ops.push(CompositeOp::PushClip {
                transform: local_to_device,
                rect: layer.local_box(),
                radii,
            });
        }
        // The glass goes before the layer's own group: its root is the group around the layer,
        // and the layer's opacity fades it.
        let mut glass = None;
        if let Some(b) = layer.backdrop
            && let Some(device) = local_to_device.apply_rect(layer.local_box()).intersect(clip)
            && !device.is_empty()
        {
            w.plan.ops.push(CompositeOp::Backdrop {
                transform: local_to_device,
                rect: layer.local_box(),
                radii: b.radii,
                blur: b.blur,
                opacity,
            });
            // Inside a projected layer it is glass in the layer's picture, reading only what the
            // picture drew before it (the projection is its backdrop root): what it changes on
            // the frame is all of where the picture is drawn.
            let reach =
                if w.flat.is_empty() { CompositeOp::backdrop_reach(&local_to_device, b.blur) } else { 0.0 };
            w.backdrops.push((w.on_frame(device), reach));
            glass = Some(device);
        }
        let grouped = opacity < 1.0;
        if grouped {
            w.plan.ops.push(CompositeOp::PushOpacity(opacity));
        }
        // Filters take the layer and its children as one picture. Their region is known once
        // the children are walked; it is filled in then.
        let filter_at = w.plan.ops.len();
        let mut reach = 0.0;
        for f in &layer.filters {
            reach += CompositeOp::filter_reach(&local_to_device, f);
            w.plan.ops.push(CompositeOp::PushFilter {
                transform: local_to_device,
                filter: *f,
                region: Rect::ZERO,
            });
        }
        let filtered = !layer.filters.is_empty();
        if filtered {
            w.grow += reach;
            w.regions.push(None);
        }

        let mut bounds = None;
        // A new version that changes only part of the content: tiles away from that part
        // carry over, and only it is damage.
        let extent = layer.content_extent();
        let changed = self.content_change(layer, raster_scale, extent.unwrap_or(Rect::ZERO));
        if layer.hole {
            // Cleared, never rastered: the box, inside the clip around it.
            bounds = local_to_device.apply_rect(layer.local_box()).intersect(clip).filter(|r| !r.is_empty());
            if bounds.is_some() {
                let radii = layer.clip.unwrap_or(CornerRadii::ZERO);
                w.plan.ops.push(CompositeOp::Clear {
                    transform: local_to_device,
                    rect: layer.local_box(),
                    radii,
                });
            }
        } else if let Some(extent) = extent {
            let screen = clip.intersect(w.viewport);
            let inverse = content_to_device.inverse();
            let visible = screen
                .zip(inverse)
                .and_then(|(s, inv)| inv.apply_rect(s).intersect(extent))
                .filter(|r| !r.is_empty());
            bounds = content_to_device.apply_rect(extent).intersect(clip).filter(|r| !r.is_empty());
            w.looping |= !layer.ambient.is_empty() && visible.is_some();
            if let Some(visible) = visible {
                // One GPU texture and nothing else, outside any projection: composited
                // straight from the texture, with no tiles to raster.
                let direct = (w.flat.is_empty() && entered_flat.is_none() && layer.filters.is_empty())
                    .then(|| direct_texture(&layer.content))
                    .flatten();
                match direct {
                    Some(d) => {
                        self.drop_tiles(layer.id);
                        w.plan.ops.push(CompositeOp::Texture {
                            texture: d.texture,
                            transform: d.transform.then(content_to_device),
                            rect: d.rect,
                            radii: d.radii,
                            opacity: d.opacity,
                            blend: d.blend,
                        });
                    }
                    None => self.tiles(layer, extent, visible, content_to_device, raster_scale, clip, w),
                }
            }
        }
        // The glass is part of what the layer draws: it appearing, moving or going is damage.
        if let Some(g) = glass {
            bounds = Some(bounds.map_or(g, |b: Rect| b.union(g)));
        }
        if let (Some(b), Some(top)) = (bounds, w.regions.last_mut()) {
            *top = Some(top.map_or(b, |t| t.union(b)));
        }
        // Inside filter groups, what the layer draws reaches as far as their filters carry it.
        if w.grow > 0.0 {
            let g = w.grow;
            bounds = bounds.map(|b| Rect::new(b.min.x - g, b.min.y - g, b.max.x + g, b.max.y + g));
        }
        if let Some(c) = changed {
            let g = w.grow;
            let device = content_to_device.apply_rect(c).intersect(clip).filter(|r| !r.is_empty());
            let device = device.map(|b| Rect::new(b.min.x - g, b.min.y - g, b.max.x + g, b.max.y + g));
            let device = device.map(|d| w.on_frame(d));
            w.changed.insert(layer.id, device);
        }
        // Inside a projected layer (itself included), what it draws is on the frame
        // wherever the projection draws.
        bounds = bounds.map(|b| w.on_frame(b));
        w.drawn.insert(
            layer.id,
            Drawn {
                transform: content_to_device.0,
                projection: entered_flat.map(|(_, _, _, m)| m.0),
                opacity: total_opacity,
                clip: layer.clip.map(|_| clip),
                version: layer.content_version,
                order,
                raster_scale,
                bounds,
                backdrop: layer.backdrop,
                filters: layer.filters.clone(),
                hole: layer.hole,
            },
        );

        let was_scrolling = w.scrolling;
        w.scrolling |= layer.scroll.is_some();
        Some(Entered {
            within: Within { transform: content_to_device, static_scale, opacity: total_opacity, clip },
            was_scrolling,
            filter_at,
            reach,
            grouped,
            local_to_device,
            projected: outer_viewport,
        })
    }

    /// Closes what [`enter`](Self::enter) opened for `layer`, once its children are walked.
    fn leave(&mut self, layer: &Layer, entered: Entered, w: &mut Walk<'_>) {
        let Entered { was_scrolling, filter_at, reach, grouped, local_to_device, within, projected } =
            entered;
        w.scrolling = was_scrolling;
        self.scrollbars(layer, local_to_device, within.clip, w);
        if !layer.filters.is_empty() {
            w.grow -= reach;
            let drawn = w.regions.pop().flatten();
            let region = drawn
                .map(|d| Rect::new(d.min.x - reach, d.min.y - reach, d.max.x + reach, d.max.y + reach))
                .unwrap_or(Rect::ZERO);
            for op in w.plan.ops.iter_mut().skip(filter_at).take(layer.filters.len()) {
                if let CompositeOp::PushFilter { region: r, .. } = op {
                    *r = region;
                }
            }
            for _ in &layer.filters {
                w.plan.ops.push(CompositeOp::PopFilter);
            }
            if !region.is_empty() {
                w.backdrops.push((w.on_frame(region), 0.0));
                if let Some(top) = w.regions.last_mut() {
                    *top = Some(top.map_or(region, |t| t.union(region)));
                }
            }
        }
        if grouped {
            w.plan.ops.push(CompositeOp::PopOpacity);
        }
        if layer.clip.is_some() {
            w.plan.ops.push(CompositeOp::PopClip);
        }
        if let Some(viewport) = projected {
            w.viewport = viewport;
            w.flat.pop();
            w.plan.ops.push(CompositeOp::PopProjection);
        }
    }

    /// Where `layer`'s content changed since it was last walked (content space; empty when
    /// it did not), carrying the tiles elsewhere over to its new version. `None` when the
    /// change is not known to be bounded: everything changed.
    fn content_change(&mut self, layer: &Layer, raster_scale: f32, extent: Rect) -> Option<Rect> {
        let lt = self.grids.entry(layer.id).or_insert_with(|| LayerTiles::new(raster_scale));
        let (from, was, old) = lt.seen.replace((layer.content_version, extent, layer.content.clone()))?;
        if from == layer.content_version {
            return Some(Rect::ZERO);
        }
        // A new version of the same list asks for everything again (what it shows changed
        // outside it). Extent changes still let interior tiles with unchanged pixels carry over.
        if old == layer.content {
            return None;
        }
        let area = DisplayList::changed_area(&old, &layer.content)?;
        // Grids of earlier scales too: their tiles away from the change still stand in.
        for g in std::iter::once(&mut lt.current).chain(lt.older.iter_mut()) {
            g.carry_over(from, layer.content_version, was, extent, area);
        }
        // Let damage use the full old and new bounds if clipping changed with the extent.
        (was == extent).then_some(area)
    }

    /// Draws `layer`'s scroll bars over its content and children (inside its clip, before its
    /// group closes), as fills the renderers draw, and notes them for damage.
    fn scrollbars(&mut self, layer: &Layer, local_to_device: Affine, clip: Rect, w: &mut Walk<'_>) {
        let (Some(content), Some(bars)) = (layer.scroll, layer.scrollbars) else { return };
        let Some(s) = self.scrollers.get(&layer.id) else { return };
        let since = s.moved_at.map(|t| w.now.saturating_sub(t));
        let alpha = bars.alpha(since);
        if alpha <= 0.0 {
            return;
        }
        // Overlay bars fading out need the next frames.
        if alpha < 1.0 || since.is_some_and(|t| t <= Scrollbars::LINGER) {
            w.plan.animating |= bars.visibility != remedy_ui_core::ScrollbarVisibility::Always;
        }
        let offset = Vec2::new(s.x.offset, s.y.offset);
        let parts = bars.parts(layer.bounds.size(), content, offset);
        let radii = CornerRadii::all(bars.width / 2.0);
        let mut device: Option<Rect> = None;
        let mut look = [0u32; 9];
        look[8] = alpha.to_bits();
        for (n, (track, thumb)) in parts.into_iter().flatten().enumerate() {
            if bars.track.a > 0.0 {
                let color = bars.track.with_alpha(bars.track.a * alpha);
                w.plan.ops.push(CompositeOp::Fill { transform: local_to_device, rect: track, radii, color });
            }
            // The thumb sits inside its track with a quarter of the width around it, as thin
            // overlay bars do.
            let inset = (bars.width / 4.0).min(2.0);
            let thumb = thumb.deflate(remedy_ui_core::Insets::all(inset));
            let color = bars.thumb.with_alpha(bars.thumb.a * alpha);
            let r = CornerRadii::all((bars.width / 2.0 - inset).max(0.0));
            w.plan.ops.push(CompositeOp::Fill { transform: local_to_device, rect: thumb, radii: r, color });
            let d = local_to_device.apply_rect(track);
            device = Some(device.map_or(d, |u: Rect| u.union(d)));
            let at = [thumb.min.x, thumb.min.y, thumb.max.x, thumb.max.y].map(f32::to_bits);
            if let Some(slot) = look.get_mut(n * 4..n * 4 + 4) {
                slot.copy_from_slice(&at);
            }
        }
        if let Some(d) = device.and_then(|d| d.intersect(clip)) {
            w.bars.insert(layer.id, (w.on_frame(d), look));
        }
    }

    /// Lets go of every tile `id` holds (its content is composited straight from a texture
    /// now); the content it last saw stays, so damage keeps working.
    fn drop_tiles(&mut self, id: LayerId) {
        let Some(lt) = self.grids.get_mut(&id) else { return };
        if lt.current.keys().next().is_none() && lt.older.is_empty() {
            return;
        }
        let scale = lt.current.raster_scale;
        for g in std::iter::once(&lt.current).chain(lt.older.iter()) {
            self.released.extend(g.keys().map(|k| (id, k)));
        }
        lt.current = crate::compositor::tiles::TileGrid::new(scale);
        lt.older.clear();
    }

    #[allow(clippy::too_many_arguments)]
    fn tiles(
        &mut self,
        layer: &Layer,
        extent: Rect,
        visible: Rect,
        to_device: Affine,
        raster_scale: f32,
        clip: Rect,
        w: &mut Walk<'_>,
    ) {
        let lt = self.grids.entry(layer.id).or_insert_with(|| LayerTiles::new(raster_scale));
        lt.rescale(raster_scale);
        let LayerTiles { current: grid, older, .. } = lt;
        // Inside a scroll container, prefetch one tile beyond what is visible in every
        // direction; content under a fixed clip only shows what is visible now.
        let e = grid.content_edge();
        let around = Rect::new(visible.min.x - e, visible.min.y - e, visible.max.x + e, visible.max.y + e);
        let prefetch = if w.scrolling || layer.scroll.is_some() {
            around.intersect(extent).unwrap_or(visible)
        } else {
            visible
        };
        let px = tile_pixels(raster_scale);
        let shown = grid.cells_in(visible);
        grid.wanted = grid.cells_in(prefetch);
        // During zoom, budget visible work nearest the viewport center first.
        // Otherwise, use the grid's existing row order without collecting or sorting.
        let zooming = !older.is_empty();
        let mut zoom_cells = Vec::new();
        let row_order = if zooming {
            zoom_cells.extend(grid.wanted.cells());
            let mid = visible.center();
            zoom_cells.sort_by_cached_key(|&cell| {
                let center = grid.tile_rect(cell, extent).center();
                let (dx, dy) = (center.x - mid.x, center.y - mid.y);
                (!shown.contains(cell), (dx * dx + dy * dy).to_bits())
            });
            Default::default()
        } else {
            grid.wanted
        };
        // Older grids nearest the new scale stand in best.
        let target = raster_scale.max(f32::MIN_POSITIVE).log2();
        older.sort_by(|a, b| {
            let da = (a.raster_scale.log2() - target).abs();
            let db = (b.raster_scale.log2() - target).abs();
            da.total_cmp(&db)
        });
        let mut used = vec![false; older.len()];
        for cell in zoom_cells.into_iter().chain(row_order.cells()) {
            let rect = grid.tile_rect(cell, extent);
            if rect.is_empty() {
                continue;
            }
            let is_visible = shown.contains(cell);
            let ready = grid.valid.get(&cell) == Some(&layer.content_version);
            if !ready {
                let width = ((rect.width() * raster_scale).ceil() as u32).clamp(1, px);
                let height = ((rect.height() * raster_scale).ceil() as u32).clamp(1, px);
                let cost = u64::from(width) * u64::from(height);
                let stand_in = if zooming && is_visible {
                    older
                        .iter()
                        .enumerate()
                        .find_map(|(i, g)| g.covering(rect, extent, layer.content_version).map(|c| (i, c)))
                } else {
                    None
                };
                let affordable = w.spent == 0 || w.spent.saturating_add(cost) <= w.allowance;
                let raster = match (zooming, is_visible) {
                    // Nothing changes scale: raster as content asks.
                    (false, _) => true,
                    // On screen with nothing to stand in: never held back.
                    (true, true) if stand_in.is_none() => true,
                    (true, true) => affordable,
                    // Prefetch at a new scale waits until what shows is done.
                    (true, false) => w.plan.pending == 0 && affordable,
                };
                if raster {
                    if zooming {
                        w.spent = w.spent.saturating_add(cost);
                        if is_visible {
                            let device = to_device.apply_rect(rect).intersect(clip);
                            let device = device.map(|d| w.on_frame(d));
                            device.into_iter().for_each(|d| w.replaced.add(d));
                        }
                    }
                    w.plan.raster.push(TileRequest {
                        layer: layer.id,
                        key: grid.key(cell),
                        rect,
                        raster_scale,
                        width,
                        height,
                        content: layer.content.clone(),
                        visible: is_visible,
                    });
                    grid.valid.insert(cell, layer.content_version);
                } else if let Some((i, covering)) = stand_in {
                    if let Some(u) = used.get_mut(i) {
                        *u = true;
                    }
                    w.plan.pending += 1;
                    if let Some(g) = older.get(i) {
                        for c in covering {
                            let tile = g.tile_rect(c, extent);
                            let Some(area) = tile.intersect(rect).filter(|a| !a.is_empty()) else { continue };
                            w.reused_tiles += 1;
                            w.plan.ops.push(CompositeOp::Tile {
                                layer: layer.id,
                                key: g.key(c),
                                transform: to_device,
                                rect: tile,
                                raster_scale: g.raster_scale,
                                area,
                            });
                        }
                    }
                    continue;
                } else {
                    w.deferred += 1;
                    continue;
                }
            }
            if is_visible {
                w.reused_tiles += usize::from(ready);
                w.plan.ops.push(CompositeOp::Tile {
                    layer: layer.id,
                    key: grid.key(cell),
                    transform: to_device,
                    rect,
                    raster_scale,
                    area: rect,
                });
            }
        }
        // Grids that stood in for nothing this frame have done their job.
        let mut i = 0;
        let released = &mut self.released;
        older.retain(|g| {
            let keep = used.get(i).copied().unwrap_or(false);
            i += 1;
            if !keep {
                released.extend(g.keys().map(|k| (layer.id, k)));
            }
            keep
        });
    }
}

/// A layer's content that is one GPU texture ([`direct_texture`]).
struct Direct {
    texture: crate::paint::ExternalTexture,
    rect: Rect,
    radii: CornerRadii,
    /// The texture's space to the layer's content space.
    transform: Affine,
    opacity: f32,
    blend: crate::paint::Blend,
}

/// The texture a layer's content is, when that content is exactly one
/// [`Item::Texture`](crate::paint::Item::Texture), perhaps inside transforms and one group
/// (an opacity, a blend mode).
fn direct_texture(content: &crate::paint::DisplayList) -> Option<Direct> {
    use crate::paint::{Blend, Item};
    let mut transforms: Vec<Affine> = Vec::new();
    let mut group: Option<(f32, Blend)> = None;
    let mut group_open = false;
    let mut found: Option<Direct> = None;
    for item in content.items() {
        match item {
            Item::PushTransform(t) => {
                // Inside the transforms already open: `t` first, then them.
                let outer = transforms.last().copied().unwrap_or(Affine::IDENTITY);
                transforms.push(t.then(outer));
            }
            Item::PopTransform => {
                transforms.pop()?;
            }
            Item::PushLayer { opacity, blend } if group.is_none() && found.is_none() => {
                group = Some((*opacity, *blend));
                group_open = true;
            }
            Item::PopLayer if group_open => group_open = false,
            Item::Texture { texture, rect, radii } if found.is_none() && !rect.is_empty() => {
                let (opacity, blend) = group.filter(|_| group_open).unwrap_or((1.0, Blend::Normal));
                found = Some(Direct {
                    texture: *texture,
                    rect: *rect,
                    radii: *radii,
                    transform: transforms.last().copied().unwrap_or(Affine::IDENTITY),
                    opacity,
                    blend,
                });
            }
            _ => return None,
        }
    }
    found.filter(|_| transforms.is_empty() && !group_open)
}

/// The logical size of a window in device pixels at `scale`.
pub fn logical_size(width: u32, height: u32, scale: f32) -> Size {
    let s = if scale > 0.0 { scale } else { 1.0 };
    Size::new(width as f32 / s, height as f32 / s)
}
