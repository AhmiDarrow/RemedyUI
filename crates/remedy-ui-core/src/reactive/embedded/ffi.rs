use super::{EmbeddedRuntime, Runtime};

impl EmbeddedRuntime {
    /// Creates one thread's reactive runtime with the embedding application's stack provider.
    ///
    /// # Safety
    ///
    /// When called with a red-zone size, a segment size (both in bytes) and a callback,
    /// `stack` must invoke the callback synchronously on the same thread exactly once.
    /// If fewer than the requested red-zone bytes remain, switch to a separate writable
    /// stack at least the requested segment size, properly aligned for the target ABI.
    /// Guard exhaustion, support nested switches, and restore the original stack before
    /// returning. The stack and its backing memory must outlive every callback frame.
    /// A provider unable to guarantee this must terminate the process before entering
    /// the callback. If the target permits unwinding, it must also restore the original
    /// stack during unwinding.
    pub unsafe fn new(stack: fn(usize, usize, &mut dyn FnMut())) -> Self {
        Self { runtime: Runtime::new(), stack }
    }
}
