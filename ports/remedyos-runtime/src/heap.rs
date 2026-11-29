use super::Message;
use core::{
    alloc::{GlobalAlloc, Layout},
    ptr,
};
use dlmalloc::{Allocator, Dlmalloc};
use spin::Mutex;

const PAGE: usize = 4096;

struct Pages;

#[derive(Clone, Copy)]
struct Segment {
    id: usize,
    generation: usize,
}

// A segment is a private, unshared SHM object. The first page holds its release
// handle and keeps the page-aligned payloads of two objects from being adjacent.
unsafe impl Allocator for Pages {
    fn alloc(&self, size: usize) -> (*mut u8, usize, u32) {
        let map = || {
            let bytes = size.checked_next_multiple_of(PAGE)?;
            let total = bytes.checked_add(PAGE)?;
            let shm = Message::call(format_args!("REMEDY|shm|op=create|bytes={total}"))?;
            let id = shm.number("id")?;
            let generation = shm.number("gen")?;
            let addr = shm.number("addr")?;
            if addr == 0 || !addr.is_multiple_of(PAGE) || shm.number("bytes")? < total {
                Message::call(format_args!("REMEDY|shm|op=drop|id={id}|gen={generation}"))?;
                return None;
            }
            let base = addr as *mut u8;
            // Only this app owns the new mapping; its payload excludes the header.
            unsafe { base.cast::<Segment>().write(Segment { id, generation }) };
            Some((base.wrapping_add(PAGE), bytes, 0))
        };
        map().unwrap_or((ptr::null_mut(), 0, 0))
    }
    fn remap(&self, _: *mut u8, _: usize, _: usize, _: bool) -> *mut u8 {
        ptr::null_mut()
    }
    fn free_part(&self, _: *mut u8, _: usize, _: usize) -> bool {
        false
    }
    fn free(&self, ptr: *mut u8, _: usize) -> bool {
        // dlmalloc calls free with the start of a whole segment, including at shutdown.
        let Segment { id, generation } = unsafe { ptr.sub(PAGE).cast::<Segment>().read() };
        Message::call(format_args!("REMEDY|shm|op=drop|id={id}|gen={generation}"))
            .and_then(|r| r.number("ok"))
            == Some(1)
    }
    fn can_release_part(&self, _: u32) -> bool {
        false
    }
    fn allocates_zeros(&self) -> bool {
        true
    }
    fn page_size(&self) -> usize {
        PAGE
    }
}

struct Heap(Mutex<Dlmalloc<Pages>>);

// The mutex serializes dlmalloc. Its page provider formats its wires entirely
// on the stack, so requesting or releasing a page cannot reenter this allocator.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { self.0.lock().malloc(layout.size(), layout.align()) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { self.0.lock().free(ptr, layout.size(), layout.align()) }
    }
}

#[global_allocator]
static HEAP: Heap = Heap(Mutex::new(Dlmalloc::new_with_allocator(Pages)));

/// Releases the process heap before the CRT exits.
///
/// # Safety
/// Every live allocation must have been dropped and no thread may be using the heap.
pub unsafe fn finish() {
    let old = core::mem::replace(&mut *HEAP.0.lock(), Dlmalloc::new_with_allocator(Pages));
    unsafe { old.destroy() };
}
