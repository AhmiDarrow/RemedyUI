#![no_std]
#![no_main]

use core::fmt::{self, Write};
use core::panic::PanicInfo;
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

    fn number(&self, key: &str) -> Option<usize> {
        self.text()?
            .split('|')
            .filter_map(|field| field.split_once('='))
            .find(|(name, _)| *name == key)?
            .1
            .parse()
            .ok()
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
    let _ = Message::call(format_args!("REMEDY|log|text=REMEDY|canvasprobe|{args}|client=remedyui-rust"));
}

fn paint(addr: usize, frame: usize) -> Option<()> {
    let mut rgba = [0; WIDTH * 4];
    for (col, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let left = (col < WIDTH / 2) == (frame == 1);
        pixel.copy_from_slice(if left { &[0x12, 0x34, 0x56, 255] } else { &[0xde, 0x70, 0x21, 255] });
    }
    let row = RgbaFrame::new(WIDTH, 1, &rgba)?;
    // The successful shm create reply grants this process WORDS aligned words until drop.
    let dst = unsafe { core::slice::from_raw_parts_mut(addr as *mut u32, WORDS) };
    for line in dst.chunks_exact_mut(PITCH) {
        row.copy_xrgb(line, PITCH, 0..WIDTH, 0..1, [0; 3])?;
    }
    Some(())
}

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

fn present(id: usize, frame: usize) -> Option<()> {
    let shm = Message::call(format_args!("REMEDY|shm|op=create|bytes={}", WORDS * 4))?;
    let handle = shm.number("id")?;
    let result = (|| {
        let gen_id = shm.number("gen")?;
        let addr = shm.number("addr")?;
        if addr == 0 || !addr.is_multiple_of(align_of::<u32>()) || shm.number("bytes")? < WORDS * 4 {
            return None;
        }
        paint(addr, frame)?;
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

fn canvas() -> Option<()> {
    let window =
        Message::call(format_args!("REMEDY|canvas|op=new|w={WIDTH}|h={HEIGHT}|title=RemedyUI Canvas"))?;
    let id = window.number("id")?;
    let result = (|| {
        let x = window.number("x")?;
        let y = window.number("y")?;
        for (frame, key) in [(1, 30), (2, 48)] {
            present(id, frame)?;
            log(format_args!("frame={frame}|x={x}|y={y}"));
            wait_key(id, key)?;
        }
        Some(())
    })();
    let closed = Message::call(format_args!("REMEDY|canvas|op=close|id={id}"))?;
    (closed.number("ok")? == 1).then_some(())?;
    result
}

#[unsafe(no_mangle)]
extern "C" fn main(_argc: i32, _argv: *const *const u8) -> i32 {
    let ok = canvas().is_some();
    log(format_args!("result={}", if ok { "ok" } else { "failed" }));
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
