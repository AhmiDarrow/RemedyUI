//! The frame pipeline: style, layout, bounds, paint chunks, layers and semantics, each
//! redone only for what changed.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::compositor::{Layer, LayerId, LayerTree, ScrollSnap, SnapPoint};
use crate::paint::{Affine, Brush, DisplayList, GlyphRun, Item};
use remedy_ui_core::a11y::{Role, Semantics};
use remedy_ui_core::style::{BorderStyle, States, StyleKey};
use remedy_ui_core::tree::{Dirty, ElementId};
use remedy_ui_core::{Color, CornerRadii, Insets, Point, Rect, Size, Vec2};
use remedy_ui_text::{Antialias, Hinting, Paragraph};

use crate::view::element::{ElData, Inner, PaintCx, Ui, root_key};

/// What one frame produced.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    /// The layers to commit; `None` when nothing visible changed.
    pub layers: Option<LayerTree>,
    /// Scroll containers by layer, for routing scroll offsets back with
    /// [`Ui::set_scroll_offset`].
    pub scrollers: Vec<(LayerId, ElementId)>,
}

/// What one frame did, for the performance overlay and tests ([`Ui::last_frame_stats`]).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FrameStats {
    /// Elements whose style was resolved again.
    pub restyled: usize,
    /// Elements laid out again (the dirty ones; their subtrees follow inside layout).
    pub laid_out: usize,
    /// Elements whose paint chunks were recorded again, in id order.
    pub repainted: Vec<ElementId>,
    /// The layers were assembled again.
    pub layers: bool,
    /// The accessibility tree was brought up to date.
    pub semantics: bool,
}

/// Tile work for the last frame drawn by the window's renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderingStats {
    /// Visible and prefetch tiles rastered this frame.
    pub rastered_tiles: usize,
    /// Cached tile draws, including pieces drawn from older-scale tiles.
    pub reused_tiles: usize,
    /// Visible tiles still waiting for raster at the current scale.
    pub pending_tiles: usize,
    /// Elapsed time inside tile raster. On GPU this is host-side time, including submission.
    pub raster_time: std::time::Duration,
}

#[derive(Default)]
pub(crate) struct FrameState {
    lists: HashMap<LayerId, (Arc<DisplayList>, u64)>,
    pub(crate) bounds_stale: bool,
    scrollers: Vec<(LayerId, ElementId)>,
    stickies: HashMap<ElementId, crate::compositor::Sticky>,
    /// The device-grid boxes' map, kept between frames so each frame reuses its memory.
    boxes: HashMap<ElementId, (Size, Rect)>,
}

/// What a sticky element sticks within, for the bounds walk: its nearest scroll container
/// (the window when none), and its parent's box.
#[derive(Clone, Copy)]
struct StickCx {
    scroller: Option<LayerId>,
    viewport: Size,
    /// Window coordinates to the container's content space.
    to_content: Vec2,
    /// The container's scroll offset.
    offset: Vec2,
    /// The parent's content box, in window coordinates.
    within: Rect,
}

/// The physical sides an element sticks to (start and end following its parent's direction,
/// right to left when `parent_rtl` says so), from its style sheet or its layout; `None` when
/// it is not sticky.
fn sticky_sides(
    d: &ElData,
    parent_rtl: impl FnOnce() -> bool,
) -> Option<remedy_ui_core::style::StickyInsets> {
    let side = |v: f32| v.is_finite().then_some(v);
    let sheet = d.resolved.sticky.sticks();
    let s = if sheet {
        d.resolved.sticky
    } else if d.layout.position == remedy_ui_core::layout::Position::Sticky {
        let i = d.layout.inset;
        remedy_ui_core::style::StickyInsets {
            top: side(i.top),
            end: side(i.end),
            bottom: side(i.bottom),
            start: side(i.start),
        }
    } else {
        return None;
    };
    let physical = d.layout.inset_physical && !sheet;
    Some(if !physical && parent_rtl() {
        remedy_ui_core::style::StickyInsets { start: s.end, end: s.start, ..s }
    } else {
        s
    })
}

/// The layer that moves a sticky element.
fn sticky_id(id: ElementId) -> LayerId {
    LayerId(root_key(id).wrapping_mul(4).wrapping_add(3) | (1 << 61))
}

/// The layer id of a scroll container's viewport and of its content.
pub(crate) fn scroll_ids(id: ElementId) -> (LayerId, LayerId) {
    let k = root_key(id);
    (LayerId(k.wrapping_mul(4).wrapping_add(1)), LayerId(k.wrapping_mul(4).wrapping_add(2)))
}

/// The layer ids of an isolated element: its clip, and its content inside.
pub(crate) fn isolate_ids(id: ElementId) -> (LayerId, LayerId) {
    let k = root_key(id);
    let clip = LayerId(k.wrapping_mul(4).wrapping_add(3));
    (clip, LayerId(clip.0 | (1 << 62)))
}

/// The layer that projects a 3D-transformed element.
fn space_id(id: ElementId) -> LayerId {
    let (clip, _) = isolate_ids(id);
    LayerId(clip.0 | (1 << 62) | (1 << 61))
}

/// A paint segment after a child layer: keeps paint order around scroll containers.
fn segment_id(owner: LayerId, n: u64) -> LayerId {
    LayerId((owner.0.wrapping_mul(1_000_003) ^ n.wrapping_mul(0x9E37_79B9)) | (1 << 63))
}

/// The brush that draws gradient `g` over a box `size` large at the origin, its theme roles
/// resolved under `theme`: what an element's `background_layers` paint.
///
/// ```
/// use remedy_ui_core::Size;
/// use remedy_ui_engine::paint::Brush;
/// use remedy_ui_core::style::{Gradient, Theme};
///
/// let g = Gradient::parse("radial-gradient(ellipse at center, #fff, transparent)").unwrap();
/// let b = remedy_ui_engine::view::gradient_brush(&g, Size::new(200.0, 100.0), &Theme::dark_forest());
/// assert!(matches!(b, Brush::Elliptical { .. }));
/// ```
pub fn gradient_brush(
    g: &remedy_ui_core::style::Gradient,
    size: Size,
    theme: &remedy_ui_core::style::Theme,
) -> Brush {
    use remedy_ui_core::style::GradientGeometry as G;
    let stops: Vec<_> = g
        .stops_in(theme, size)
        .into_iter()
        .map(|(offset, color)| crate::paint::Stop { offset, color })
        .collect();
    match g.geometry(size) {
        G::Linear { start, end } => Brush::Linear { start, end, stops },
        G::Radial { center, radii } if radii.x == radii.y => Brush::Radial { center, radius: radii.x, stops },
        G::Radial { center, radii } => Brush::Elliptical { center, radii, stops },
        G::Conic { center, start_angle } => Brush::Conic { center, start_angle, stops },
        // GradientGeometry is non_exhaustive; a kind this view does not know draws its first color.
        _ => Brush::Solid(g.stops_in(theme, size).first().map_or(Color::TRANSPARENT, |s| s.1)),
    }
}

pub(crate) fn text_style_for(d: &ElData, theme: &remedy_ui_core::style::Theme) -> remedy_ui_text::TextStyle {
    {
        let mut v_ = remedy_ui_text::TextStyle::default();
        v_.families = theme.families(d.resolved.mono, d.resolved.heading);
        // The person's text size scales every text (a theme's `text_scale`, 1 as designed).
        let size = d.resolved.text_size * theme.text_scale.clamp(0.5, 4.0);
        v_.letter_spacing = d.resolved.letter_spacing.px(size);
        v_.transform = d.resolved.text_transform;
        v_.line_height = d.resolved.line_height;
        v_.size = size;
        v_.weight = d.resolved.weight;
        v_.color = d.resolved.foreground;
        v_
    }
}

/// What recording an element's paint gave: the list, whether its painter asked for the next
/// frame, and why its painter failed, if it did.
type Recorded = (DisplayList, bool, Option<String>, crate::view::ambient::PaintAsk);

#[allow(clippy::too_many_arguments, reason = "the frame's state a chunk is recorded with")]
fn record(
    d: &ElData,
    rtl: bool,
    size: Size,
    boxed: Rect,
    shown: Option<std::ops::Range<f32>>,
    theme: &remedy_ui_core::style::Theme,
    engine: &mut remedy_ui_text::TextEngine,
    focused: bool,
    scale: f32,
    time: std::time::Duration,
    reduced_motion: bool,
    ambient_rate: Option<crate::view::AmbientRate>,
    motion_off: bool,
    power_saving: bool,
    input_idle: std::time::Duration,
    window_focused: bool,
) -> Recorded {
    let mut ask = crate::view::ambient::PaintAsk::default();
    let mut failed = None;
    let mut next_frame = false;
    let mut list = DisplayList::new();
    let s = &d.resolved;
    let rect = Rect::from_origin_size(Point::ZERO, size);
    let radii = corners(s, rtl);
    // The box's own drawing on the device grid, as browsers draw backgrounds and borders.
    // A see-through element leaves a hole in the composite. Its drawing is
    // recorded in the inner layer, where a background would fill the hole again.
    if !d.see_through {
        if s.background.a > 0.0 {
            list.fill_rounded(boxed, radii, Brush::Solid(s.background));
        }
        // The last layer is the lowest, as CSS stacks `background-image`.
        for g in s.background_layers.iter().rev() {
            let brush = gradient_brush(g, boxed.size(), theme);
            list.push(Item::PushTransform(Affine::translate(boxed.min.to_vec2())));
            list.fill_rounded(Rect::from_origin_size(Point::ZERO, boxed.size()), radii, brush);
            list.push(Item::PopTransform);
        }
    }
    if s.has_border_sides() {
        side_borders(&mut list, boxed, radii, s, rtl, scale);
    } else if s.border_width > 0.0 && s.border.a > 0.0 {
        let w = crisp_width(s.border_width, scale);
        match s.border_style {
            BorderStyle::Solid => list.border(boxed, radii, w, s.border),
            style => list.push(broken_border(boxed, radii, w, s.border, style)),
        }
    }
    let content = rect.deflate(s.inner_insets());
    if let Some(slot) = &d.text {
        let mut slot = slot.borrow_mut();
        slot.rtl = rtl;
        let p = slot.paragraph(engine, Some(content.width().max(0.0)));
        let x = content.min.x + p.x_offset(content.width());
        // A huge paragraph laid out lazily draws the lines that show and a window's height
        // more on each side; scrolling out of them paints again ([`lazy_text_moved`]).
        let band = p.is_lazy().then(|| {
            let shown = shown.unwrap_or(0.0..0.0);
            let (a, b) = (shown.start - content.min.y, shown.end - content.min.y);
            let margin = (b - a).max(600.0);
            (a - margin)..(b + margin)
        });
        slot.painted = band.clone().map(|b| (b, p.height()));
        let origin = Point::new(x, content.min.y);
        // A span's fill sits under its highlight, so a selection stays visible on a chip.
        match &band {
            Some(band) => span_backgrounds_in(&mut list, &p, origin, band.clone()),
            None => span_backgrounds(&mut list, &p, origin),
        }
        // Marked and selected text show their highlights under the glyphs.
        let tokens = theme.derive();
        for r in &d.marks {
            for rect in p.selection_rects(r.clone()) {
                list.fill_rect(rect.translate(origin.to_vec2()), Brush::Solid(tokens.mark));
            }
        }
        if let Some(r) = d.sel.clone() {
            for rect in p.selection_rects(r) {
                list.fill_rect(rect.translate(origin.to_vec2()), Brush::Solid(tokens.selected));
            }
        }
        match &band {
            Some(band) => glyphs_in(&mut list, &p, origin, s.foreground, band.clone()),
            None => glyphs(&mut list, &p, origin, s.foreground),
        }
        // Pictures in the text, in their objects' boxes.
        if !d.inline_images.is_empty() {
            let objects = match &band {
                Some(band) => p.inline_objects_in(band.clone()),
                None => p.inline_objects(),
            };
            for (id, r) in objects {
                if let Some(img) = d.inline_images.iter().find(|i| i.id == id) {
                    list.push(crate::paint::Item::Image {
                        image: img.image.clone(),
                        rect: r.translate(remedy_ui_core::Vec2::new(x, content.min.y)),
                        radii: CornerRadii::ZERO,
                        sampling: crate::paint::Sampling::Linear,
                    });
                }
            }
        }
    }
    if let Some(field) = &d.field {
        let mut f = field.borrow_mut();
        if f.rtl != rtl {
            f.rtl = rtl;
            f.invalidate();
        }
        drop(f);
        // The snapped box's corner is on the device grid: the caret is drawn on it too.
        field.borrow_mut().paint(&mut list, content, s, theme, engine, focused, boxed.min);
    }
    if let Some(painter) = &d.painter {
        let mut cx = PaintCx {
            list: &mut list,
            size,
            pixel_box: boxed,
            style: s,
            theme,
            states: d.states,
            scale,
            next_frame: false,
            rtl,
            time,
            reduced_motion,
            engine,
            ambient_rate,
            last_tick: d.ambient_last,
            motion_off,
            power_saving,
            input_idle,
            window_focused,
            ask: crate::view::ambient::PaintAsk::default(),
        };
        // A painter that panics is contained: its element is reported to its error
        // boundary after the frame, and the frame goes on without its drawing.
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let tracked = d.paint_watch.as_ref().is_some_and(|w| w.track(|| painter(&mut cx)).is_ok());
            if !tracked {
                painter(&mut cx);
            }
        }));
        match ran {
            Ok(()) => {
                next_frame = cx.next_frame;
                ask = cx.ask;
            }
            Err(p) => failed = Some(remedy_ui_core::reactive::panic_message(p.as_ref())),
        }
    }
    (list, next_frame, failed, ask)
}

/// What an element tells assistive technology: its own semantics, or what its text or field
/// implies, plus disabled, click and focus from its state.
pub(crate) fn composed_semantics(
    d: &ElData,
    is_root: bool,
    focusable: bool,
    pseudo: Option<remedy_ui_text::Pseudo>,
) -> Semantics {
    let mut s = match &d.semantics {
        // What the app names an element is a string it translates (unless it said the
        // element's text is data), so a pseudo-locale rewrites it for readers too.
        Some(s) => match pseudo.filter(|_| !d.data_text) {
            Some(p) => s.clone().map_text(|t| p.apply_str(t)),
            None => s.clone(),
        },
        None if is_root => Semantics::new(Role::Window),
        None => match (&d.text, &d.field) {
            (Some(t), _) => Semantics::new(Role::Label).label(crate::view::element::with_alts(
                &t.borrow().shown(),
                &d.inline_images,
                None,
            )),
            (None, Some(f)) => match pseudo {
                // The field's label is the app's; its value is what people typed.
                Some(p) => f.borrow().semantics().map_text(|t| p.apply_str(t)),
                None => f.borrow().semantics(),
            },
            _ => Semantics::new(Role::Group),
        },
    };
    if d.states.contains(States::DISABLED) {
        s = s.disabled(true);
    }
    if d.click.is_some() && d.semantics.is_none() {
        s = s.action(remedy_ui_core::a11y::Action::Click);
    }
    if focusable {
        s = s.action(remedy_ui_core::a11y::Action::Focus);
    }
    s
}

thread_local! {
    /// The hinting and edges glyphs are drawn with in the frame being built.
    static GLYPH_STYLE: std::cell::Cell<(Hinting, Antialias)> = const { std::cell::Cell::new((Hinting::Full, Antialias::Grayscale)) };
}

/// Part way from one fill to another. A clear fill takes the other's color, so a hover that
/// appears over nothing does not pass through grey.
fn fade(from: Color, to: Color, t: f32) -> Color {
    let from = if from.a == 0.0 { to.with_alpha(0.0) } else { from };
    let to = if to.a == 0.0 { from.with_alpha(0.0) } else { to };
    from.mix_oklab(to, t)
}

/// Adds a paragraph's glyph runs at `origin`. Run colors come from the paragraph's spans;
/// `default` is the element's text color.
pub(crate) fn glyphs(list: &mut DisplayList, p: &Paragraph, origin: Point, default: Color) {
    draw_runs(list, p.glyph_runs(), origin, default);
}

/// Draws the filled backgrounds of `p`'s spans at `origin`, under any highlight.
pub(crate) fn span_backgrounds(list: &mut DisplayList, p: &Paragraph, origin: Point) {
    paint_backgrounds(list, p.glyph_runs(), origin);
}

/// The span backgrounds of the lines of `p` that reach into `ys`.
pub(crate) fn span_backgrounds_in(
    list: &mut DisplayList,
    p: &Paragraph,
    origin: Point,
    ys: std::ops::Range<f32>,
) {
    paint_backgrounds(list, p.glyph_runs_in(ys), origin);
}

fn paint_backgrounds(list: &mut DisplayList, runs: Vec<remedy_ui_text::GlyphRunInfo>, origin: Point) {
    for run in runs {
        let Some(bg) = run.background else { continue };
        if bg.color.a <= 0.0 {
            continue;
        }
        let rect = bg.rect.translate(origin.to_vec2());
        if rect.is_empty() {
            continue;
        }
        let radii = CornerRadii::all(bg.radius).fit(rect.size());
        list.fill_rounded(rect, radii, Brush::Solid(bg.color));
    }
}

/// Draws the lines of `p` that reach into the band `ys` of its own y: for a huge paragraph
/// laid out lazily, the part that shows.
pub(crate) fn glyphs_in(
    list: &mut DisplayList,
    p: &Paragraph,
    origin: Point,
    default: Color,
    ys: std::ops::Range<f32>,
) {
    draw_runs(list, p.glyph_runs_in(ys), origin, default);
}

fn draw_runs(list: &mut DisplayList, runs: Vec<remedy_ui_text::GlyphRunInfo>, origin: Point, default: Color) {
    let (hinting, antialias) = GLYPH_STYLE.with(std::cell::Cell::get);
    for run in runs {
        let color = if run.color == Color::BLACK { default } else { run.color };
        for bar in [run.underline, run.strikethrough].into_iter().flatten() {
            list.fill_rect(bar.translate(origin.to_vec2()), Brush::Solid(color));
        }
        list.push(Item::Glyphs(GlyphRun {
            font: run.font,
            size: run.size,
            color,
            glyphs: run.glyphs.iter().map(|g| (g.id, Point::new(origin.x + g.x, origin.y + g.y))).collect(),
            hinting,
            antialias,
        }));
    }
}

struct Builder {
    id: LayerId,
    bounds: Rect,
    scroll: Option<Size>,
    origin: Vec2,
    follow: Option<crate::compositor::ScrollFollow>,
    snap: Option<ScrollSnap>,
    bars: Option<crate::compositor::Scrollbars>,
    list: DisplayList,
    /// Push items open in `list`, re-opened when a segment starts.
    open: Vec<Item>,
    children: Vec<Layer>,
    /// Sticky elements' layers: drawn over the rest, as CSS paints positioned boxes after
    /// the flow, so content scrolling under a stuck header stays under it.
    stuck: Vec<Layer>,
    segments: u64,
}

impl Builder {
    fn new(id: LayerId, bounds: Rect) -> Self {
        Builder {
            id,
            bounds,
            scroll: None,
            origin: Vec2::ZERO,
            follow: None,
            snap: None,
            bars: None,
            list: DisplayList::new(),
            open: Vec::new(),
            children: Vec::new(),
            stuck: Vec::new(),
            segments: 0,
        }
    }

    fn push(&mut self, item: Item) {
        self.open.push(item.clone());
        self.list.push(item);
    }

    fn pop(&mut self, item: Item) {
        self.open.pop();
        self.list.push(item);
    }

    /// Closes the current segment so a child layer can go above it, and opens the next.
    fn split(&mut self, state: &mut FrameState) {
        for item in self.open.iter().rev() {
            self.list.push(match item {
                Item::PushClip { .. } => Item::PopClip,
                Item::PushLayer { .. } => Item::PopLayer,
                Item::PushFilter(_) => Item::PopFilter,
                _ => Item::PopTransform,
            });
        }
        let list = std::mem::take(&mut self.list);
        let seg = segment_id(self.id, self.segments);
        self.segments += 1;
        let local = Rect::from_origin_size(Point::ZERO, self.bounds.size());
        if !list.is_empty() {
            self.children.push(finish(state, seg, local, list));
        }
        for item in self.open.clone() {
            self.list.push(item);
        }
    }

    fn finish_into(mut self, state: &mut FrameState) -> Layer {
        for item in self.open.iter().rev() {
            self.list.push(match item {
                Item::PushClip { .. } => Item::PopClip,
                Item::PushLayer { .. } => Item::PopLayer,
                Item::PushFilter(_) => Item::PopFilter,
                _ => Item::PopTransform,
            });
        }
        self.open.clear();
        // A layer cut around child layers paints its own content below all of them, so what
        // came after the last child goes above it as one more segment, keeping tree order.
        let own = if self.segments > 0 {
            let rest = std::mem::take(&mut self.list);
            if !rest.is_empty() {
                let seg = segment_id(self.id, self.segments);
                let local = Rect::from_origin_size(Point::ZERO, self.bounds.size());
                self.children.push(finish(state, seg, local, rest));
            }
            DisplayList::new()
        } else {
            self.list
        };
        let mut layer = finish(state, self.id, self.bounds, own);
        self.children.append(&mut self.stuck);
        layer.children = self.children.into_iter().map(Arc::new).collect();
        if let Some(c) = self.scroll {
            layer = layer.scrolling(c);
            layer.scroll_origin = self.origin;
        }
        layer.scroll_follow = self.follow;
        layer.scroll_snap = self.snap;
        layer.scrollbars = self.bars;
        layer
    }
}

/// A layer whose version moves only when its list changed since the last frame.
fn finish(state: &mut FrameState, id: LayerId, bounds: Rect, list: DisplayList) -> Layer {
    let (content, version) = match state.lists.get(&id) {
        Some((old, v)) if **old == list => (old.clone(), *v),
        Some((_, v)) => (Arc::new(list), v + 1),
        None => (Arc::new(list), 0),
    };
    state.lists.insert(id, (content.clone(), version));
    let mut layer = Layer::new(id, bounds, DisplayList::new());
    layer.content = content;
    layer.content_version = version;
    layer
}

struct Walk<'a> {
    inner: &'a Inner,
    state: &'a mut FrameState,
    rects: &'a HashMap<ElementId, Rect>,
    /// Boxes on the device grid ([`snapped_box`]), for clips.
    boxes: &'a HashMap<ElementId, (Size, Rect)>,
    stickies: &'a HashMap<ElementId, crate::compositor::Sticky>,
    /// [`Walk::layers_below`] answers this frame, so nested filtered elements each walk a
    /// subtree once, not once per filtered ancestor.
    layered: HashMap<ElementId, bool>,
    /// The 3D space being drawn ([`El::preserve_3d`](crate::view::El::preserve_3d)): its root
    /// element and where that one's flat box is in the layer its space's layers go in.
    space: Option<(ElementId, Point)>,
    /// The layers of the turned elements in that space, with their depths, taken out of their
    /// parents' pictures to be drawn farthest first beside the root's.
    hoisted: Vec<(f32, Layer)>,
}

/// The corners of a box styled `s`, physical: start and end swapped in right-to-left layout.
pub(crate) fn corners(s: &remedy_ui_core::style::ResolvedStyle, rtl: bool) -> CornerRadii {
    if rtl { s.corners.mirrored() } else { s.corners }
}

impl Walk<'_> {
    /// True when `d` is laid out right to left.
    fn rtl(&self, d: &ElData) -> bool {
        self.inner.layout.is_rtl(d.node)
    }

    /// Paints `id` (at `rect`, relative to its parent) and its subtree into `b`. `origin` is
    /// where the parent sits in `b`'s layer: a scroll container inside becomes a layer at
    /// its full offset there, while drawing nests transforms relative to each parent.
    fn element(&mut self, b: &mut Builder, id: ElementId, origin: Point) {
        crate::view::deep::deeper(|| self.element_here(b, id, origin));
    }

    /// [`Walk::element`], on this stack.
    fn element_here(&mut self, b: &mut Builder, id: ElementId, origin: Point) {
        if let Some(st) = self.stickies.get(&id).copied() {
            // A layer the compositor moves as the container scrolls, holding all the element
            // draws (its shadow and focus ring too), in `b`'s space and with what is open there.
            let mut sb = Builder::new(sticky_id(id), Rect::from_origin_size(Point::ZERO, b.bounds.size()));
            for item in b.open.clone() {
                sb.push(item);
            }
            self.element_placed(&mut sb, id, origin);
            let mut layer = sb.finish_into(self.state);
            layer.sticky = Some(st);
            b.stuck.push(layer);
            return;
        }
        self.element_placed(b, id, origin);
    }

    /// [`Walk::element_here`] for an element drawn where layout put it.
    fn element_placed(&mut self, b: &mut Builder, id: ElementId, origin: Point) {
        let Some(d) = self.inner.els.get(&id) else { return };
        let Some(rect) = self.rects.get(&id).copied() else { return };
        let at = Point::new(origin.x + rect.min.x, origin.y + rect.min.y);
        let opacity = d.resolved.opacity;
        if opacity <= 0.0 || d.hidden {
            return;
        }
        // Frosted glass needs a layer of its own: the compositor blurs what lies under it.
        let glass = d.resolved.backdrop_blur;
        // So does a filter over children that are layers of their own: the compositor draws
        // the whole subtree through it.
        let own_filters = filters(&d.resolved);
        let layer_filters = !d.scroll && !own_filters.is_empty() && self.layers_below(id);
        // And so does an element fading children that are layers of their own: drawn in its
        // layer, its opacity would fade only what is drawn there, not them.
        let layer_fade = !d.scroll && opacity < 1.0 && self.layers_below(id);
        // And so does an element clipping children that are layers of their own (turned in
        // 3D, isolated): a clip in its layer's list clips only what is drawn there, so they
        // would be drawn whole past its edges. As a layer, the compositor clips them with it.
        let layer_clip = !d.scroll && d.clip && self.layers_below(id);
        let isolate = d.isolate.or((d.ambient_layer || d.see_through).then_some(Affine::IDENTITY)).or((glass
            > 0.0
            || layer_filters
            || layer_fade
            || layer_clip)
            .then_some(Affine::IDENTITY));
        // Turned in 3D: a layer the compositor projects, holding the element as an isolated
        // element at its corner (its shadow and focus ring turn with it).
        if !d.scroll
            && let Some(projection) = crate::view::space3d::projection(d, rect, self.parent_of(id))
        {
            let size = rect.size();
            let local = Rect::from_origin_size(Point::ZERO, size);
            let transform = isolate.unwrap_or(Affine::IDENTITY);
            // In a 3D space an ancestor opened: turned on top of its turns, through its camera,
            // and drawn beside its root (by depth) rather than flat into its parent.
            let placed = self.space.and_then(|(root, root_at)| {
                let sp = crate::view::space3d::in_space(&self.inner.els, &self.inner.tree, self.rects, id)?;
                (sp.root == root).then(|| (sp, Point::new(root_at.x + sp.offset.x, root_at.y + sp.offset.y)))
            });
            if let Some((sp, flat_at)) = placed {
                let mut pb = Builder::new(space_id(id), Rect::from_origin_size(flat_at, size));
                self.isolated(
                    &mut pb,
                    id,
                    local,
                    Point::ZERO,
                    transform,
                    (glass, layer_filters, own_filters),
                );
                let mut layer = pb.finish_into(self.state);
                layer.projection = Some(sp.projection);
                self.hoisted.push((sp.depth, layer));
                return;
            }
            b.split(self.state);
            let opens = self.space.is_none() && crate::view::space3d::opens_space(d);
            let first = self.hoisted.len();
            if opens {
                self.space = Some((id, at));
            }
            let mut pb = Builder::new(space_id(id), Rect::from_origin_size(at, size));
            self.isolated(&mut pb, id, local, Point::ZERO, transform, (glass, layer_filters, own_filters));
            let mut layer = pb.finish_into(self.state);
            layer.projection = Some(projection);
            if opens {
                self.space = None;
                // The root and the planes in its space, farthest first; a stable sort keeps
                // the tree's order for planes at one depth (the root first, so a child lying
                // where its parent does is drawn over it, as on the web).
                let mut planes: Vec<(f32, Layer)> = vec![(crate::view::space3d::root_depth(d, size), layer)];
                planes.extend(self.hoisted.drain(first..));
                // Depths are compared to 1/64 px, so float noise in composed turns (a face
                // turned back flat over its parent) doesn't reorder planes that lie together.
                let level = |d: f32| (d * 64.0).round() + 0.0; // -0 is +0
                planes.sort_by(|a, b| level(a.0).total_cmp(&level(b.0)));
                b.children.extend(planes.into_iter().map(|(_, l)| l));
            } else {
                b.children.push(layer);
            }
            return;
        }
        if let Some(transform) = isolate.filter(|_| !d.scroll) {
            self.isolated(b, id, rect, at, transform, (glass, layer_filters, own_filters));
            return;
        }
        let (offset, s) = d.shift;
        if offset != Vec2::ZERO || s != 1.0 {
            // Animated offset and scale (about the center) move its drawing, not its layout.
            let c = Vec2::new(at.x + rect.width() / 2.0, at.y + rect.height() / 2.0);
            let t = Affine::translate(Vec2::new(-c.x, -c.y))
                .then(Affine::scale(s, s))
                .then(Affine::translate(Vec2::new(c.x + offset.x, c.y + offset.y)));
            b.push(Item::PushTransform(t));
            self.body(b, id, rect, at, Paint::ALL);
            b.pop(Item::PopTransform);
            return;
        }
        self.body(b, id, rect, at, Paint::ALL);
    }

    /// An element in a compositor layer of its own (see [`Walk::element_placed`]): `rect` is
    /// its box in `b`'s drawing space (where its shadow and focus ring go), `at` the corner
    /// of its layer in `b`'s layer.
    fn isolated(
        &mut self,
        b: &mut Builder,
        id: ElementId,
        rect: Rect,
        at: Point,
        transform: Affine,
        (glass, layer_filters, own_filters): (f32, bool, Vec<crate::paint::Filter>),
    ) {
        let Some(d) = self.inner.els.get(&id) else { return };
        let opacity = d.resolved.opacity;
        // A layer of its own: a clip at the element's box, and inside it the element's
        // paint and children in a layer the compositor transforms. The box's shadow and
        // the focus ring go around the box, outside the clip, in the layer below.
        // Filtered, the shadow is filtered with the rest, inside the layer.
        if !layer_filters && let Some(shadow) = box_shadow(&d.resolved, self.rtl(d), rect.size(), opacity) {
            b.push(Item::PushTransform(Affine::translate(rect.min.to_vec2())));
            b.list.push(shadow);
            b.pop(Item::PopTransform);
        }
        b.split(self.state);
        let (outer, inner) = isolate_ids(id);
        let size = rect.size();
        let mut ob = Builder::new(outer, Rect::from_origin_size(at, size));
        let mut ib = Builder::new(inner, Rect::from_origin_size(Point::ZERO, size));
        // Glass fades with its element: the opacity goes on the layer holding the glass, so the
        // compositor fades the blurred backdrop and the content as one. So does an element over
        // children that are layers of their own (turned in 3D, isolated, scrolling): the
        // compositor fades the layer and all of them with it.
        let faded = opacity < 1.0 && (glass > 0.0 || self.layers_below(id));
        let paint = Paint { ring: false, shadow: layer_filters, opacity: !faded, filters: !layer_filters };
        self.body(&mut ib, id, Rect::from_origin_size(Point::ZERO, size), Point::ZERO, paint);
        let mut layer = ib.finish_into(self.state);
        layer.transform = transform;
        layer.ambient = d.loops.clone();
        ob.children.push(layer);
        let radii = corners(&d.resolved, self.rtl(d));
        let mut outer = ob.finish_into(self.state);
        // A filtered element draws past its box (a blur, a shadow): only an element that
        // clips its children, or one the compositor moves, keeps the clip at its box.
        if layer_filters {
            if d.clip || d.isolate.is_some() || d.ambient_layer {
                outer = outer.clipped(radii);
            }
            outer = outer.with_filters(own_filters);
        } else {
            outer = outer.clipped(radii);
        }
        if glass > 0.0 {
            outer = outer.with_backdrop(glass, radii);
        }
        if faded {
            outer.opacity = opacity;
        }
        outer.hole = d.see_through;
        b.children.push(outer);
        b.push(Item::PushTransform(Affine::translate(rect.min.to_vec2())));
        self.focus_ring(b, id, Rect::from_origin_size(Point::ZERO, size));
        b.pop(Item::PopTransform);
    }

    /// The parent of `id`, and its size, for a camera it shares ([`El::shared_perspective`]).
    fn parent_of(&self, id: ElementId) -> Option<(&ElData, Size)> {
        let p = self.inner.tree.parent(id)?;
        let d = self.inner.els.get(&p)?;
        Some((d, self.rects.get(&p).map_or(Size::ZERO, |r| r.size())))
    }

    /// True when something under `id` is drawn in a compositor layer of its own (a scroll
    /// container, an isolated or ambient element, glass, or a filtered element over such).
    fn layers_below(&mut self, id: ElementId) -> bool {
        if let Some(&known) = self.layered.get(&id) {
            return known;
        }
        let inner = self.inner;
        let found = inner.tree.children(id).into_iter().any(|k| {
            inner.els.get(&k).is_some_and(|d| {
                !d.hidden
                    && (d.scroll
                        || d.isolate.is_some()
                        || d.transform3d.is_some()
                        || d.ambient_layer
                        || d.see_through
                        || d.resolved.backdrop_blur > 0.0
                        || crate::view::deep::deeper(|| self.layers_below(k)))
            })
        });
        self.layered.insert(id, found);
        found
    }

    /// The focus ring of `id` around `local`, when keyboard focus shows there.
    fn focus_ring(&mut self, b: &mut Builder, id: ElementId, local: Rect) {
        let Some(d) = self.inner.els.get(&id) else { return };
        let s = &d.resolved;
        if d.states.contains(States::FOCUS_VISIBLE) && s.shows_focus_ring() {
            // On the device grid, as the box's own border: around its snapped box, the gap
            // and the line whole device pixels, so the ring is crisp at 125% or 150% too.
            let scale = self.inner.scale;
            let width = crisp_width(s.outline_width, scale);
            let offset = crisp_gap(s.outline_offset, scale);
            let grow = offset + width;
            let ring = self.boxes.get(&id).map_or(local, |b| b.1).deflate(Insets::all(-grow));
            // Each round corner grows with the ring; a square one stays square.
            let c = corners(s, self.rtl(d));
            let out = |r: f32| if r > 0.0 { (r + grow).max(0.0) } else { 0.0 };
            let radii = CornerRadii {
                top_start: out(c.top_start),
                top_end: out(c.top_end),
                bottom_end: out(c.bottom_end),
                bottom_start: out(c.bottom_start),
            };
            b.list.border(ring, radii, width, s.outline);
        }
    }

    /// The snap points of a snapping scroll container (`id`, a `view`-sized viewport with its
    /// content shifted by `lead`): one for each descendant with
    /// [`snap_align`](crate::view::El::snap_align), not looking inside nested scroll containers.
    fn snap_points(
        &self,
        id: ElementId,
        spec: &crate::view::element::SnapSpec,
        view: Size,
        lead: f32,
    ) -> ScrollSnap {
        let mut snap = ScrollSnap { x: Vec::new(), y: Vec::new(), ..spec.tuning.clone() };
        let Some(axis) = spec.axis else { return snap };
        let rtl = self.inner.els.get(&id).is_some_and(|d| self.inner.layout.is_rtl(d.node));
        // Physical left and right of logical insets: start is on the right right to left.
        let lr = |i: Insets| if rtl { (i.end, i.start) } else { (i.start, i.end) };
        let (pad_l, pad_r) = lr(spec.padding);
        // The offset that lines up an area (`min`..`max`, grown by margins `m0`, `m1`) with the
        // padded viewport (`p0`, `p1` from each edge, `extent` long).
        let at = |a: crate::view::SnapAlign,
                  min: f32,
                  max: f32,
                  (m0, m1): (f32, f32),
                  (p0, p1): (f32, f32),
                  extent: f32| {
            let (min, max) = (min - m0, max + m1);
            match a {
                crate::view::SnapAlign::Start => min - p0,
                crate::view::SnapAlign::Center => (min + max) / 2.0 - (p0 + extent - p1) / 2.0,
                crate::view::SnapAlign::End => max + p1 - extent,
            }
        };
        // Start and end of the inline axis swap right to left.
        let flip = |a: crate::view::SnapAlign| match a {
            crate::view::SnapAlign::Start if rtl => crate::view::SnapAlign::End,
            crate::view::SnapAlign::End if rtl => crate::view::SnapAlign::Start,
            a => a,
        };
        let mut stack: Vec<(ElementId, Vec2)> =
            self.inner.tree.children(id).into_iter().rev().map(|k| (k, Vec2::new(lead, 0.0))).collect();
        while let Some((k, shift)) = stack.pop() {
            let (Some(d), Some(r)) = (self.inner.els.get(&k), self.rects.get(&k)) else { continue };
            if d.hidden {
                continue;
            }
            let r = r.translate(shift);
            if let Some(a) = d.snap_align {
                let key = root_key(k);
                let point = |offset| SnapPoint { offset, key, always: d.snap_stop };
                if axis != crate::view::SnapAxis::Y {
                    let m = lr(d.snap_margin);
                    snap.x.push(point(at(flip(a), r.min.x, r.max.x, m, (pad_l, pad_r), view.width)));
                }
                if axis != crate::view::SnapAxis::X {
                    let (m, p) = (d.snap_margin, spec.padding);
                    snap.y.push(point(at(
                        a,
                        r.min.y,
                        r.max.y,
                        (m.top, m.bottom),
                        (p.top, p.bottom),
                        view.height,
                    )));
                }
            }
            if !d.scroll {
                let inner = Vec2::new(r.min.x, r.min.y);
                stack.extend(self.inner.tree.children(k).into_iter().rev().map(|c| (c, inner)));
            }
        }
        snap
    }

    /// Paints `id` at `rect` (in its parent's space; `at` in `b`'s layer) and its subtree
    /// into `b`, with what `paint` says.
    fn body(&mut self, b: &mut Builder, id: ElementId, rect: Rect, at: Point, paint: Paint) {
        let Paint { ring, shadow, opacity: own_opacity, filters: own_filters } = paint;
        let Some(d) = self.inner.els.get(&id) else { return };
        let opacity = if own_opacity { d.resolved.opacity } else { 1.0 };
        // A scroll container with frosted glass: its own drawing goes in the viewport layer,
        // over the glass the compositor puts under that layer, and that layer fades it all.
        let glass_scroll = d.scroll && d.resolved.backdrop_blur > 0.0;
        let opacity = if glass_scroll { 1.0 } else { opacity };
        b.push(Item::PushTransform(Affine::translate(rect.min.to_vec2())));
        if opacity < 1.0 {
            b.push(Item::PushLayer { opacity, blend: crate::paint::Blend::Normal });
        }
        // Filters take the element's drawing, its box shadow and its children (those drawn in
        // its layer) as one picture: a drop shadow of the shape, then a blur.
        let filters = if own_filters { filters(&d.resolved) } else { Vec::new() };
        for f in &filters {
            b.push(Item::PushFilter(*f));
        }
        if shadow && let Some(s) = box_shadow(&d.resolved, self.rtl(d), rect.size(), 1.0) {
            b.list.push(s);
        }
        if let Some((_, chunk)) = &d.chunk
            && !glass_scroll
        {
            b.list.extend(chunk);
        }
        let kids = self.inner.tree.children(id);
        let local = Rect::from_origin_size(Point::ZERO, rect.size());
        if d.scroll {
            // The viewport becomes a scroll layer; its content scrolls on the compositor.
            b.split(self.state);
            let (viewport, content_id) = scroll_ids(id);
            let content = kids.iter().filter_map(|k| self.rects.get(k)).fold(local, |u, r| u.union(*r));
            let lead = d.scroll_lead;
            let width = if d.scroll_x { content.max.x.max(rect.width()) + lead } else { rect.width() };
            let content_size = Size::new(width, content.max.y.max(rect.height()));
            let mut vb = Builder::new(viewport, Rect::from_origin_size(at, rect.size()));
            if glass_scroll && let Some((_, chunk)) = &d.chunk {
                vb.list.extend(chunk);
            }
            vb.scroll = Some(content_size);
            vb.origin = Vec2::new(lead, 0.0);
            vb.follow = d.scroll_follow.map(|(leader, x, y)| crate::compositor::ScrollFollow {
                leader: scroll_ids(leader).0,
                x,
                y,
            });
            vb.snap = d.scroll_snap.as_deref().map(|spec| self.snap_points(id, spec, rect.size(), lead));
            vb.bars = scrollbars(&d.resolved, &self.inner.theme);
            let mut cb = Builder::new(content_id, Rect::from_origin_size(Point::ZERO, content_size));
            if lead > 0.0 {
                cb.push(Item::PushTransform(Affine::translate(Vec2::new(lead, 0.0))));
            }
            for k in kids {
                self.element(&mut cb, k, Point::new(lead, 0.0));
            }
            if lead > 0.0 {
                cb.pop(Item::PopTransform);
            }
            vb.children.push(cb.finish_into(self.state));
            let mut layer = vb.finish_into(self.state);
            if glass_scroll {
                layer = layer.with_backdrop(d.resolved.backdrop_blur, corners(&d.resolved, self.rtl(d)));
                layer.opacity = if own_opacity { d.resolved.opacity } else { 1.0 };
            }
            b.children.push(layer);
            self.state.scrollers.push((viewport, id));
        } else {
            if d.clip {
                let clip = self.boxes.get(&id).map_or(local, |b| b.1);
                b.push(Item::PushClip { rect: clip, radii: corners(&d.resolved, self.rtl(d)) });
            }
            for k in kids {
                self.element(b, k, at);
            }
            if d.clip {
                b.pop(Item::PopClip);
            }
        }
        // Something dragged over it would be taken: the theme's accent outline, inside.
        if d.states.contains(States::DROP_TARGET) {
            let w = crisp_width(2.0, self.inner.scale);
            let edge = self.boxes.get(&id).map_or(local, |b| b.1);
            b.list.border(edge, corners(&d.resolved, self.rtl(d)), w, self.inner.theme.colors.accent);
        }
        // The focus ring goes over the element and its children, so nothing inside hides it.
        for _ in &filters {
            b.pop(Item::PopFilter);
        }
        if ring {
            self.focus_ring(b, id, local);
        }
        if opacity < 1.0 {
            b.pop(Item::PopLayer);
        }
        b.pop(Item::PopTransform);
    }
}

/// The scroll bars a scroll container styled `s` draws: its `scrollbar-*` style, the colors
/// the platform's (from `theme`) when it sets none. `None` when it shows none.
pub(crate) fn scrollbars(
    s: &remedy_ui_core::style::ResolvedStyle,
    theme: &remedy_ui_core::style::Theme,
) -> Option<crate::compositor::Scrollbars> {
    let width = s.scrollbar_width.px();
    if width <= 0.0 || s.scrollbar_visibility == remedy_ui_core::ScrollbarVisibility::Never {
        return None;
    }
    // The platform's overlay thumb: the text color, half seen, on no track.
    let colors = s.scrollbar_color.unwrap_or(remedy_ui_core::ScrollbarColor::new(
        theme.derive().text.with_alpha(0.5),
        Color::TRANSPARENT,
    ));
    Some(crate::compositor::Scrollbars {
        width,
        thumb: colors.thumb,
        track: colors.track,
        visibility: s.scrollbar_visibility,
    })
}

/// What [`Walk::body`] draws besides the element and its children.
#[derive(Clone, Copy)]
struct Paint {
    /// The focus ring.
    ring: bool,
    /// The box's shadow.
    shadow: bool,
    /// The element's own opacity (off when the layer holding it fades it).
    opacity: bool,
    /// The element's filters (off when the layer holding it filters it).
    filters: bool,
}

impl Paint {
    const ALL: Paint = Paint { ring: true, shadow: true, opacity: true, filters: true };
}

/// The shadow a box styled `s` of `size` casts, faded by `opacity`, as a display item at the
/// box's origin; `None` for none.
fn box_shadow(s: &remedy_ui_core::style::ResolvedStyle, rtl: bool, size: Size, opacity: f32) -> Option<Item> {
    let sh = s.shadow;
    if !sh.is_visible() || opacity <= 0.0 {
        return None;
    }
    let mut color = sh.color;
    color.a *= opacity.min(1.0);
    Some(Item::Shadow {
        rect: Rect::from_origin_size(Point::ZERO, size),
        radii: corners(s, rtl),
        offset: sh.offset,
        blur: if sh.blur.is_finite() { sh.blur.max(0.0) } else { 0.0 },
        spread: if sh.spread.is_finite() { sh.spread } else { 0.0 },
        color,
    })
}

/// The filters an element styled `s` is drawn through, outermost first.
fn filters(s: &remedy_ui_core::style::ResolvedStyle) -> Vec<crate::paint::Filter> {
    let mut out = Vec::new();
    let d = s.drop_shadow;
    if d.is_visible() {
        out.push(crate::paint::Filter::DropShadow { offset: d.offset, blur: d.blur, color: d.color });
    }
    if s.blur > 0.0 {
        out.push(crate::paint::Filter::Blur { radius: s.blur });
    }
    // Innermost: the element's own colours change first, and a drop shadow keeps its colour.
    if !s.color_matrix.is_identity() {
        out.push(crate::paint::Filter::ColorMatrix { matrix: s.color_matrix });
    }
    out
}

impl Ui {
    /// Runs the pipeline for a window of `size` logical pixels at `scale` device pixels per
    /// logical pixel.
    pub fn frame(&self, size: Size, scale: f32) -> Frame {
        let style = self.glyph_style();
        GLYPH_STYLE.with(|g| g.set(style));
        // Animations move to this frame's time first, so what they changed is styled, laid
        // out and painted in this frame.
        let finished = self.tick_animations();
        for f in finished {
            f();
        }
        // Before this frame lays out, and outside the borrow below: what follows the window's
        // size (overlays keeping inside it) reacts now and is laid out in this frame.
        let window_size = self.0.borrow().window_size;
        if window_size.get_untracked().is_ok_and(|s| s != size) {
            let _ = window_size.try_set(size);
        }
        let mut guard = self.0.borrow_mut();
        let i = &mut *guard;
        let root = i.tree.root();
        if i.size != size || i.scale != scale {
            if i.scale != scale {
                for d in i.els.values() {
                    if let Some(t) = &d.text {
                        let mut t = t.borrow_mut();
                        t.scale = scale;
                        t.cache = None;
                    }
                    if let Some(f) = &d.field {
                        f.borrow_mut().set_scale(scale);
                    }
                }
                let ids: Vec<ElementId> = i.els.keys().copied().collect();
                for id in ids {
                    i.tree.mark(id, Dirty::LAYOUT | Dirty::PAINT);
                }
            }
            i.size = size;
            i.scale = scale;
            i.a11y.set_scale(scale);
            i.tree.mark(root, Dirty::LAYOUT);
        }

        let mut stats = FrameStats::default();
        // Style.
        let style_span = remedy_ui_core::phase!("style").entered();
        let theme = i.theme.clone();
        let reshape = std::mem::take(&mut i.reshape_text);
        let base = i.base.clone();
        let fades = i.fades_hover && !i.reduced_motion.get_untracked().unwrap_or(false);
        let (fade_now, fade_time) = (i.clock.now(), theme.motion.quick);
        // Parents before children: text properties inherit, so a child resolves against its
        // parent's new style, and a parent whose inherited values changed restyles its
        // children.
        // Each element's depth, remembered on the way up: a path to the root is walked once
        // for all the dirty elements on it, not once for each.
        let mut depths: HashMap<ElementId, usize> = HashMap::new();
        let mut depth = |tree: &remedy_ui_core::tree::Tree, id: ElementId| {
            let mut path = Vec::new();
            let mut cur = Some(id);
            let mut base = 0usize;
            while let Some(e) = cur {
                if let Some(&d) = depths.get(&e) {
                    base = d + 1;
                    break;
                }
                path.push(e);
                cur = tree.parent(e);
            }
            // `path` runs from `id` up to the first element whose depth was known (or the
            // root): its last element sits at `base`.
            for (k, e) in path.iter().rev().enumerate() {
                depths.insert(*e, base + k);
            }
            depths.get(&id).copied().unwrap_or(0)
        };
        let mut queue: std::collections::BTreeMap<(usize, u64), ElementId> =
            std::collections::BTreeMap::new();
        for id in i.tree.take_dirty_unordered(Dirty::STYLE) {
            queue.insert((depth(&i.tree, id), root_key(id)), id);
        }
        while let Some(((level, _), id)) = queue.pop_first() {
            let Some(d) = i.els.get(&id) else { continue };
            stats.restyled += 1;
            let key = StyleKey { widget: d.widget, variant: d.variant, states: d.states };
            let inherited = match i.tree.parent(id).and_then(|p| i.els.get(&p)) {
                Some(parent) => parent.resolved.inherited_by_children(&base),
                None => base.clone(),
            };
            // Padding the element sets only some sides of comes from the widget's own on the
            // others; animated values go over the element's own style.
            let own = if crate::view::tokens::partial_padding(d) {
                let mut without = d.local.clone();
                without.padding = None;
                let under = i.sheet.resolve(&key, &inherited, &without).padding;
                crate::view::tokens::resolve_local_over(d, &theme, under)
            } else {
                d.local.clone()
            };
            let mut resolved = i.sheet.resolve(&key, &inherited, &own.merge(&d.anim_style));
            let Some(d) = i.els.get_mut(&id) else { continue };
            let pointer = (d.states.contains(States::HOVER), d.states.contains(States::PRESSED));
            if pointer != d.hover_was {
                // From what is on screen, so a pointer passing through turns smoothly.
                let shown = d.resolved.background;
                d.hover_fade =
                    (fades && !pointer.1 && shown != resolved.background).then_some((shown, fade_now));
                d.hover_was = pointer;
            }
            if !fades {
                d.hover_fade = None;
            }
            if let Some((from, start)) = d.hover_fade {
                let t = fade_now.saturating_sub(start).as_secs_f32() / fade_time.as_secs_f32().max(0.001);
                if t < 1.0 {
                    resolved.background = fade(from, resolved.background, t);
                    i.fading.push(id);
                } else {
                    d.hover_fade = None;
                }
            }
            let passes_on = resolved.foreground != d.resolved.foreground
                || resolved.text_size != d.resolved.text_size
                || resolved.weight != d.resolved.weight
                || resolved.mono != d.resolved.mono
                || resolved.heading != d.resolved.heading
                || resolved.letter_spacing != d.resolved.letter_spacing
                || resolved.text_transform != d.resolved.text_transform
                || resolved.line_height != d.resolved.line_height
                || resolved.text_align != d.resolved.text_align;
            let text_changed = reshape
                || resolved.text_align != d.resolved.text_align
                || resolved.text_transform != d.resolved.text_transform
                || resolved.line_height != d.resolved.line_height
                || resolved.max_lines != d.resolved.max_lines
                || resolved.text_size != d.resolved.text_size
                || resolved.weight != d.resolved.weight
                || resolved.mono != d.resolved.mono
                || resolved.heading != d.resolved.heading
                || resolved.letter_spacing != d.resolved.letter_spacing
                || resolved.foreground != d.resolved.foreground;
            let layout_changed = (reshape && (d.text.is_some() || d.field.is_some()))
                || resolved.padding != d.resolved.padding
                || resolved.mono != d.resolved.mono
                || resolved.heading != d.resolved.heading
                || resolved.letter_spacing != d.resolved.letter_spacing
                || resolved.text_transform != d.resolved.text_transform
                || resolved.line_height != d.resolved.line_height
                || resolved.max_lines != d.resolved.max_lines
                || resolved.text_size != d.resolved.text_size
                || resolved.weight != d.resolved.weight
                || resolved.border_insets() != d.resolved.border_insets();
            let changed = resolved != d.resolved;
            d.resolved = resolved;
            let has_text = d.text.is_some() || d.field.is_some();
            if text_changed && has_text {
                let style = text_style_for(d, &theme);
                if let Some(t) = &d.text {
                    let mut t = t.borrow_mut();
                    t.style = style.clone();
                    t.max_lines = d.resolved.max_lines;
                    t.align = d.resolved.text_align;
                    t.cache = None;
                }
                if let Some(f) = &d.field {
                    f.borrow_mut().set_style(style, &theme);
                }
            }
            let node = d.node;
            if layout_changed {
                let _ = i.layout.mark_dirty(node);
                i.tree.mark(id, Dirty::LAYOUT);
            }
            // Text shaped again (a new font family is not part of the resolved style) draws
            // again even where its box kept its size.
            if changed || (text_changed && has_text) {
                i.tree.mark(id, Dirty::PAINT);
            }
            if passes_on {
                for c in i.tree.children(id) {
                    queue.insert((level + 1, root_key(c)), c);
                }
            }
        }

        drop(style_span);

        // Layout.
        let layout_span = remedy_ui_core::phase!("layout").entered();
        let layout_dirty = i.tree.take_dirty_unordered(Dirty::LAYOUT | Dirty::CHILD_LAYOUT);
        stats.laid_out = layout_dirty.len();
        if !layout_dirty.is_empty() {
            for id in &layout_dirty {
                let Some(d) = i.els.get(id) else { continue };
                let mut style = d.layout.clone();
                // Lengths in `ch` are advances of "0" in the element's own font (CSS `ch`).
                if uses_ch(&style) {
                    let text = text_style_for(d, &theme);
                    let zero = i.engine.borrow_mut().layout(
                        &remedy_ui_text::RichText::plain("0"),
                        &text,
                        remedy_ui_text::ParagraphOptions::default(),
                    );
                    style.ch = zero.width();
                }
                // Hidden elements take no space, as the `hidden` attribute does on the web, and
                // neither do the engine's empty wrappers (a `show` showing nothing).
                if d.hidden || d.collapsed {
                    style.display = remedy_ui_core::layout::Display::None;
                }
                // A scroll container's automatic minimum size is zero (as in CSS): it scrolls
                // its content instead of growing to fit it.
                if d.scroll {
                    if style.min_height == remedy_ui_core::layout::Length::Auto {
                        style.min_height = remedy_ui_core::layout::Length::Px(0.0);
                    }
                    if style.min_width == remedy_ui_core::layout::Length::Auto {
                        style.min_width = remedy_ui_core::layout::Length::Px(0.0);
                    }
                }
                // Content in a scroll container keeps its size and scrolls, never shrinks.
                if i.tree.parent(*id).and_then(|p| i.els.get(&p)).is_some_and(|p| p.scroll) {
                    style.shrink = 0.0;
                }
                let mut pad = d.resolved.padding;
                if *id == root {
                    // The window root keeps its content clear of system interface. It lays
                    // out left to right whatever the content's direction: start is left.
                    let s = i.safe_area.get_untracked().unwrap_or_default();
                    pad.top += s.top;
                    pad.end += s.right;
                    pad.bottom += s.bottom;
                    pad.start += s.left;
                }
                let bw = d.resolved.border_insets();
                style.padding = Insets {
                    top: pad.top + bw.top,
                    end: pad.end + bw.end,
                    bottom: pad.bottom + bw.bottom,
                    start: pad.start + bw.start,
                };
                let node = d.node;
                let _ = i.layout.set_style(node, &style);
                let _ = i.layout.mark_dirty(node);
            }
            if let Some(rn) = i.els.get(&root).map(|d| d.node) {
                let _ = i.layout.compute(rn, Some(size.width), Some(size.height));
            }
            i.frame.bounds_stale = true;
        }

        // Elements whose 3D transform hit testing maps through moved (accessibility follows).
        let mut projected_changed = false;
        let mut unprojected: Vec<(ElementId, bool)> = Vec::new();
        // Bounds: window coordinates for hit testing, local rects for painting.
        let mut rects: HashMap<ElementId, Rect> = HashMap::new();
        // The forward maps of turned elements in window coordinates, for their children in a
        // shared 3D space.
        let mut forwards: HashMap<ElementId, remedy_ui_core::Projective> = HashMap::new();
        // Sticky elements, in their scroll container's content space: the compositor moves
        // their layers as it scrolls, and their bounds move here by the same offset.
        let mut stickies: HashMap<ElementId, crate::compositor::Sticky> = HashMap::new();
        // Each sticky element and whether it is moved from its place now ([`States::STUCK`]).
        let mut stuck: Vec<(ElementId, bool)> = Vec::new();
        let window_cx = StickCx {
            scroller: None,
            viewport: size,
            to_content: Vec2::ZERO,
            offset: Vec2::ZERO,
            within: Rect::from_origin_size(Point::ZERO, size),
        };
        // Each element's box with its edges on the device-pixel grid, in its own space: where
        // its background, border and clip go, as browsers snap boxes for crisp edges (layout
        // and text stay fractional). Snapped in its scroll container's content space, so
        // scrolling (by whole device pixels) does not repaint it.
        let mut boxes = std::mem::take(&mut i.frame.boxes);
        boxes.clear();
        let grid = remedy_ui_core::units::Scale::new(i.scale);
        let mut stack = vec![(root, Point::ZERO, Vec2::ZERO, window_cx, Point::ZERO)];
        while let Some((id, parent_at, scroll, cx, parent_un)) = stack.pop() {
            let Some(d) = i.els.get(&id) else { continue };
            let mut r = i.layout.rect(d.node).unwrap_or(Rect::ZERO);
            if id == root {
                r = Rect::from_origin_size(Point::ZERO, size);
            }
            // A link inside text sits over its words, wherever the text put them.
            if d.inline_link.is_some() {
                let parent = i.tree.parent(id);
                let width = parent.and_then(|p| rects.get(&p)).map_or(0.0, |p| p.width());
                r = parent
                    .and_then(|p| crate::view::links::placed_rect(i, id, p, width))
                    .unwrap_or(Rect::ZERO);
            }
            rects.insert(id, r);
            let un = Point::new(parent_un.x + r.min.x, parent_un.y + r.min.y);
            boxes.insert(id, (r.size(), snapped_box(grid, un, r.size())));
            let mut abs = Point::new(parent_at.x + r.min.x - scroll.x, parent_at.y + r.min.y - scroll.y);
            let parent_rtl =
                || i.tree.parent(id).and_then(|p| i.els.get(&p)).is_some_and(|p| i.layout.is_rtl(p.node));
            if id != root
                && let Some(sides) = sticky_sides(d, parent_rtl)
            {
                let to = cx.to_content;
                let st = crate::compositor::Sticky {
                    scroller: cx.scroller,
                    viewport: cx.viewport,
                    rect: Rect::from_origin_size(abs, r.size()).translate(to),
                    within: cx.within.translate(to),
                    top: sides.top,
                    right: sides.end,
                    bottom: sides.bottom,
                    left: sides.start,
                };
                let off = st.offset(cx.offset);
                abs = Point::new(abs.x + off.x, abs.y + off.y);
                stuck.push((id, off != Vec2::ZERO));
                stickies.insert(id, st);
            }
            let (pad, scrolls) = (d.resolved.inner_insets(), d.scroll);
            // An element drawn in a compositor layer of its own puts its children in that
            // layer, which the compositor places on whole device pixels.
            let own_layer = d.scroll
                || d.isolate.is_some()
                || d.transform3d.is_some()
                || d.ambient_layer
                || d.see_through
                || d.resolved.backdrop_blur > 0.0;
            let pad = if i.layout.is_rtl(d.node) { pad.mirrored() } else { pad };
            let own = Rect::from_origin_size(Point::ZERO, r.size()).deflate(pad);
            if i.frame.bounds_stale {
                let _ = i.tree.set_bounds(id, Rect::from_origin_size(abs, r.size()));
            }
            // Hit testing maps the pointer through a 3D transform, as the screen shows it.
            if d.transform3d.is_some() || d.unprojected {
                let parent = i.tree.parent(id).and_then(|p| {
                    let size = rects.get(&p).map_or(Size::ZERO, |pr| pr.size());
                    i.els.get(&p).map(|pd| (pd, size))
                });
                // In a shared 3D space, from the parent's flat space through both turns.
                let in_space = (id != root)
                    .then(|| crate::view::space3d::in_space(&i.els, &i.tree, &rects, id))
                    .flatten()
                    .and_then(|sp| Some((sp, *forwards.get(&i.tree.parent(id)?)?)));
                let map = match in_space {
                    Some((sp, parent)) => {
                        forwards.insert(id, crate::view::space3d::forward(&sp.projection, abs));
                        Some(crate::view::space3d::unproject_in(&parent, &sp.projection, abs))
                    }
                    None => (id != root)
                        .then(|| crate::view::space3d::projection(d, r, parent))
                        .flatten()
                        .map(|p| {
                            forwards.insert(id, crate::view::space3d::forward(&p, abs));
                            crate::view::space3d::unproject(&p, abs)
                        }),
                };
                if i.tree.unproject(id) != map {
                    let _ = i.tree.set_unproject(id, map);
                    projected_changed = true;
                }
                unprojected.push((id, map.is_some()));
            }
            let mut child_scroll =
                if d.scroll { i.scroll_offsets.get(&id).copied().unwrap_or(Vec2::ZERO) } else { Vec2::ZERO };
            // Right to left, sideways-scrolling content starts at the right and overflows to
            // the left: the compositor's offsets count from its far left edge, so the start
            // shows at an offset as large as the overflow.
            if d.scroll {
                let lead = if d.scroll_x && i.layout.is_rtl(d.node) {
                    i.tree
                        .children(id)
                        .iter()
                        .filter_map(|k| i.els.get(k).and_then(|c| i.layout.rect(c.node)))
                        .fold(0.0f32, |m, r| m.max(-r.min.x))
                } else {
                    0.0
                };
                child_scroll.x -= lead;
                if (d.scroll_lead - lead).abs() > 0.01 {
                    if let Some(dm) = i.els.get_mut(&id) {
                        dm.scroll_lead = lead;
                    }
                    i.layers_changed = true;
                    i.frame.bounds_stale = true;
                }
            }
            // What a sticky child keeps within: this element's content box, or all of its
            // scrolled content in a scroll container, which then becomes the viewport.
            let kid_cx = if scrolls {
                let content = i
                    .tree
                    .children(id)
                    .iter()
                    .filter_map(|k| i.els.get(k).and_then(|c| i.layout.rect(c.node)))
                    .fold(own, Rect::union);
                let origin = Vec2::new(abs.x - child_scroll.x, abs.y - child_scroll.y);
                let offset = i.scroll_offsets.get(&id).copied().unwrap_or(Vec2::ZERO);
                StickCx {
                    scroller: Some(scroll_ids(id).0),
                    viewport: r.size(),
                    to_content: Vec2::new(offset.x - abs.x, offset.y - abs.y),
                    offset,
                    within: content.translate(origin),
                }
            } else {
                StickCx { within: own.translate(abs.to_vec2()), ..cx }
            };
            let kids_un = match grid {
                Some(g) if own_layer => g.snap_point(un),
                _ => un,
            };
            for k in i.tree.children(id).into_iter().rev() {
                stack.push((k, abs, child_scroll, kid_cx, kids_un));
            }
        }
        for (id, on) in unprojected {
            if let Some(d) = i.els.get_mut(&id) {
                d.unprojected = on;
            }
        }
        // A sticky element whose place in its container changed goes in a new layer.
        // Window bounds follow in the next frame when only its style made it sticky.
        let resticky = i.frame.stickies != stickies;
        if resticky {
            for id in i.frame.stickies.keys().filter(|k| !stickies.contains_key(k)) {
                let _ = i.tree.set_raised(*id, false);
                stuck.push((*id, false));
            }
            for id in stickies.keys() {
                let _ = i.tree.set_raised(*id, true);
            }
            i.frame.stickies = stickies;
            i.layers_changed = true;
        }
        // Elements gliding through this layout change start from where they were.
        let flipping: Vec<ElementId> =
            i.els.iter().filter(|(_, d)| d.flip.is_some()).map(|(id, _)| *id).collect();
        let mut flipped = false;
        let now_t = i.clock.now();
        for id in flipping {
            let at = i.tree.bounds(id).map(|b| b.min);
            if let (Some(at), Some(d)) = (at, i.els.get_mut(&id)) {
                flipped |= crate::view::motion::start_flip(d, at, now_t);
            }
        }
        if flipped {
            i.layers_changed = true;
        }
        let moved = i.frame.bounds_stale;
        i.frame.bounds_stale = resticky && !moved;
        // Elements watching their size hear about changes once the frame is done.
        let mut resized: Vec<(ElementId, ResizeHandler, Size)> = Vec::new();
        for (id, d) in i.els.iter_mut() {
            if let (Some(cb), Some(r)) = (&d.on_resize, rects.get(id))
                && d.last_size != Some(r.size())
            {
                d.last_size = Some(r.size());
                resized.push((*id, cb.clone(), r.size()));
            }
        }

        // Elements watching whether they are seen hear about changes the same way.
        let mut seen: Vec<(VisibilityHandler, bool)> = Vec::new();
        let window = Rect::from_origin_size(Point::ZERO, size);
        let watchers: Vec<ElementId> =
            i.els.iter().filter(|(_, d)| d.on_visibility.is_some()).map(|(id, _)| *id).collect();
        for id in watchers {
            let margin = i.els.get(&id).map_or(0.0, |d| d.visibility_margin);
            let now = is_seen_within(i, id, window, margin);
            if let Some(d) = i.els.get_mut(&id)
                && d.last_visible != Some(now)
                && let Some(cb) = d.on_visibility.clone()
            {
                d.last_visible = Some(now);
                seen.push((cb, now));
            }
        }

        drop(layout_span);

        // Paint chunks: re-record what is dirty or changed size.
        let paint_span = remedy_ui_core::phase!("paint").entered();
        // Only elements marked themselves record again: a parent whose child changed keeps
        // its own chunk (layers are assembled from every chunk anyway), so a firefly's tick
        // never re-runs the backdrop painter around it.
        let remeasure = lazy_text_moved(i, &rects, size);
        let mut repaint = i.tree.take_dirty_unordered(Dirty::PAINT);
        let _ = i.tree.take_dirty_unordered(Dirty::CHILD_PAINT);
        let mut painted = false;
        let focused = i.tree.focused();
        let engine = i.engine.clone();
        let mut engine = engine.borrow_mut();
        repaint.extend(
            i.els
                .iter()
                .filter(|(id, d)| {
                    let key = chunk_key(&boxes, **id);
                    d.chunk.as_ref().is_none_or(|(k, _)| *k != key)
                })
                .map(|(id, _)| *id),
        );
        repaint.sort_unstable_by_key(|id| root_key(*id));
        repaint.dedup();
        // Painters that asked to run again next frame.
        let mut again: Vec<ElementId> = Vec::new();
        let mut paint_failures: Vec<(ElementId, String)> = Vec::new();
        let now = i.clock.now();
        let reduced = i.reduced_motion.get_untracked().unwrap_or(false);
        let rate = i.ambient.policy.rate(crate::view::ambient::activity(i));
        let motion_off = i.ambient.policy.mode == crate::view::AmbientMode::Off;
        let power_saving = i.ambient.power_saving;
        let input_idle = now.saturating_sub(i.ambient.last_input);
        let window_focused = i.ambient.focused;
        let mut asks = Vec::new();
        for &id in &repaint {
            let key = chunk_key(&boxes, id);
            let (sz, boxed) = key;
            let Some(d) = i.els.get(&id) else { continue };
            let rtl = i.layout.is_rtl(d.node);
            let shown = if d.text.is_some() {
                shown_band(i, id, Rect::from_origin_size(Point::ZERO, size))
            } else {
                None
            };
            let (chunk, next, failed, ask) = record(
                d,
                rtl,
                sz,
                boxed,
                shown,
                &theme,
                &mut engine,
                focused == Some(id),
                i.scale,
                now,
                reduced,
                rate,
                motion_off,
                power_saving,
                input_idle,
                window_focused,
            );
            if let Some(why) = failed {
                paint_failures.push((id, why));
            }
            if let Some(d) = i.els.get_mut(&id) {
                d.chunk = Some((key, Rc::new(chunk)));
                d.ambient_layer |= ask.ambient;
                if ask.ticked {
                    d.ambient_last = Some(now);
                }
            }
            asks.push((id, next, ask));
            painted = true;
        }
        drop(engine);
        // Painters that want to be drawn again: now, later, or once seen. Nothing unseen
        // keeps frames coming.
        let window = Rect::from_origin_size(Point::ZERO, size);
        for (id, next, ask) in asks {
            if ask.focus_only {
                i.ambient.needs_focus.insert(id);
            } else {
                i.ambient.needs_focus.remove(&id);
            }
            if !next && ask.wake_in.is_none() && !ask.ambient {
                i.ambient.wakes.remove(&id);
                continue;
            }
            let kind = if ask.ambient { crate::view::TickKind::Ambient } else { crate::view::TickKind::Seen };
            if !is_seen(i, id, window) || (ask.ambient && !ask.ticked) {
                i.ambient.wakes.remove(&id);
                i.ambient.parked_paint.insert(id, kind);
                continue;
            }
            if next {
                again.push(id);
            } else if let Some(w) = ask.wake_in {
                i.ambient.wakes.insert(id, now.saturating_add(w));
            }
        }
        for id in &again {
            i.tree.mark(*id, Dirty::PAINT);
        }
        repaint.retain(|id| i.els.contains_key(id));
        stats.repainted = repaint;
        drop(paint_span);

        // Layers.
        let layers_span = remedy_ui_core::phase!("layers").entered();
        let transformed = std::mem::take(&mut i.layers_changed);
        let layers = (painted || moved || transformed).then(|| {
            let mut state = std::mem::take(&mut i.frame);
            state.scrollers.clear();
            let mut b = Builder::new(LayerId(0), Rect::from_origin_size(Point::ZERO, size));
            let stickies = std::mem::take(&mut state.stickies);
            let mut walk = Walk {
                inner: i,
                state: &mut state,
                rects: &rects,
                boxes: &boxes,
                stickies: &stickies,
                layered: HashMap::new(),
                space: None,
                hoisted: Vec::new(),
            };
            walk.element(&mut b, root, Point::ZERO);
            let layer = b.finish_into(&mut state);
            state.stickies = stickies;
            let live: std::collections::HashSet<LayerId> = collect_ids(&layer);
            state.lists.retain(|k, _| live.contains(k));
            i.frame = state;
            LayerTree { roots: vec![Arc::new(layer)] }
        });
        stats.layers = layers.is_some();
        drop(layers_span);

        // Semantics.
        let semantics_span = remedy_ui_core::phase!("semantics").entered();
        let sem_dirty = !i.tree.take_dirty_unordered(Dirty::SEMANTICS).is_empty();
        if sem_dirty || i.structure_changed || moved || projected_changed {
            i.structure_changed = false;
            sync_semantics(i, &rects);
            stats.semantics = true;
        }
        i.frame.boxes = boxes;
        drop(semantics_span);
        // Elements that follow their place on the window (embedded native views) hear where
        // they are now, after layout, scrolling and overlays settled.
        let mut placed: Vec<(PlacedHandler, Option<Placement>)> = Vec::new();
        let watchers: Vec<ElementId> =
            i.els.iter().filter(|(_, d)| d.on_placed.is_some()).map(|(id, _)| *id).collect();
        for id in watchers {
            let now = placement(i, id, window);
            if let Some(d) = i.els.get_mut(&id)
                && d.last_placed.as_ref() != Some(&now)
                && let Some(cb) = d.on_placed.clone()
            {
                d.last_placed = Some(now.clone());
                placed.push((cb, now));
            }
        }
        i.last_stats = stats;
        let scrollers = i.frame.scrollers.clone();
        let fading = !i.fading.is_empty();
        drop(guard);
        if fading || !again.is_empty() || (resticky && !moved) {
            self.request(crate::view::Request::Frame);
        }
        // Stuck or back in place: styled for it from the next frame (a no-op when unchanged).
        for (id, on) in stuck {
            self.set_state(id, States::STUCK, on);
        }
        // Lazy paragraphs whose height came out different once more lines were laid out are
        // measured again.
        for id in remeasure {
            let node = self.0.borrow().els.get(&id).map(|d| d.node);
            if let Some(n) = node {
                let _ = self.0.borrow_mut().layout.mark_dirty(n);
            }
            self.mark(id, Dirty::LAYOUT | Dirty::PAINT);
        }
        self.arm_wakes(now);
        self.wake_parked();
        for (id, callback, size) in resized {
            // Earlier callbacks may have removed the element or replaced its handler.
            let attached = self
                .0
                .borrow()
                .els
                .get(&id)
                .and_then(|element| element.on_resize.as_ref())
                .is_some_and(|current| Rc::ptr_eq(current, &callback));
            if attached {
                callback(size);
            }
        }
        for (cb, now) in seen {
            cb(now);
        }
        for (cb, now) in placed {
            cb(now.as_ref());
        }
        // Laid out with the keyboard's inset: scroll what has focus back above it.
        if std::mem::take(&mut self.0.borrow_mut().reveal_focus)
            && let Some(f) = self.tree().focused()
        {
            crate::view::El { ui: self.clone(), id: f }.scroll_into_view();
            self.request(crate::view::Request::Frame);
        }
        for (id, why) in paint_failures {
            self.report_failure(id, crate::view::FailurePhase::Paint, why, None);
        }
        if flipped {
            self.request(crate::view::Request::Frame);
        }
        Frame { layers, scrollers }
    }
}

/// The part of `id` that shows on the window, as a band of its own y (from its top): inside
/// the window and every scroll container or clipping ancestor. `None` when none of it does.
fn shown_band(i: &Inner, id: ElementId, window: Rect) -> Option<std::ops::Range<f32>> {
    let bounds = i.tree.bounds(id)?;
    let mut visible = bounds.intersect(window)?;
    let mut cur = i.tree.parent(id);
    while let Some(c) = cur {
        let d = i.els.get(&c)?;
        if d.scroll || d.clip {
            visible = visible.intersect(i.tree.bounds(c)?)?;
        }
        cur = i.tree.parent(c);
    }
    Some(visible.min.y - bounds.min.y..visible.max.y - bounds.min.y)
}

/// What an element's recorded paint depends on besides its state: its size, and its box on
/// the device grid.
fn chunk_key(boxes: &HashMap<ElementId, (Size, Rect)>, id: ElementId) -> (Size, Rect) {
    boxes.get(&id).copied().unwrap_or((Size::ZERO, Rect::ZERO))
}

/// Borders that differ by side: each side a stroke along its middle, from halfway round a
/// round corner (where the next side takes over) or from a square corner, top and bottom
/// across the corners and the sides between them.
fn side_borders(
    list: &mut DisplayList,
    rect: Rect,
    radii: CornerRadii,
    s: &remedy_ui_core::style::ResolvedStyle,
    rtl: bool,
    scale: f32,
) {
    use crate::paint::{Path, Stroke, StrokeCap};
    use remedy_ui_core::style::BorderEdge as E;
    // Physical sides clockwise from the top: top, right, bottom, left.
    let (right, left) = if rtl { (E::Start, E::End) } else { (E::End, E::Start) };
    let sides = [E::Top, right, E::Bottom, left].map(|e| s.border_on(e));
    let w = sides.map(|b| if b.width > 0.0 { crisp_width(b.width, scale) } else { 0.0 });
    let r = radii.fit(rect.size());
    // Corners clockwise from the top left.
    let radius = [r.top_start, r.top_end, r.bottom_end, r.bottom_start];
    let (x0, y0, x1, y1) = (rect.min.x, rect.min.y, rect.max.x, rect.max.y);
    let center = |k: usize, r: f32| match k {
        0 => Point::new(x0 + r, y0 + r),
        1 => Point::new(x1 - r, y0 + r),
        2 => Point::new(x1 - r, y1 - r),
        _ => Point::new(x0 + r, y1 - r),
    };
    // Where a side meets a square corner: top and bottom run to the box's edge, the sides
    // between them start inside them.
    let square = |side: usize, k: usize| {
        let h = w.get(side).copied().unwrap_or(0.0) / 2.0;
        let wi = |i: usize| w.get(i).copied().unwrap_or(0.0);
        match (side, k) {
            (0, 0) => Point::new(x0, y0 + h),
            (0, _) => Point::new(x1, y0 + h),
            (1, 1) => Point::new(x1 - h, y0 + wi(0)),
            (1, _) => Point::new(x1 - h, y1 - wi(2)),
            (2, 2) => Point::new(x1, y1 - h),
            (2, _) => Point::new(x0, y1 - h),
            (3, 3) => Point::new(x0 + h, y1 - wi(2)),
            _ => Point::new(x0 + h, y0 + wi(0)),
        }
    };
    // A 45 degree arc as one cubic.
    const K: f32 = 0.265_216_1;
    let at = |c: Point, a: f32, t: f32| Point::new(c.x + a * t.cos(), c.y + a * t.sin());
    for side in 0..4 {
        let (Some(b), Some(&width)) = (sides.get(side), w.get(side)) else { continue };
        if width <= 0.0 || b.color.a <= 0.0 {
            continue;
        }
        let mut path = Path::new();
        // The corner this side starts at (its second half) and the one it ends at (its first).
        for (n, k) in [side, (side + 1) % 4].into_iter().enumerate() {
            let rk = radius.get(k).copied().unwrap_or(0.0);
            let base = std::f32::consts::PI * (1.0 + k as f32 / 2.0);
            if rk <= 0.0 {
                let p = square(side, k);
                if n == 0 {
                    path.move_to(p);
                } else {
                    path.line_to(p);
                }
                continue;
            }
            let (c, a) = (center(k, rk), (rk - width / 2.0).max(0.0));
            let (t0, t1) = if n == 0 {
                (base + std::f32::consts::FRAC_PI_4, base + std::f32::consts::FRAC_PI_2)
            } else {
                (base, base + std::f32::consts::FRAC_PI_4)
            };
            let (p0, p3) = (at(c, a, t0), at(c, a, t1));
            if n == 0 {
                path.move_to(p0);
            } else {
                path.line_to(p0);
            }
            let c1 = Point::new(p0.x - K * a * t0.sin(), p0.y + K * a * t0.cos());
            let c2 = Point::new(p3.x + K * a * t1.sin(), p3.y - K * a * t1.cos());
            path.cubic_to(c1, c2, p3);
        }
        let mut stroke = Stroke::new(width);
        stroke.dashes = match b.style {
            BorderStyle::Solid => Vec::new(),
            BorderStyle::Dotted if width >= 3.0 => {
                stroke.cap = StrokeCap::Round;
                vec![0.01, width * 2.0 - 0.01]
            }
            BorderStyle::Dotted => vec![width, width],
            _ => vec![width * 3.0, width * 3.0],
        };
        list.push(Item::StrokePath { path, stroke, brush: Brush::Solid(b.color) });
    }
}

/// A dashed or dotted border of `width` inside `rect`'s edge: a stroke along the middle of
/// where a solid border would be, its corners rounded as that border's are.
fn broken_border(rect: Rect, radii: CornerRadii, width: f32, color: Color, style: BorderStyle) -> Item {
    use crate::paint::{Path, Stroke, StrokeCap};
    let half = width / 2.0;
    let r = radii.fit(rect.size());
    let less = |v: f32| (v - half).max(0.0);
    let mid = CornerRadii {
        top_start: less(r.top_start),
        top_end: less(r.top_end),
        bottom_end: less(r.bottom_end),
        bottom_start: less(r.bottom_start),
    };
    let mut stroke = Stroke::new(width);
    stroke.dashes = match style {
        BorderStyle::Dotted if width >= 3.0 => {
            stroke.cap = StrokeCap::Round;
            // A dash of no length draws no cap: a hundredth of a pixel draws the round dot.
            vec![0.01, width * 2.0 - 0.01]
        }
        BorderStyle::Dotted => vec![width, width],
        _ => vec![width * 3.0, width * 3.0],
    };
    Item::StrokePath {
        path: Path::rounded_rect(rect.deflate(Insets::all(half)), mid),
        stroke,
        brush: Brush::Solid(color),
    }
}

/// A border `width` logical pixels wide in whole device pixels at `scale`, as browsers draw
/// line widths: at least one device pixel, never a blurred fraction.
fn crisp_width(width: f32, scale: f32) -> f32 {
    match remedy_ui_core::units::Scale::new(scale) {
        Some(g) if width > 0.0 => g.crisp_line(width),
        _ => width,
    }
}

/// A gap `gap` logical pixels wide rounded to whole device pixels (none stays none; a negative
/// one, a ring drawn inside, rounds the same way).
fn crisp_gap(gap: f32, scale: f32) -> f32 {
    match remedy_ui_core::units::Scale::new(scale) {
        Some(_) if gap.is_finite() => (gap * scale).round() / scale,
        _ => gap,
    }
}

/// True when a length of `s` is in `ch`, so its font's "0" must be measured.
fn uses_ch(s: &remedy_ui_core::layout::LayoutStyle) -> bool {
    use remedy_ui_core::layout::Length::Ch;
    [s.width, s.height, s.min_width, s.min_height, s.max_width, s.max_height, s.basis]
        .iter()
        .any(|l| matches!(l, Ch(_)))
}

/// The box `size` large at `at` (logical pixels) with each edge moved to the nearest device
/// pixel of `grid`, relative to `at`: what is drawn crisp for the box at `at`. Without a
/// usable grid, the box as it is.
fn snapped_box(grid: Option<remedy_ui_core::units::Scale>, at: Point, size: Size) -> Rect {
    let local = Rect::from_origin_size(Point::ZERO, size);
    let Some(g) = grid else { return local };
    let r = g.snap_rect(Rect::from_origin_size(at, size));
    if !(r.min.x.is_finite() && r.min.y.is_finite() && r.max.x.is_finite() && r.max.y.is_finite()) {
        return local;
    }
    r.translate(Vec2::new(-at.x, -at.y))
}

/// Text elements with a lazily laid-out paragraph: those scrolled past the lines they drew are
/// marked to paint again. Returns those whose paragraph's height (estimated below the lines
/// laid out) no longer matches the box it was measured into, to measure again.
fn lazy_text_moved(i: &Inner, rects: &HashMap<ElementId, Rect>, size: Size) -> Vec<ElementId> {
    let window = Rect::from_origin_size(Point::ZERO, size);
    let mut remeasure = Vec::new();
    for (id, d) in &i.els {
        let Some(slot) = &d.text else { continue };
        let Some((painted, height)) = slot.borrow().painted.clone() else { continue };
        let inner = d.resolved.inner_insets();
        let inset = inner.top;
        let shown = shown_band(i, *id, window).map(|b| b.start - inset..b.end - inset);
        if shown.is_some_and(|b| b.start < painted.start || b.end > painted.end) {
            i.tree.mark(*id, Dirty::PAINT);
        }
        let boxed = rects.get(id).map_or(0.0, |r| r.height()) - inset - inner.bottom;
        if (crate::view::element::layout_unit_ceil(height) - boxed).abs() > 0.5 {
            remeasure.push(*id);
        }
    }
    remeasure
}

/// True when some of `id` shows: it and its ancestors are not hidden or transparent, the window
/// is not covered, and its box overlaps the window and every clipping ancestor.
pub(crate) fn is_seen(i: &Inner, id: ElementId, window: Rect) -> bool {
    is_seen_within(i, id, window, 0.0)
}

/// [`is_seen`], with the window and every clipping ancestor grown by `margin` on each side.
fn is_seen_within(i: &Inner, id: ElementId, window: Rect, margin: f32) -> bool {
    let grow = |r: Rect| r.deflate(Insets::all(-margin));
    let window = grow(window);
    if i.occluded {
        return false;
    }
    let Some(mut shown) = i.tree.bounds(id) else { return false };
    let mut cur = Some(id);
    while let Some(c) = cur {
        let Some(d) = i.els.get(&c) else { return false };
        if d.hidden || d.resolved.opacity <= 0.0 {
            return false;
        }
        if c != id && (d.scroll || d.clip) {
            let Some(b) = i.tree.bounds(c) else { return false };
            let Some(r) = shown.intersect(grow(b)) else { return false };
            shown = r;
        }
        cur = i.tree.parent(c);
    }
    shown.intersect(window).is_some()
}

/// Where `id` is on the window, or `None` while none of it is seen ([`is_seen`]).
fn placement(i: &Inner, id: ElementId, window: Rect) -> Option<Placement> {
    if !is_seen(i, id, window) {
        return None;
    }
    let bounds = i.tree.bounds(id)?;
    let mut visible = bounds.intersect(window)?;
    let mut cur = i.tree.parent(id);
    while let Some(c) = cur {
        let d = i.els.get(&c)?;
        if d.scroll || d.clip {
            visible = visible.intersect(i.tree.bounds(c)?)?;
        }
        cur = i.tree.parent(c);
    }
    // What the overlay layers above the element draw over it: each shown overlay's box.
    let mut layers = vec![i.overlays, i.trusted];
    let mut at = Some(id);
    while let Some(c) = at {
        if c == i.overlays {
            // An element inside the overlay layer is covered only by the trusted layer.
            layers = vec![i.trusted];
        }
        if c == i.trusted {
            layers.clear();
        }
        at = i.tree.parent(c);
    }
    let mut covered = Vec::new();
    for layer in layers {
        for k in i.tree.children(layer) {
            let Some(kd) = i.els.get(&k) else { continue };
            if kd.hidden || kd.resolved.opacity <= 0.0 || at_or_below(i, k, id) {
                continue;
            }
            if let Some(r) = i.tree.bounds(k).and_then(|b| b.intersect(visible)) {
                covered.push(r);
            }
        }
    }
    Some(Placement { bounds, visible, covered, scale: i.scale })
}

/// True when `id` is `top` or inside it.
fn at_or_below(i: &Inner, top: ElementId, id: ElementId) -> bool {
    let mut cur = Some(id);
    while let Some(c) = cur {
        if c == top {
            return true;
        }
        cur = i.tree.parent(c);
    }
    false
}

/// Where an element is on its window after a frame, for content the platform draws itself
/// over the window (an embedded web view): [`El::on_placed`](crate::view::El::on_placed).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Placement {
    /// The element's box in window logical pixels, scrolled where it is shown.
    pub bounds: Rect,
    /// The part of it that shows: inside the window and every scroll container or clipping
    /// element around it.
    pub visible: Rect,
    /// Parts of `visible` drawn over by the window's overlays (menus, dialogs, tooltips, the
    /// privacy cover), which content placed there must leave uncovered.
    pub covered: Vec<Rect>,
    /// Device pixels per logical pixel.
    pub scale: f32,
}

impl Placement {
    /// An element at `bounds`, showing `visible`, with `covered` parts under overlays, at
    /// `scale` device pixels per logical pixel (bridges and tests that place content).
    pub fn new(bounds: Rect, visible: Rect, covered: Vec<Rect>, scale: f32) -> Self {
        Placement { bounds, visible, covered, scale }
    }
}

/// An element's placement callback.
pub(crate) type PlacedHandler = Rc<dyn Fn(Option<&Placement>)>;

/// An element's resize callback.
type ResizeHandler = Rc<dyn Fn(Size)>;

/// An element's callback for being seen or not.
type VisibilityHandler = Rc<dyn Fn(bool)>;

fn collect_ids(l: &Layer) -> std::collections::HashSet<LayerId> {
    let mut out = std::collections::HashSet::new();
    let mut stack = vec![l];
    while let Some(l) = stack.pop() {
        out.insert(l.id);
        stack.extend(l.children.iter().map(|c| &**c));
    }
    out
}

fn sync_semantics(i: &mut Inner, rects: &HashMap<ElementId, Rect>) {
    let root = i.tree.root();
    let mut stack = vec![(root, Vec2::ZERO, Point::ZERO, false)];
    let mut seen = std::collections::HashSet::new();
    while let Some((id, parent_scroll, parent_at, in_3d)) = stack.pop() {
        let mut kids = i.tree.children(id);
        let Some(d) = i.els.get(&id) else { continue };
        // Hidden content leaves the accessibility tree entirely.
        kids.retain(|k| i.els.get(k).is_none_or(|kd| !kd.hidden));
        let bounds = i.tree.bounds(id).unwrap_or(Rect::ZERO);
        let rect = rects.get(&id).copied().unwrap_or(Rect::ZERO);
        // A scroll or layout shift moves a subtree as a unit. AccessKit composes
        // its transforms, so only the directly moved nodes need another update.
        let origin = if i.frame.stickies.contains_key(&id) {
            bounds.min - parent_at
        } else {
            rect.min.to_vec2() - parent_scroll
        };
        let s = composed_semantics(d, id == root, i.tree.is_focusable(id), i.pseudo);
        let key = root_key(id);
        seen.insert(key);
        // Under a 3D transform, the box as the screen shows it: its projected outline's
        // bounding box (an empty one where nothing of it shows).
        let turned = in_3d || d.unprojected;
        let shown = if turned {
            i.tree.project_rect(id, bounds, true).unwrap_or(Rect::from_origin_size(bounds.min, Size::ZERO))
        } else {
            bounds
        };
        let (origin, size) =
            if shown == bounds { (origin, rect.size()) } else { (shown.min - parent_at, shown.size()) };
        // The web ARIA bridge positions its DOM mirrors from absolute node bounds.
        let s = if cfg!(windows) { s.local_bounds(origin, size) } else { s.bounds(shown) };
        i.a11y.set(key, s);
        let child_keys: Vec<u64> = kids.iter().map(|k| root_key(*k)).collect();
        i.a11y.set_children(key, &child_keys);
        let scroll = if d.scroll {
            i.scroll_offsets.get(&id).copied().unwrap_or(Vec2::ZERO) - Vec2::new(d.scroll_lead, 0.0)
        } else {
            Vec2::ZERO
        };
        stack.extend(kids.into_iter().map(|child| (child, scroll, shown.min, turned)));
    }
    // Elements that left (or went hidden) must leave the AccessKit tree too; otherwise a
    // later update can focus or send a node the consumer has just dropped, and unwrap.
    i.a11y.retain(|id| seen.contains(&id));
    // With nothing focused, accessibility focus is the window (not the element that last
    // had focus).
    let focus = i.tree.focused().unwrap_or(root);
    i.a11y.set_focus(root_key(focus));
}
