# Plan: Harden `media_image` against disposed reactive signals

## Context
In Portal v1.0.11 (`AhmiDarrow/Portal`), an app bug in `crates/web-app/src/widgets/art.rs` re-ran a `holder.bind(...)` when a loaded poster changed aspect ratio while keeping the previously built `media_image` element mounted. Re-running the binding disposed the reactive signals created by the previous run (`failed` and `shown`), and the next paint panicked inside `media_image`:

```text
crates/remedy-ui-media/src/media_image/mod.rs:391:19:
the signal was disposed; its value no longer exists
```

On WebAssembly, any Rust panic traps (`RuntimeError: unreachable executed`) and permanently kills the entire page (subsequent callbacks then hit knock-on `RefCell already borrowed` errors). Portal fixed its binding bug in `v1.0.12` (`AhmiDarrow/Portal@ec37d18`), but `media_image` should not panic and take down a whole app if an element briefly outlives the reactive scope that created its signals.

## Scope & Concrete Changes

1. **Inspect reactive signal non-panicking read API (`remedy-ui-reactive`):**
   - Check the existing non-panicking read methods on `Signal` / `ReadSignal` (e.g., `try_with` / `try_get`). If only `try_with` exists, use it; if neither exists yet, add a small non-panicking `try_with` / `try_get` helper returning `Option<...>` when the signal's scope has been disposed.

2. **Harden all element closures in `crates/remedy-ui-media/src/media_image/mod.rs`:**
   - **`el.paint` (~lines 389–424):**
     - Line 391: replace `failed.with(Option::is_some)` and `shown.with(Option::is_none)` with non-panicking reads; if either signal is already disposed, return early and draw nothing.
     - Line 415: replace `shown.get()` with a non-panicking read (`let Some(Some((img, source))) = shown.try_get() else { return };` or `try_with` equivalent).
   - **`el.semantics` (~lines 377–387):**
     - Line 382: replace `failed.get()` with a non-panicking read, falling back to `None` (plain `Semantics::new(Role::Image).label(...)`) if disposed.
   - **Layout / sizing closure (~lines 350–374):**
     - Audit any `shown` / `failed` signal reads in the sizing/layout closure above `el.semantics` and make them non-panicking as well.

3. **Audit sibling media widgets (optional quick check):**
   - Check other widgets in `crates/remedy-ui-media` (`paint` and `semantics` closures) for direct `.get()` / `.with()` calls on locally owned signals that could be hit after scope disposal, and apply the same non-panicking guard if found.

4. **Tests:**
   - Add a unit test in `crates/remedy-ui-media/src/media_image/mod.rs` (or an integration test) that creates a `media_image` inside a reactive scope, disposes that scope while keeping the returned `Element`, and then invokes paint and semantics on it — asserting it draws nothing / returns safe semantics without panicking.
   - Run `cargo test -p remedy-ui-media`, `cargo clippy --workspace --all-targets --all-features -D warnings` (host + `wasm32-unknown-unknown`), `cargo fmt --all --check`, and `cargo xtask check`.
   - Remove this plan file (or move any lasting notes to `CHANGELOG.md`) before marking the PR ready to merge.