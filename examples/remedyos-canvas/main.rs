#![no_std]
#![no_main]

extern crate alloc;

mod heap;
#[cfg(all(feature = "label", not(feature = "retained")))]
mod label;
#[cfg(all(feature = "label", not(feature = "retained")))]
use label::run as run_window;
#[cfg(feature = "retained")]
mod host_threads;
#[cfg(feature = "retained")]
mod retained;
#[cfg(feature = "retained")]
mod stack;
#[cfg(feature = "retained")]
use retained::run as run_window;
#[cfg(any(feature = "retained", all(feature = "slider", not(feature = "label"))))]
mod slider;
#[cfg(all(feature = "slider", not(any(feature = "retained", feature = "label"))))]
use slider::run as run_window;

use core::fmt::{self, Write};
use core::panic::PanicInfo;
use remedy_ui_engine::raster::{Pixmap, RenderContext, Resources, kurbo, peniko};
use remedy_ui_platform::framebuffer::RgbaFrame;

const WIDTH: usize = 192;
const HEIGHT: usize = 96;
const PITCH: usize = WIDTH + 4;
const WORDS: usize = PITCH * HEIGHT;

unsafe extern "C" {
    fn wire(input: *const u8, len: usize, output: *mut u8, capacity: usize) -> isize;
}

struct Message {
    bytes: [u8; 192],
    used: usize,
}

impl Message {
    fn new() -> Self {
        Self { bytes: [0; 192], used: 0 }
    }

    fn call(args: fmt::Arguments<'_>) -> Option<Self> {
        let mut request = Self::new();
        request.write_fmt(args).ok()?;
        let mut reply = Self::new();
        // wire reads the initialized prefix and copies a response to the supplied output slice.
        let len = unsafe {
            wire(request.bytes.as_ptr(), request.used, reply.bytes.as_mut_ptr(), reply.bytes.len())
        };
        reply.used = usize::try_from(len).ok()?;
        reply.bytes.get(..reply.used)?;
        Some(reply)
    }

    fn text(&self) -> Option<&str> {
        core::str::from_utf8(self.bytes.get(..self.used)?).ok()
    }

    fn field(&self, key: &str) -> Option<&str> {
        self.text()?
            .split('|')
            .filter_map(|field| field.split_once('='))
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value)
    }

    fn number(&self, key: &str) -> Option<usize> {
        self.field(key)?.parse().ok()
    }
}

impl Write for Message {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.used.checked_add(text.len()).ok_or(fmt::Error)?;
        self.bytes.get_mut(self.used..end).ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
        self.used = end;
        Ok(())
    }
}

fn log(args: fmt::Arguments<'_>) {
    let _ = Message::call(format_args!(
        "REMEDY|log|text=REMEDY|canvasprobe|{args}|client=remedyui-rust|raster=vello"
    ));
}

#[cfg(not(any(feature = "slider", feature = "label")))]
fn draw_halves(scene: &mut RenderContext, frame: usize) {
    for half in 0..2 {
        let blue = (half == 0) == (frame == 1);
        scene.set_paint(if blue {
            peniko::Color::from_rgb8(0x12, 0x34, 0x56)
        } else {
            peniko::Color::from_rgb8(0xde, 0x70, 0x21)
        });
        let x = (half * WIDTH / 2) as f64;
        let rect = kurbo::Rect::new(x, 0.0, x + (WIDTH / 2) as f64, HEIGHT as f64);
        scene.fill_path(&remedy_ui_engine::raster::rounded_path(
            rect,
            kurbo::RoundedRectRadii::from_single_radius(24.0),
        ));
    }
}

fn paint(addr: usize, draw: impl FnOnce(&mut RenderContext)) -> Option<()> {
    let mut scene = RenderContext::new(WIDTH as u16, HEIGHT as u16);
    scene.set_paint(peniko::Color::from_rgb8(7, 27, 41));
    scene.fill_rect(&kurbo::Rect::new(0.0, 0.0, WIDTH as f64, HEIGHT as f64));
    draw(&mut scene);
    let mut pixmap = Pixmap::new(WIDTH as u16, HEIGHT as u16);
    scene.render(&mut pixmap, &mut Resources::new());
    let pixels = RgbaFrame::new(WIDTH, HEIGHT, pixmap.data_as_u8_slice())?;
    // This mapping is exclusive to the client until the canvas present call.
    let dst = unsafe { core::slice::from_raw_parts_mut(addr as *mut u32, WORDS) };
    pixels.copy_xrgb(dst, PITCH, 0..WIDTH, 0..HEIGHT, [0; 3])?;
    Some(())
}

#[cfg(all(not(feature = "retained"), any(not(feature = "slider"), feature = "label")))]
fn wait_key(id: usize, key: usize) -> Option<()> {
    for _ in 0..2000 {
        let reply = Message::call(format_args!("REMEDY|canvas|op=event|id={id}"))?;
        if reply.number("kind")? == 1 && reply.number("a")? == key && reply.number("b")? == 1 {
            return Some(());
        }
        Message::call(format_args!("REMEDY|sys|op=sleep|ms=20"))?;
    }
    None
}

fn present(id: usize, draw: impl FnOnce(&mut RenderContext)) -> Option<()> {
    let shm = Message::call(format_args!("REMEDY|shm|op=create|bytes={}", WORDS * 4))?;
    let handle = shm.number("id")?;
    let result = (|| {
        let gen_id = shm.number("gen")?;
        let addr = shm.number("addr")?;
        if addr == 0 || !addr.is_multiple_of(align_of::<u32>()) || shm.number("bytes")? < WORDS * 4 {
            return None;
        }
        paint(addr, draw)?;
        let reply = Message::call(format_args!(
            "REMEDY|canvas|op=present|id={id}|shm={handle}|gen={gen_id}|w={WIDTH}|h={HEIGHT}|stride={}",
            PITCH * 4
        ))?;
        (reply.number("ok")? == 1).then_some(())
    })();
    // The compositor holds its own reference to the published frame.
    let dropped = Message::call(format_args!("REMEDY|shm|op=drop|id={handle}"))?;
    (dropped.number("ok")? == 1).then_some(())?;
    result
}

#[cfg(not(any(feature = "slider", feature = "label")))]
fn run_window(id: usize, x: usize, y: usize) -> Option<()> {
    for (frame, key) in [(1, 30), (2, 48)] {
        present(id, |scene| draw_halves(scene, frame))?;
        log(format_args!("frame={frame}|x={x}|y={y}"));
        wait_key(id, key)?;
    }
    Some(())
}

fn canvas() -> Option<()> {
    let window =
        Message::call(format_args!("REMEDY|canvas|op=new|w={WIDTH}|h={HEIGHT}|title=RemedyUI Canvas"))?;
    let id = window.number("id")?;
    let result = (|| {
        let x = window.number("x")?;
        let y = window.number("y")?;
        run_window(id, x, y)
    })();
    let closed = Message::call(format_args!("REMEDY|canvas|op=close|id={id}"))?;
    (closed.number("ok")? == 1).then_some(())?;
    result
}

#[unsafe(no_mangle)]
extern "C" fn main(_argc: i32, _argv: *const *const u8) -> i32 {
    let ok = canvas().is_some();
    log(format_args!("result={}", if ok { "ok" } else { "failed" }));
    // App workers have joined and all raster and runtime resources are out of scope.
    unsafe { heap::finish() };
    i32::from(!ok)
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    let input = b"REMEDY|sys|op=exit|code=1";
    let mut output = [0; 64];
    loop {
        // This constant request has no dependencies on formatting or allocation.
        unsafe { wire(input.as_ptr(), input.len(), output.as_mut_ptr(), output.len()) };
    }
}
