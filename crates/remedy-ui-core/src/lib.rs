//! Base types shared by every RemedyUI crate.
//!
//! Freestanding targets (`target_os = "none"`) can use [`Arena`] and [`Id`] with an allocator.
//! Enable `embedded-a11y` for control semantics, focus and incremental AccessKit updates.
//! Enable `embedded-reactive` for reactive state in an application with its own thread-local storage.

#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(
    not(target_os = "none"),
    doc = r#"
This crate is layer L0 of the engine (see `docs/design/00-principles-and-modularity.md`):
it holds plain data and small algorithms, plus the two platform services everything else
builds on, so the engine runs the same natively and in a browser page.

- [`geometry`]: points, vectors, sizes, rectangles, insets and corner radii in logical pixels.
- [`units`]: the scale from logical to device pixels, and snapping edges to the device grid.
- [`scrollbar`]: how scroll containers show their scroll bars.
- [`color`]: colors in sRGB, with conversion to linear light and mixing in Oklab.
- [`arena`]: generational ids and an arena that grows with use and never hands out a stale id.
- [`token`]: unguessable tokens for local connections, compared in constant time.
- [`time`]: monotonic and wall clocks that work on every platform, browsers included.
- [`exec`]: work away from the UI thread: threads natively, cooperative time slices in a
  browser page without threads.
- [`trace`]: the phase spans every part of the engine emits (through `tracing`), the clock
  trace timestamps share across threads, GPU work slices, and gauges of what the engine holds.
- [`edition`]: editions, the switch that changes of default behavior hang off.

On top of those, the parts of the engine that need neither a platform nor a renderer:

- [`reactive`]: signals, memos, effects, stores, resources and persisted state.
- [`tree`]: the element tree: dirty flags, events, hit testing, focus and error boundaries.
- [`layout`]: flex, grid and block layout, and virtual lists.
- [`style`]: themes, tokens, states and style resolution.
- [`input`]: the event model, gestures, scroll physics, commands and gamepads.
- [`motion`]: easing, tweens, springs and the frame clock.
- [`a11y`]: semantics and the accessibility tree.
- [`host`]: what a platform provides, as every bridge implements it.
- [`testing`]: a headless harness over the tree and a fake clock.
"#
)]

extern crate alloc;

pub mod arena;
pub use arena::{Arena, Id};

#[cfg(not(target_os = "none"))]
pub mod color;
#[cfg(not(target_os = "none"))]
pub mod color_matrix;
#[cfg(not(target_os = "none"))]
pub mod edition;
#[cfg(not(target_os = "none"))]
pub mod exec;
#[cfg(any(not(target_os = "none"), feature = "embedded-tree", feature = "embedded-a11y"))]
pub mod geometry;
#[cfg(any(not(target_os = "none"), feature = "embedded-tree", feature = "embedded-a11y"))]
pub mod projective;
#[cfg(not(target_os = "none"))]
pub mod scrollbar;
#[cfg(not(target_os = "none"))]
pub mod suggest;
#[cfg(not(target_os = "none"))]
pub mod text;
#[cfg(not(target_os = "none"))]
pub mod time;
#[cfg(not(target_os = "none"))]
pub mod token;
#[cfg(not(target_os = "none"))]
pub mod trace;
#[cfg(not(target_os = "none"))]
pub mod units;

#[cfg(not(target_os = "none"))]
pub use color::Color;
#[cfg(not(target_os = "none"))]
pub use color_matrix::ColorMatrix;
#[cfg(not(target_os = "none"))]
pub use edition::{Edition, ParseEditionError};
#[cfg(any(not(target_os = "none"), feature = "embedded-tree", feature = "embedded-a11y"))]
pub use geometry::{CornerRadii, Insets, Point, Rect, Size, Vec2};
#[cfg(any(not(target_os = "none"), feature = "embedded-tree", feature = "embedded-a11y"))]
pub use projective::Projective;
#[cfg(not(target_os = "none"))]
pub use scrollbar::{ScrollbarColor, ScrollbarVisibility, ScrollbarWidth};
#[cfg(not(target_os = "none"))]
pub use text::{LineHeight, TextAlign, TextTransform};
#[cfg(not(target_os = "none"))]
pub use units::Scale;

#[cfg(any(not(target_os = "none"), feature = "embedded-a11y"))]
pub mod a11y;
#[cfg(not(target_os = "none"))]
pub mod host;
#[cfg(not(target_os = "none"))]
pub mod input;
#[cfg(not(target_os = "none"))]
pub mod layout;
#[cfg(not(target_os = "none"))]
pub mod motion;
#[cfg(any(not(target_os = "none"), feature = "embedded-reactive"))]
pub mod reactive;
#[cfg(not(target_os = "none"))]
pub mod style;
#[cfg(not(target_os = "none"))]
pub mod testing;
#[cfg(any(not(target_os = "none"), feature = "embedded-tree"))]
pub mod tree;
