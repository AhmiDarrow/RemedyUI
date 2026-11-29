//! Reactive state for RemedyUI.
//!
//! Components run once; state lives in [`Signal`]s; derived values are [`Memo`]s; work that
//! follows state is an [`Effect`]. A change updates exactly what depends on it, and no
//! effect ever sees half-updated state. See `docs/design/02-state-and-elements.md`.
//!
//! ```
//! use remedy_ui_core::reactive::{Effect, Memo, Signal, batch};
//! use std::{cell::RefCell, rc::Rc};
//!
//! let first = Signal::new("Ada".to_string());
//! let last = Signal::new("Lovelace".to_string());
//! let full = Memo::new(move || format!("{} {}", first.get(), last.get()));
//!
//! let seen = Rc::new(RefCell::new(Vec::new()));
//! let log = seen.clone();
//! Effect::new(move || log.borrow_mut().push(full.get()));
//!
//! batch(|| {
//!     first.set("Grace".into());
//!     last.set("Hopper".into());
//! });
//! // One run per batch: the effect never saw "Grace Lovelace".
//! assert_eq!(*seen.borrow(), ["Ada Lovelace", "Grace Hopper"]);
//! ```
//!
//! Components share values through context ([`provide_context`], [`use_context`]), fetch
//! data off the UI thread with a `Resource`, and (with the `reactive-persist` feature) keep state
//! across restarts with `Signal::persist`.
//!
//! Each UI thread has one runtime. Handles are plain ids: they may be captured by closures
//! sent to other threads, but their values are reachable only on the thread that created
//! them. Other threads use a [`Waker`] to post work to the UI thread.
//!
//! On a freestanding target, enable `embedded-reactive` and install the embedding
//! application's accessor before creating nodes. Signals, memos, effects, scopes,
//! contexts, debug inspection, and cross-thread posts use this thread's runtime.
//! Panics terminate the native process according to its `panic=abort` handler.

#[cfg(all(target_os = "none", panic = "unwind"))]
compile_error!("the freestanding reactive runtime requires panic=abort");

mod context;
pub mod debug;
mod deep;
#[cfg(any(test, target_os = "none"))]
mod embedded;
#[cfg(target_os = "none")]
pub use embedded::{EmbeddedRuntime, RuntimeVisit, install_runtime_accessor};
mod error;
#[cfg(all(feature = "reactive-persist", not(target_os = "none")))]
mod persist;
#[cfg(not(target_os = "none"))]
mod resource;
mod runtime;
mod signal;
#[cfg(not(target_os = "none"))]
mod store;
#[cfg(not(target_os = "none"))]
mod vec;
mod waker;

pub use context::{
    Caught, ErrorSink, Owner, add_panic_handler, panic_message, provide_context, remove_panic_handler,
    use_context, with_context,
};
pub use error::ReactiveError;
#[cfg(all(feature = "reactive-persist", not(target_os = "none")))]
pub use persist::{
    DEFAULT_DEBOUNCE, JsonValue, Migrate, MigrationError, Persist, PersistError, PersistStore, Plain,
};
#[cfg(not(target_os = "none"))]
pub use resource::{Cancel, Executor, FetchError, Job, Reply, Resource, Suspense, WorkerPool};
pub use signal::{
    Effect, Memo, Reaction, Scope, Signal, Source, SourceKind, Stats, batch, on_cleanup, runtime_id, stats,
    untrack,
};
#[cfg(not(target_os = "none"))]
pub use store::{Field, Segment, Store, StoreError};
#[cfg(not(target_os = "none"))]
pub use vec::{OutOfRange, SignalVec, VecDiff, VecReader};
pub use waker::{Closed, PostReport, Waker, has_posted, run_posted, set_wake_handler, waker};
