//! Runtime support for freestanding RemedyOS user processes.
#![no_std]
use core::{
    fmt::{self, Write},
    panic::PanicInfo,
};
mod heap;
pub use heap::finish;
unsafe extern "C" {
    fn wire(input: *const u8, len: usize, output: *mut u8, capacity: usize) -> isize;
}

pub struct Message {
    bytes: [u8; 192],
    used: usize,
}

impl Message {
    fn new() -> Self {
        Self { bytes: [0; 192], used: 0 }
    }

    pub fn call(args: fmt::Arguments<'_>) -> Option<Self> {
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

    pub fn field(&self, key: &str) -> Option<&str> {
        self.text()?
            .split('|')
            .filter_map(|field| field.split_once('='))
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value)
    }

    pub fn number(&self, key: &str) -> Option<usize> {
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

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    let input = b"REMEDY|sys|op=exit|code=1";
    let mut output = [0; 64];
    loop {
        // This constant request has no dependencies on formatting or allocation.
        unsafe { wire(input.as_ptr(), input.len(), output.as_mut_ptr(), output.len()) };
    }
}
