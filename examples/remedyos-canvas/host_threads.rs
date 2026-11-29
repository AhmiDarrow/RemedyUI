//! The application owns each thread, its FS block and the lifetime of its UI graph.

use super::{
    Message,
    stack::{Segment, Stack},
};
use core::{
    arch::asm,
    ptr,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering},
};
use remedy_ui_core::reactive::{
    EmbeddedRuntime, Memo, RuntimeVisit, Scope, Signal, install_runtime_accessor,
};

#[repr(C)]
struct Tls {
    marker: usize,
    state: AtomicPtr<ThreadState>,
}

struct ThreadState {
    runtime: EmbeddedRuntime,
    stack: Stack,
}

const UI_MARK: usize = 0x5549;
const WORKER_MARK: usize = 0x574b;
static UI_TLS: Tls = Tls { marker: UI_MARK, state: AtomicPtr::new(ptr::null_mut()) };
static WORKER_TLS: Tls = Tls { marker: WORKER_MARK, state: AtomicPtr::new(ptr::null_mut()) };
static WORKER_OK: AtomicBool = AtomicBool::new(false);

const WORKER_STACK_BYTES: usize = 128 * 1024;
static WORKER_STACK_TOP: AtomicUsize = AtomicUsize::new(0);

fn tls_fields() -> (usize, *const ThreadState) {
    let marker: usize;
    let state: *const ThreadState;
    // Every UI entry in this application runs after the host set this thread's FS block.
    unsafe {
        asm!("mov {}, fs:[0]", "mov {}, fs:[8]", out(reg) marker, out(reg) state, options(readonly, nostack, preserves_flags))
    };
    (marker, state)
}

fn access(visit: RuntimeVisit<'_>) {
    // with_state publishes a stack-local state only to its own thread during the callback.
    if let Some(state) = unsafe { tls_fields().1.as_ref() } {
        visit.with(&state.runtime);
    }
}

fn grow_stack(red_zone: usize, bytes: usize, run: &mut dyn FnMut()) {
    let state = tls_fields().1;
    // The runtime invokes its stack provider only while access is visiting this state.
    unsafe { &*state }.stack.with_stack(red_zone, bytes, run);
}

fn with_state<R>(tls: &Tls, f: impl FnOnce() -> R) -> R {
    // Each graph uses its own thread-local, synchronous guarded-stack provider.
    let runtime = unsafe { EmbeddedRuntime::new(grow_stack) };
    let state = ThreadState { runtime, stack: Stack::new() };
    tls.state.store(ptr::from_ref(&state).cast_mut(), Ordering::Release);
    let result = f();
    tls.state.store(ptr::null_mut(), Ordering::Release);
    result
}

extern "C" fn worker() -> ! {
    let passed = with_state(&WORKER_TLS, || {
        if tls_fields().0 != WORKER_MARK {
            return false;
        }
        let (signal, scope) = Scope::new(|| Signal::new(17u32));
        signal.set(23);
        let computed = scope.run(|| {
            Memo::new(move || {
                let rsp: usize;
                // The graph uses its app-owned alternate stack and preserves FS during evaluation.
                unsafe { asm!("mov {}, rsp", out(reg) rsp, options(nomem, nostack, preserves_flags)) };
                let top = WORKER_STACK_TOP.load(Ordering::Acquire);
                !((top - WORKER_STACK_BYTES)..top).contains(&rsp)
                    && tls_fields().0 == WORKER_MARK
                    && signal.get() == 23
            })
        });
        let good = computed.is_ok_and(|m| m.get());
        scope.dispose();
        good && !signal.is_alive() && tls_fields().0 == WORKER_MARK
    });
    WORKER_OK.store(passed, Ordering::Release);
    let _ = Message::call(format_args!("REMEDY|sys|op=texit"));
    // A successful native thread exit does not return.
    panic!("native worker exit failed");
}

fn run_worker() -> Option<()> {
    let backing = Segment::new(WORKER_STACK_BYTES);
    WORKER_STACK_TOP.store(backing.top(), Ordering::Release);
    // A SysV function entry has rsp mod 16 = 8. The entry exits through the kernel.
    let rsp = backing.top() - size_of::<usize>();
    let reply = Message::call(format_args!(
        "REMEDY|sys|op=thread|rip={}|rsp={rsp}|fs={}",
        worker as *const () as usize,
        ptr::addr_of!(WORKER_TLS) as usize
    ))?;
    let tid = reply.number("tid")?;
    let joined = Message::call(format_args!("REMEDY|sys|op=tjoin|tid={tid}"));
    if joined.and_then(|r| r.number("ok")) != Some(1) {
        // The shared process allocator must outlive a worker even after a failed join.
        panic!("native worker join failed");
    }
    drop(backing);
    WORKER_OK.load(Ordering::Acquire).then_some(())
}

pub(super) fn with_ui(f: impl FnOnce() -> Option<()>) -> Option<()> {
    let reply = Message::call(format_args!("REMEDY|sys|op=tls|fs={}", ptr::addr_of!(UI_TLS) as usize))?;
    if reply.number("ok")? != 1 || !install_runtime_accessor(access) {
        return None;
    }
    with_state(&UI_TLS, || {
        let (marker, scope) = Scope::new(|| Signal::new(41u32));
        run_worker()?;
        if marker.get() != 41 || tls_fields().0 != UI_MARK {
            return None;
        }
        let result = f();
        scope.dispose();
        if marker.is_alive() || tls_fields().0 != UI_MARK {
            return None;
        }
        result
    })
}
