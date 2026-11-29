use super::{RuiShellBar, RuiShellItem};
use alloc::{collections::VecDeque, string::String, sync::Arc, vec::Vec};
use remedy_ui_engine::raster::{
    Image, ImageSource, Pixmap, RenderContext, Resources, Tint, TintMode, kurbo, peniko, rounded_path,
};
use remedy_ui_platform::framebuffer::RgbaFrame;
use remedy_ui_text::{GlyphRasterizer, label::LabelFont};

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
        if let Some(i) = self.entries.iter().position(|c| c.text == text && c.size == size) {
            let label = self.entries.remove(i)?;
            self.entries.push_front(label);
        } else {
            let layout = self.font.shape(text, f32::from(size))?;
            let mut glyphs = Vec::new();
            let mut cost = text.len();
            layout.draw(&mut self.raster, |x, y, g| {
                let mut image = Pixmap::new(g.width as u16, g.height as u16);
                for (pixel, v) in image.data_as_u8_slice_mut().as_chunks_mut::<4>().0.iter_mut().zip(g.data) {
                    pixel.fill(v);
                }
                cost += image.data_as_u8_slice().len();
                glyphs.push(Glyph { x, y, image: Arc::new(image) });
            });
            while self.bytes + cost > LABEL_CACHE_BYTES || self.entries.len() >= 256 {
                let Some(c) = self.entries.pop_back() else { break };
                self.bytes -= c.cost;
            }
            self.bytes += cost;
            self.entries.push_front(Caption { text: text.into(), size, extent: layout.size(), cost, glyphs });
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
    scene.push_clip_rect(&clip);
    scene.set_tint(Some(Tint { color: rgb(color), mode: TintMode::AlphaMask }));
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

fn control(scene: &mut RenderContext, labels: &mut Captions, bar: RuiShellBar, item: &RuiShellItem) {
    let screen = kurbo::Rect::new(0., 0., f64::from(bar.width), f64::from(bar.height));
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
    let label_bytes = &item.label[..item.label.iter().position(|&b| b == 0).unwrap_or(item.label.len())];
    let text = String::from_utf8_lossy(label_bytes);
    if matches!(item.role, 4..=6) {
        let is_filter = item.role == 5;
        if is_filter {
            rounded(scene, rect, 8.0, if hover || active { bar.accent } else { bar.border });
            rounded(scene, rect.inflate(-1., -1.), 7.0, mix(bar.panel, 0, 48));
        }
        let left = raw.x0 + if is_filter { 10. } else { 0. };
        if let Some(label) = labels.get(&text, if item.role == 4 { 19 } else { 14 }) {
            caption(
                scene,
                label,
                kurbo::Rect::new(left, raw.y0, raw.x1 - 3., raw.y1),
                screen,
                if item.flags & 8 != 0 { mix(bar.panel, bar.foreground, 140) } else { bar.foreground },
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
            if item.role == 1 {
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
        && let Some(label) = labels.get(&text, if bar.kind == 1 { 12 } else { 13 })
    {
        caption(scene, label, content, screen, bar.foreground, true);
    }
}

impl Renderer {
    pub(crate) fn new() -> Option<Self> {
        Some(Self {
            captions: Captions {
                font: LabelFont::from_static(FONT)?,
                raster: GlyphRasterizer::new(),
                entries: VecDeque::new(),
                bytes: 0,
            },
            frame: None,
        })
    }

    pub(crate) fn paint(
        &mut self,
        bar: RuiShellBar,
        items: &[RuiShellItem],
        dest: &mut [u32],
        stride: usize,
    ) -> bool {
        let size = (bar.width as u16, bar.height as u16);
        if self.frame.as_ref().is_none_or(|f| f.size != size) {
            self.frame.take();
            self.frame = Some(Frame {
                size,
                scene: RenderContext::new(size.0, size.1),
                pixels: Pixmap::new(size.0, size.1),
                resources: Resources::new(),
            });
        }
        let Some(f) = self.frame.as_mut() else { return false };
        f.scene.reset();
        let viewport = kurbo::Rect::new(0., 0., f64::from(bar.width), f64::from(bar.height));
        solid(&mut f.scene, viewport, bar.border);
        solid(&mut f.scene, viewport.inflate(-1., -1.), bar.panel);
        for item in items {
            control(&mut f.scene, &mut self.captions, bar, item);
        }
        f.scene.flush();
        f.scene.render(&mut f.pixels, &mut f.resources);
        RgbaFrame::new(size.0.into(), size.1.into(), f.pixels.data_as_u8_slice())
            .and_then(|frame| frame.copy_xrgb(dest, stride, 0..size.0.into(), 0..size.1.into(), [0; 3]))
            .is_some()
    }
}
