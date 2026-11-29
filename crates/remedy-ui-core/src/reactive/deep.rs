//! Stack growth around recursion through application code, such as a memo reading a memo.

/// Keep enough stack for dispatch, runtime bookkeeping and the computation before its next read.
const RED_ZONE: usize = 256 << 10;
const SEGMENT: usize = 8 << 20;

#[inline]
pub(crate) fn deeper<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_os = "none"))]
    {
        stacker::maybe_grow(RED_ZONE, SEGMENT, f)
    }
    #[cfg(target_os = "none")]
    {
        on_host_stack(f, |run| super::runtime::with_stack(RED_ZONE, SEGMENT, run))
    }
}

// The host only transports a synchronous callback. Its captured borrows and arbitrary
// return type remain entirely in Rust on the calling thread.
#[cfg(any(target_os = "none", test))]
#[allow(clippy::expect_used, reason = "the embedding stack provider must run the callback exactly once")]
fn on_host_stack<R>(f: impl FnOnce() -> R, host: impl FnOnce(&mut dyn FnMut())) -> R {
    let mut pending = Some(f);
    let mut result = None;
    host(&mut || {
        let f = pending.take().expect("stack host called the computation twice");
        result = Some(f());
    });
    result.expect("stack host skipped the computation")
}

#[cfg(test)]
mod tests {
    use super::on_host_stack;

    #[test]
    fn transports_borrows_across_reentrant_host_calls() {
        let mut value = 1;
        let borrowed = on_host_stack(|| on_host_stack(|| &mut value, |run| run()), |run| run());
        *borrowed += 2;
        assert_eq!(value, 3);
    }

    #[test]
    #[should_panic(expected = "stack host skipped the computation")]
    fn rejects_skipped_callback() {
        on_host_stack(|| 1, |_| {});
    }

    #[test]
    #[should_panic(expected = "stack host called the computation twice")]
    fn rejects_repeated_callback() {
        on_host_stack(
            || 1,
            |run| {
                run();
                run();
            },
        );
    }
}
