//! Guarded stack segments for computations on this app's native x86-64 threads.

extern crate alloc;

use self::alloc::vec::Vec;
use super::Message;
use core::{
    cell::{Cell, RefCell},
    ffi::c_void,
    fmt,
};

const PAGE: usize = 4096;

struct Mapping {
    id: usize,
    generation: usize,
    address: usize,
}

impl Mapping {
    fn create(request: fmt::Arguments<'_>, size: usize) -> Self {
        let reply = Message::call(request).expect("stack mapping request failed");
        let mapping = Self {
            id: reply.number("id").expect("stack mapping unavailable"),
            generation: reply.number("gen").expect("missing stack mapping generation"),
            address: reply.number("addr").expect("missing stack mapping address"),
        };
        assert!(mapping.address != 0 && mapping.address.is_multiple_of(PAGE));
        assert_eq!(reply.number("bytes"), Some(size));
        mapping
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = Message::call(format_args!("REMEDY|shm|op=drop|id={}|gen={}", self.id, self.generation));
    }
}

pub(super) struct Segment {
    stack: Mapping,
    size: usize,
}

impl Segment {
    pub(super) fn top(&self) -> usize {
        self.stack.address.checked_add(self.size).expect("stack address overflow")
    }

    pub(super) fn new(size: usize) -> Self {
        // Reserve one anchor page, an unmapped guard page, and the stack. Ordinary
        // allocations cannot enter this reservation. This app never maps its guard.
        let reserve = size.checked_add(2 * PAGE).expect("stack segment too large");
        let anchor =
            Mapping::create(format_args!("REMEDY|shm|op=create|bytes={PAGE}|reserve={reserve}"), PAGE);
        let base = anchor.address.checked_add(2 * PAGE).expect("stack address overflow");
        let stack = Mapping::create(format_args!("REMEDY|shm|op=create|bytes={size}|at={base}"), size);
        assert_eq!(stack.address, base);
        drop(anchor);
        Self { stack, size }
    }
}

/// Per-thread scratch. A nested call can grow again without holding a borrow of the cache.
pub(super) struct Stack {
    segments: RefCell<Vec<Segment>>,
    active: Cell<usize>,
}

impl Stack {
    pub(super) const fn new() -> Self {
        Self { segments: RefCell::new(Vec::new()), active: Cell::new(0) }
    }

    pub(super) fn with_stack(&self, red_zone: usize, segment_size: usize, run: &mut dyn FnMut()) {
        let depth = self.active.get();
        let stack_pointer: usize;
        // Read only RSP. The host may call us from an initially unknown stack.
        unsafe {
            core::arch::asm!("mov {}, rsp", out(reg) stack_pointer, options(nomem, nostack, preserves_flags));
        }
        let room = depth.checked_sub(1).is_some_and(|index| {
            let cache = self.segments.borrow();
            let segment = &cache[index];
            stack_pointer
                .checked_sub(segment.stack.address)
                .is_some_and(|left| left <= segment.size && left >= red_zone)
        });
        if room {
            run();
            return;
        }

        let size = segment_size
            .max(red_zone.checked_add(PAGE).expect("stack red zone too large"))
            .checked_next_multiple_of(PAGE)
            .expect("stack segment too large");
        let top = {
            let mut cache = self.segments.borrow_mut();
            if depth == cache.len() {
                cache.push(Segment::new(size));
            } else if cache[depth].size < size {
                cache[depth] = Segment::new(size);
            }
            cache[depth].top()
        };
        self.active.set(depth + 1);
        let mut callback = run;
        // top is a live, page-aligned upper bound. The segment is private to this
        // thread until the synchronous callback returns. This target aborts on panic.
        unsafe {
            on_segment(top, invoke, (&raw mut callback).cast());
        }
        self.active.set(depth);
    }
}

unsafe extern "sysv64" fn invoke(data: *mut c_void) {
    // on_segment calls once and returns before its caller's callback reference expires.
    unsafe {
        (*data.cast::<&mut dyn FnMut()>())();
    }
}

#[unsafe(naked)]
unsafe extern "sysv64" fn on_segment(
    _top: usize,
    _invoke: unsafe extern "sysv64" fn(*mut c_void),
    _data: *mut c_void,
) {
    // Keep the old RSP above the callback's frame. SysV64 requires 16-byte
    // alignment immediately before call. No callee-saved register is modified.
    core::arch::naked_asm!(
        "mov r11, rsp",
        "mov rsp, rdi",
        "push r11",
        "sub rsp, 8",
        "mov rdi, rdx",
        "call rsi",
        "mov rsp, [rsp + 8]",
        "ret",
    )
}
