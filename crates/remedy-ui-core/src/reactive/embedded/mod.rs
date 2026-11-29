//! The runtime owned by an embedding application's UI thread.

use super::error::ReactiveError;
use super::runtime::Runtime;
use spin::Once;

#[cfg(target_os = "none")]
#[allow(unsafe_code)]
mod ffi;

/// Reactive state for one UI thread. The embedding application owns it in thread-local storage.
/// Remove access to the runtime before dropping it. Dropping it closes its posting queue,
/// releases pending closures and invalidates its handles.
pub struct EmbeddedRuntime {
    runtime: Runtime,
    stack: fn(usize, usize, &mut dyn FnMut()),
}

/// A synchronous, single-use request for the calling thread's runtime. Dropping it reports
/// that no runtime is available. The borrow cannot escape the accessor or cross threads.
pub struct RuntimeVisit<'a>(&'a mut dyn FnMut(&EmbeddedRuntime));

impl RuntimeVisit<'_> {
    /// Services the request with this thread's live runtime.
    pub fn with(self, runtime: &EmbeddedRuntime) {
        self.0(runtime);
    }
}

type Accessor = fn(RuntimeVisit<'_>);

static ACCESS: Once<Accessor> = Once::new();

/// Installs the embedding application's thread-local runtime accessor once per process.
/// Returns true for the first installation, false for subsequent attempts, including a
/// repeat of the same accessor. Until installed, fallible accesses report `RuntimeGone`.
///
/// The accessor calls [`RuntimeVisit::with`] once if this thread has a live runtime, and
/// drops the visit otherwise (including during teardown). It must use only the embedding
/// application's thread storage to find the runtime. The visit may invoke user code that
/// accesses this same runtime recursively: allow shared reborrows and release locks before
/// entering it. A different thread supplies its own runtime.
pub fn install_runtime_accessor(accessor: fn(RuntimeVisit<'_>)) -> bool {
    let mut installed = false;
    ACCESS.call_once(|| {
        installed = true;
        accessor
    });
    installed
}

fn with_embedded<R>(f: impl FnOnce(&EmbeddedRuntime) -> R) -> Result<R, ReactiveError> {
    let access = ACCESS.get().ok_or(ReactiveError::RuntimeGone)?;
    let mut f = Some(f);
    let mut result = None;
    access(RuntimeVisit(&mut |runtime| {
        if let Some(f) = f.take() {
            result = Some(f(runtime));
        }
    }));
    result.ok_or(ReactiveError::RuntimeGone)
}

pub(super) fn with_rt<R>(f: impl FnOnce(&Runtime) -> R) -> Result<R, ReactiveError> {
    with_embedded(|embedded| f(&embedded.runtime))
}

pub(super) fn with_stack(red_zone: usize, segment_size: usize, run: &mut dyn FnMut()) {
    if let Err(err) = with_embedded(|embedded| (embedded.stack)(red_zone, segment_size, run)) {
        err.raise(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Arc, Barrier};

    thread_local! {
        static LOCAL: RefCell<Option<EmbeddedRuntime>> = const { RefCell::new(None) };
    }

    fn access(visit: RuntimeVisit<'_>) {
        let _ = LOCAL.try_with(|slot| {
            if let Some(runtime) = slot.borrow().as_ref() {
                visit.with(runtime);
            }
        });
    }

    fn hosted_stack(red_zone: usize, segment: usize, run: &mut dyn FnMut()) {
        stacker::maybe_grow(red_zone, segment, run);
    }

    #[test]
    fn accessor_is_single_install_thread_local_reentrant_and_teardown_aware() -> Result<(), ReactiveError> {
        assert_eq!(with_rt(|rt| rt.id), Err(ReactiveError::RuntimeGone));
        assert!(install_runtime_accessor(access));
        assert!(!install_runtime_accessor(|_| {}));
        assert_eq!(with_rt(|rt| rt.id), Err(ReactiveError::RuntimeGone));

        let barrier = Arc::new(Barrier::new(2));
        let worker = |barrier: Arc<Barrier>| -> Result<u32, ReactiveError> {
            LOCAL.with(|slot| {
                slot.replace(Some(EmbeddedRuntime { runtime: Runtime::new(), stack: hosted_stack }));
            });
            let id = with_rt(|rt| rt.id)?;
            barrier.wait();
            let nested = with_rt(|_| with_rt(|rt| rt.id))??;
            assert_eq!(id, nested);
            let mut stack_id = None;
            with_stack(256 << 10, 8 << 20, &mut || stack_id = with_rt(|rt| rt.id).ok());
            assert_eq!(stack_id, Some(id));
            let runtime = LOCAL.with(|slot| slot.take());
            drop(runtime);
            assert_eq!(with_rt(|rt| rt.id), Err(ReactiveError::RuntimeGone));
            Ok(id)
        };
        let child_barrier = barrier.clone();
        let child = std::thread::spawn(move || worker(child_barrier));
        let own = worker(barrier)?;
        let other = child.join().unwrap_or_else(|p| std::panic::resume_unwind(p))?;
        assert_ne!(own, other);
        Ok(())
    }
}
