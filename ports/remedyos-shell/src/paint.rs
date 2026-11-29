#[path = "primitive.rs"]
mod primitive;
use super::{
    RuiShellBar,
    v2::{CARET, COLOR, EDIT, RuiShellItemV2, RuiShellStop, WRAP},
};
use alloc::{
    collections::{BTreeMap, VecDeque},
    string::String,
    sync::Arc,
    vec::Vec,
};
use remedy_ui_engine::raster::{
    Image, ImageSource, Pixmap, RenderContext, Resources, Tint, TintMode, kurbo, peniko, rounded_path,
};
use remedy_ui_platform::framebuffer::RgbaFrame;
use remedy_ui_text::{
    GlyphRasterizer,
    label::{Label, LabelFont},
};

const FONT: &[u8] = include_bytes!("../../../crates/remedy-ui-fonts/fonts/RemedySansUI-Regular.ttf");
const LABEL_CACHE_BYTES: usize = 4 * 1024 * 1024;

struct Glyph {
    x: i32,
    y: i32,
    image: Arc<Pixmap>,
}

struct Caption {
    text: String,
    size: u8,
    width: Option<u32>,
    layout: Label,
    extent: [f32; 2],
    cost: usize,
    glyphs: Vec<Glyph>,
}

struct Captions {
    font: LabelFont,
    raster: GlyphRasterizer,
    entries: VecDeque<Caption>,
    bytes: usize,
}

impl Captions {
    fn get(&mut self, text: &str, size: u8) -> Option<&Caption> {
        self.shaped(text, size, None)
    }
    fn shaped(&mut self, text: &str, size: u8, width: Option<u32>) -> Option<&Caption> {
        if let Some(i) =
            self.entries.iter().position(|c| c.text == text && c.size == size && c.width == width)
        {
            let label = self.entries.remove(i)?;
            self.entries.push_front(label);
        } else {
            let layout = self.font.shape_to_width(text, f32::from(size), width.map(|w| w as f32))?;
            let mut masks = BTreeMap::new();
            let mut glyphs = Vec::new();
            let mut cost = text.len();
            layout.draw(&mut self.raster, |x, y, g| {
                let pixels = masks.entry((g.width, g.height, g.data)).or_insert_with_key(|(w, h, data)| {
                    let mut image = Pixmap::new(*w as u16, *h as u16);
                    for (pixel, v) in image.data_as_u8_slice_mut().as_chunks_mut::<4>().0.iter_mut().zip(data)
                    {
                        pixel.fill(*v);
                    }
                    cost += image.data_as_u8_slice().len();
                    Arc::new(image)
                });
                cost += core::mem::size_of::<Glyph>();
                glyphs.push(Glyph { x, y, image: pixels.clone() });
            });
            while self.bytes + cost > LABEL_CACHE_BYTES || self.entries.len() >= 256 {
                let Some(c) = self.entries.pop_back() else { break };
                self.bytes -= c.cost;
            }
            self.bytes += cost;
            self.entries.push_front(Caption {
                text: text.into(),
                size,
                extent: layout.size(),
                width,
                layout,
                cost,
                glyphs,
            });
        }
        self.entries.front()
    }
}

struct Frame {
    size: (u16, u16),
    scene: RenderContext,
    pixels: Pixmap,
    resources: Resources,
}

pub struct Renderer {
    captions: Captions,
    frame: Option<Frame>,
}

fn rgb(c: u32) -> peniko::Color {
    peniko::Color::from_rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn mix(a: u32, b: u32, weight: u32) -> u32 {
    let channel = |s: u32| ((((a >> s) & 255) * (255 - weight) + ((b >> s) & 255) * weight + 127) / 255) << s;
    channel(16) | channel(8) | channel(0)
}

fn rounded(scene: &mut RenderContext, rect: kurbo::Rect, radius: f64, color: u32) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    scene.set_paint(rgb(color));
    scene.fill_path(&rounded_path(rect, kurbo::RoundedRectRadii::from_single_radius(radius)));
}

fn solid(scene: &mut RenderContext, rect: kurbo::Rect, color: u32) {
    if rect.width() > 0.0 && rect.height() > 0.0 {
        scene.set_paint(rgb(color));
        scene.fill_rect(&rect);
    }
}

fn caption(
    scene: &mut RenderContext,
    c: &Caption,
    rect: kurbo::Rect,
    screen: kurbo::Rect,
    color: u32,
    center: bool,
) {
    let clip = rect.intersect(screen);
    if clip.width() <= 0.0 || clip.height() <= 0.0 {
        return;
    }
    let offset = if center { ((rect.width() - f64::from(c.extent[0])).max(0.0) / 2.0) as i32 } else { 0 };
    let x = rect.x0 + f64::from(offset);
    let y = rect.y0 + ((rect.height() - f64::from(c.extent[1])) / 2.0) as i32 as f64;
    caption_at(scene, c, x, y, clip, color);
}

fn caption_at(scene: &mut RenderContext, c: &Caption, x: f64, y: f64, clip: kurbo::Rect, color: u32) {
    caption_tinted(scene, c, x, y, clip, rgb(color));
}

fn caption_tinted(
    scene: &mut RenderContext,
    c: &Caption,
    x: f64,
    y: f64,
    clip: kurbo::Rect,
    color: peniko::Color,
) {
    if clip.is_zero_area() {
        return;
    }
    scene.push_clip_rect(&clip);
    scene.set_tint(Some(Tint { color, mode: TintMode::AlphaMask }));
    for g in &c.glyphs {
        let (gx, gy) = (x + f64::from(g.x), y + f64::from(g.y));
        let ink = kurbo::Rect::new(gx, gy, gx + f64::from(g.image.width()), gy + f64::from(g.image.height()));
        if ink.x1 <= clip.x0 || ink.x0 >= clip.x1 || ink.y1 <= clip.y0 || ink.y0 >= clip.y1 {
            continue;
        }
        scene.set_paint(Image {
            image: ImageSource::Pixmap(g.image.clone()),
            sampler: peniko::ImageSampler { quality: peniko::ImageQuality::Low, ..Default::default() },
        });
        scene.set_paint_transform(kurbo::Affine::translate((gx, gy)));
        scene.fill_rect(&ink);
    }
    scene.reset_paint_transform();
    scene.set_tint(None);
    scene.pop_clip();
}

fn paint_text_field(
    scene: &mut RenderContext,
    label: &Caption,
    item: &RuiShellItemV2,
    bar: RuiShellBar,
    screen: kurbo::Rect,
) {
    let (clip, x, y) = item.placement(label);
    let clip = clip.intersect(screen);
    if clip.is_zero_area() {
        return;
    }
    let fg = item.ink(bar);
    let mut selected = Vec::new();
    if item.flags & EDIT != 0 && item.anchor != item.focus {
        label.layout.selection_rects(item.anchor as usize, item.focus as usize, |[l, t, r, b]| {
            let box_ = kurbo::Rect::new(x + l, y + t, x + r, y + b).intersect(clip);
            if !box_.is_zero_area() {
                selected.push(box_);
            }
        });
    }
    caption_at(scene, label, x, y, clip, fg);
    for selection in selected {
        solid(scene, selection, item.selection_bg);
        caption_at(scene, label, x, y, selection, item.selection_fg);
    }
    if item.flags & CARET != 0 {
        let (byte, rect) = label.caret(item.focus);
        let stop = RuiShellStop::at(byte, rect, x, y);
        let left = f64::from(stop.x);
        let top = f64::from(stop.y);
        solid(
            scene,
            kurbo::Rect::new(left, top, left + 1., top + f64::from(stop.h)).intersect(clip),
            item.caret_color,
        );
    }
}

fn control(
    scene: &mut RenderContext,
    labels: &mut Captions,
    bar: RuiShellBar,
    item: &RuiShellItemV2,
    text: &str,
    screen: kurbo::Rect,
) {
    let raw = kurbo::Rect::new(
        f64::from(item.x),
        f64::from(item.y),
        f64::from(item.x) + f64::from(item.w),
        f64::from(item.y) + f64::from(item.h),
    );
    let visible = raw.intersect(screen);
    if visible.width() <= 0.0 || visible.height() <= 0.0 {
        return;
    }
    // Bound offscreen path coordinates while keeping rounded corners beyond the viewport.
    let rect = raw.intersect(screen.inflate(32.0, 32.0));
    let active = item.flags & 2 != 0;
    let hover = item.flags & 1 != 0;
    if matches!(item.role, 4..=6) {
        let is_filter = item.role == 5;
        if is_filter {
            rounded(scene, rect, 8.0, if hover || active { bar.accent } else { bar.border });
            rounded(scene, rect.inflate(-1., -1.), 7.0, mix(bar.panel, 0, 48));
        }
        if item.flags & (EDIT | WRAP) != 0 {
            if let Some(label) = labels.shaped(text, 14, item.wrap_width()) {
                paint_text_field(scene, label, item, bar, screen);
            }
            return;
        }
        let left = raw.x0 + if is_filter { 10. } else { 0. };
        if let Some(label) = labels.get(text, if item.role == 4 { 19 } else { 14 }) {
            caption(
                scene,
                label,
                kurbo::Rect::new(left, raw.y0, raw.x1 - 3., raw.y1),
                screen,
                item.ink(bar),
                false,
            );
        }
        return;
    }
    let fill = if active {
        mix(bar.panel, bar.accent, 68)
    } else if hover {
        mix(bar.panel, bar.accent, 38)
    } else if item.role == 1 {
        mix(bar.panel, bar.accent, 23)
    } else {
        mix(bar.panel, bar.foreground, 12)
    };
    let edge = if active || hover { bar.accent } else { bar.border };
    let radius = if bar.kind == 1 { 10.0 } else { 12.0 };
    rounded(scene, rect, radius, edge);
    rounded(scene, rect.inflate(-1., -1.), radius - 1., fill);
    let mut content = raw.inflate(-4., -1.);
    if matches!(bar.kind, 1 | 3) && raw.height() >= 42.0 && raw.width() >= 24.0 {
        let cx = (raw.x0 + raw.x1) * 0.5;
        let cy = raw.y0 + (raw.height() - 16.0) * 0.5;
        let icon = kurbo::Rect::new(cx - 9., cy - 9., cx + 9., cy + 9.);
        if icon.intersect(screen).width() > 0. && icon.intersect(screen).height() > 0. {
            if item.role == 1 && item.flags & 4 == 0 {
                for dy in [-6., 1.] {
                    for dx in [-6., 1.] {
                        rounded(
                            scene,
                            kurbo::Rect::new(cx + dx, cy + dy, cx + dx + 5., cy + dy + 5.),
                            1.,
                            bar.accent,
                        );
                    }
                }
            } else if item.role == 2 && item.flags & 4 == 0 {
                rounded(scene, icon, 4., bar.accent);
                if let Some(letter) = text.chars().next() {
                    let mut utf8 = [0; 4];
                    if let Some(mark) = labels.get(letter.encode_utf8(&mut utf8), 13) {
                        caption(scene, mark, icon, screen, bar.panel, true);
                    }
                }
            } else if item.role == 3 {
                rounded(scene, icon, 9., bar.border);
                rounded(scene, icon.inflate(-4., -4.), 5., bar.accent);
            }
        }
        content.y0 = raw.y1 - if bar.kind == 3 { 26. } else { 20. };
    }
    if !text.is_empty()
        && let Some(label) = labels.get(text, if bar.kind == 1 { 12 } else { 13 })
    {
        caption(scene, label, content, screen, item.ink(bar), true);
    }
}

impl Renderer {
    pub(crate) fn new() -> Option<Self> {
        Some(Self::with_font(LabelFont::from_static(FONT)?))
    }

    pub(crate) fn with_font(font: LabelFont) -> Self {
        Self {
            captions: Captions { font, raster: GlyphRasterizer::new(), entries: VecDeque::new(), bytes: 0 },
            frame: None,
        }
    }

    pub(super) fn stops(&mut self, item: &RuiShellItemV2, text: &str) -> Option<Vec<RuiShellStop>> {
        let label = self.captions.shaped(text, 14, None)?;
        let (_, x, y) = item.placement(label);
        let mut stops = Vec::new();
        label.layout.caret_stops(|byte, rect| stops.push(RuiShellStop::at(byte, rect, x, y)));
        stops.sort_unstable_by_key(|s| s.byte);
        stops.dedup_by_key(|s| s.byte);
        Some(stops)
    }

    fn surface(&mut self, size: (u16, u16)) -> (&mut Frame, &mut Captions) {
        if self.frame.as_ref().is_some_and(|f| f.size != size) {
            self.frame.take();
        }
        let f = self.frame.get_or_insert_with(|| Frame {
            size,
            scene: RenderContext::new(size.0, size.1),
            pixels: Pixmap::new(size.0, size.1),
            resources: Resources::new(),
        });
        f.scene.reset();
        (f, &mut self.captions)
    }

    pub(crate) fn paint<'a>(
        &mut self,
        bar: RuiShellBar,
        items: impl Iterator<Item = (RuiShellItemV2, alloc::borrow::Cow<'a, str>)>,
        dest: &mut [u32],
        stride: usize,
    ) -> bool {
        self.paint_view(bar, [0, 0, bar.width, bar.height], items, dest, stride)
    }

    pub(crate) fn paint_view<'a>(
        &mut self,
        bar: RuiShellBar,
        [x, y, w, h]: [u32; 4],
        items: impl Iterator<Item = (RuiShellItemV2, alloc::borrow::Cow<'a, str>)>,
        dest: &mut [u32],
        stride: usize,
    ) -> bool {
        let size = (w as u16, h as u16);
        let (f, captions) = self.surface(size);
        let screen = kurbo::Rect::new(0., 0., f64::from(w), f64::from(h));
        let viewport = kurbo::Rect::new(
            -f64::from(x),
            -f64::from(y),
            f64::from(bar.width - x),
            f64::from(bar.height - y),
        );
        solid(&mut f.scene, viewport, bar.border);
        solid(&mut f.scene, viewport.inflate(-1., -1.), bar.panel);
        for (mut item, text) in items {
            item.x = item.x.saturating_sub(x as i32);
            item.y = item.y.saturating_sub(y as i32);
            control(&mut f.scene, captions, bar, &item, &text, screen);
        }
        f.scene.flush();
        f.scene.render(&mut f.pixels, &mut f.resources);
        RgbaFrame::new(size.0.into(), size.1.into(), f.pixels.data_as_u8_slice())
            .and_then(|frame| frame.copy_xrgb(dest, stride, 0..size.0.into(), 0..size.1.into(), [0; 3]))
            .is_some()
    }
}

impl Caption {
    fn caret(&self, focus: u32) -> (usize, [f64; 4]) {
        let mut result = (0, [0.; 4]);
        self.layout.caret_stops(|byte, rect| {
            if byte <= focus as usize && byte >= result.0 {
                result = (byte, rect);
            }
        });
        result
    }
}

impl RuiShellItemV2 {
    fn ink(&self, bar: RuiShellBar) -> u32 {
        if self.flags & COLOR != 0 {
            self.foreground
        } else if self.flags & 8 != 0 && self.role >= 4 {
            mix(bar.panel, bar.foreground, 140)
        } else {
            bar.foreground
        }
    }
    fn wrap_width(&self) -> Option<u32> {
        (self.flags & WRAP != 0).then(|| (self.w - 3).max(1) as u32)
    }
    fn placement(&self, label: &Caption) -> (kurbo::Rect, f64, f64) {
        let left = f64::from(self.x) + if self.role == 5 { 10. } else { 0. };
        let top = f64::from(self.y);
        let clip =
            kurbo::Rect::new(left, top, f64::from(self.x) + f64::from(self.w) - 3., top + f64::from(self.h));
        let y = if self.flags & WRAP != 0 {
            top
        } else {
            top + f64::from(((f64::from(self.h) - f64::from(label.extent[1])) / 2.) as i32)
        };
        let scroll = if self.scroll_x < 0 {
            let (_, caret) = label.caret(self.focus);
            f64::from((nearest(caret[0]) - (clip.width() as i32).saturating_sub(1).max(0)).max(0))
        } else {
            f64::from(self.scroll_x)
        };
        (clip, left - scroll, y)
    }
}

impl RuiShellStop {
    fn at(byte: usize, [left, top, _, bottom]: [f64; 4], x: f64, y: f64) -> Self {
        Self {
            byte: byte as u32,
            x: nearest(x + left),
            y: nearest(y + top),
            h: ((bottom - top + 0.5) as i32).max(1),
        }
    }
}

fn nearest(value: f64) -> i32 {
    (value + if value < 0. { -0.5 } else { 0.5 }) as i32
}
