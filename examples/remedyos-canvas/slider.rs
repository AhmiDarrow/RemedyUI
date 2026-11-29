use super::WIDTH;
#[cfg(not(feature = "retained"))]
use super::{HEIGHT, Message, log, present};
use remedy_ui_engine::raster::{RenderContext, kurbo, peniko::Color, rounded_path};
use remedy_ui_widgets::slider::{SliderKey, SliderRange, SliderStyle};

pub(super) const RANGE: SliderRange = SliderRange::new(0.0, 100.0, 25.0);

pub(super) fn draw(scene: &mut RenderContext, value: f64, height: f32) {
    let style = SliderStyle {
        track: Color::from_rgb8(0x12, 0x34, 0x56),
        fill: Color::from_rgb8(0xde, 0x70, 0x21),
        thumb: Color::from_rgb8(0xe2, 0xe8, 0xf5),
        thumb_width: Some(24.0),
        track_height: 8.0,
    };
    RANGE.paint(value, false, [WIDTH as f32, height], style, |bounds, radius, color| {
        let [x0, y0, x1, y1] = bounds.map(f64::from);
        let rect = kurbo::Rect::new(x0, y0, x1, y1);
        scene.set_paint(color);
        scene.fill_path(&rounded_path(rect, kurbo::RoundedRectRadii::from_single_radius(f64::from(radius))));
    });
}

pub(super) fn extended_key(code: usize) -> Option<SliderKey> {
    Some(match code {
        72 => SliderKey::Up,
        80 => SliderKey::Down,
        75 => SliderKey::Left,
        77 => SliderKey::Right,
        73 => SliderKey::PageUp,
        81 => SliderKey::PageDown,
        71 => SliderKey::Home,
        79 => SliderKey::End,
        _ => return None,
    })
}

#[cfg(not(feature = "retained"))]
pub(super) fn run(id: usize, x: usize, y: usize) -> Option<()> {
    let mut value = 25.0;
    let mut dragging = false;
    let mut frame = 0;
    let mut dirty = true;
    loop {
        if dirty {
            present(id, |scene| draw(scene, value, HEIGHT as f32))?;
            frame += 1;
            log(format_args!("frame={frame}|x={x}|y={y}|control=slider|value={value}"));
            dirty = false;
        }
        let event = Message::call(format_args!("REMEDY|canvas|op=event|id={id}"))?;
        let next = match event.number("kind")? {
            0 => {
                Message::call(format_args!("REMEDY|sys|op=sleep|ms=20"))?;
                None
            }
            1 if event.number("b")? == 1 => {
                let code = event.number("a")?;
                if code == 1 {
                    return Some(());
                }
                if event.number("c")? != 0 {
                    extended_key(code).map(|key| RANGE.on_key(value, key, false))
                } else {
                    None
                }
            }
            2 => {
                dragging = event.number("a")? != 0;
                if dragging {
                    Some(RANGE.at_x(event.field("b")?.parse::<i32>().ok()? as f32, WIDTH as f32, false))
                } else {
                    None
                }
            }
            3 if dragging => {
                Some(RANGE.at_x(event.field("a")?.parse::<i32>().ok()? as f32, WIDTH as f32, false))
            }
            6 => return Some(()),
            _ => None,
        };
        if let Some(next) = next
            && next != value
        {
            value = next;
            dirty = true;
        }
    }
}
