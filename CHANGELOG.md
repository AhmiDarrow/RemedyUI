# Changelog

All notable changes to RemedyUI are in this file. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and RemedyUI follows
[Semantic Versioning](https://semver.org/) from 1.0 ([docs/STABILITY.md](docs/STABILITY.md)).
Before 1.0, minor versions may break; each break is listed under "Changed" or "Removed"
with what to do, and `cargo remedy migrate` applies the mechanical ones.

## [Unreleased]

## [3.1.0] - 2026-12-13

### Added

- `SliderRange::at_track_x` and `SliderStyle::thumb_radius`, for hosts that draw a slider
  themselves: a pointer position maps to the value whose thumb is painted under it, as the
  retained `slider` now does.

### Changed

- Choosing a day in a `date_picker`'s calendar, with a press or with Enter or Space, closes
  it and gives focus back to the field. A press outside it or Escape still closes it without
  a change. The field tells assistive technology that it opens a dialog, and whether that
  dialog is open (it always said closed before).
- A `color_picker`'s hex field writes the color out again on Enter and when focus leaves it:
  `#369` reads `#336699`, and text that is not a color goes back to the color it still is
  instead of staying marked invalid.

### Fixed

- A `slider`'s value under the pointer is the one its thumb is painted at: a press on the
  thumb no longer makes it jump, and the ends are reached with the pointer on the thumb
  rather than past the end of the track.
- A `stepper` takes Increment and Decrement from assistive technology, as its buttons do.
- A stepped `slider` is read to assistive technology with the digits its step has ("0.3",
  not "0.30000000000000004"), and a `stepper` shows "0", not "-0", for a value a rounding
  error below zero.
- Previews (`cargo remedy preview`, and the `remedy-mcp` preview tools) build again after an
  app moves to a RemedyUI release whose dependency pins changed. A preview's build keeps a
  lock file of its own, and it kept the first one it was given, so the build stopped with
  "failed to select a version"; it now follows the app's lock file.
- `serde` is 1.0.230 (was 1.0.229, which has been yanked from crates.io).

## [3.0.1] - 2026-12-07

### Fixed

- An HLS stream whose sound stops before its pictures (a silent tail longer than the
  look-ahead, or a gap in the sound track) no longer stops a page's Media Source player
  for good a little before the end: the stretch is filled with silent AAC frames, so the
  stream plays out, ends, and what is next plays.
- A page's Media Source player reaches the end of an HLS stream it has played for longer than
  it keeps behind the playhead: dropping what had played reopened the media source after its
  end was told, so the element waited at the last picture and never ended.
- `serde_json` is 1.0.157 (was 1.0.154), which fixes RUSTSEC-2026-0649 and RUSTSEC-2026-0650
  (`RawValue` read from a `Map` skipped validation; a crafted value could overflow the stack).

## [3.0.0] - 2026-12-06

A major release for one engine-level change: the compositor's `CompositeOp` gained a variant,
which `cargo xtask semver` counts as breaking against 2.0.2. Apps built on RemedyUI need no
change. Compositor backends outside RemedyUI that match `compositor::CompositeOp` exhaustively
add `CompositeOp::Texture`. `CompositeTarget::fill_texture` has a default, so other backends
build unchanged. Nothing was removed or renamed, so no `cargo remedy migrate` step is needed.

### Added

- Backdrops: an animated effect behind a whole window's UI, cheap enough to leave on.
  `media_effects::backdrop(ui, instance, quality)` (`remedy_ui::effects::backdrop`) gives an
  element that fills its parent without taking room from the layout; made the first child of
  the root, everything after it draws on top and clicks pass through it. It renders at the
  effect's own resolution and
  rate on its own compositor layer, so an effect frame never repaints the UI above it, and a
  present pass scales it up (cubic), blends between effect frames and dithers away banding.
  - `BackdropQuality` Auto, High, Low and Off (`label`, `parse`, `ALL` for a settings page).
    Auto picks by GPU: High on a discrete GPU, a lighter tier on an integrated one, Low when
    saving power, and the still frame on a software adapter or the CPU renderer. Low draws
    the effect's Low variant, which sums fewer noise octaves.
  - A backdrop holds its frame while its window is unfocused, minimized or covered, and slows
    to 10 fps after a minute without input and 5 fps after five, without changing the
    app-wide ambient policy.
  - Custom effects get a Low variant too: `media_effects::backdrop_from_source` and
    `backdrop_with_low` compile an app's own `.rfx`.
  - Themes can carry one: `Theme.backdrop` and a `backdrop` token in the theme tokens JSON
    (cleared by high contrast); `media_effects::choose(theme, user)` lets the user's setting
    win.
  - Five new built-in effects (43 in all): `ocean`, `star_drift`, `rain_glass`, `lava` and
    `forest_glow`. The guide is `docs/effects/backdrops.md`.
- `EffectView::set_resolution`, `set_max_fps`, `set_still` and `set_light`; `PaintCx` tells
  painters `motion_off()`, `power_saving()`, `input_idle()` and `window_focused`.
- The compositor draws a layer that is exactly one GPU texture straight into the frame, with
  no tiles (`CompositeOp::Texture`, `CompositeTarget::fill_texture`).

### Changed

- An effect whose motion is paused (a background or hidden window, power saving) keeps its
  latest moving frame instead of jumping to the still frame. Motion turned off on purpose
  (the Still policy, reduced motion, `set_still`) still shows the still frame.
- CI runs the Linux and Windows check on every pull request into `main` and every push to it.

### Fixed

- A select that outlived the scope owning its open flag (a bind that re-ran and left the
  button in the tree) no longer panics when pressed, and its menu opens.
- `cargo doc --workspace` no longer warns about dead code on some feature subsets.

## [2.0.2] - 2026-12-06

### Fixed

- Fading an element (`opacity` below 1) now fades everything inside it, including children
  that are layers of their own: elements turned in 3D, isolated or scrolling. Before, those
  children stayed fully opaque while the rest of the element faded.

## [2.0.1] - 2026-12-05

### Changed

- The reference scenes (`cargo xtask bench`) report p99 and the worst sample next to the
  median and p95, and `docs/benchmarks` says what each number measures (the renderer, what
  "first frame" covers, warm start-up) and how to run them again.

### Fixed

- A flip card (a `preserve_3d` element) inside another element turned in 3D drew as a broken
  T-shape when an earlier frame had drawn something else where it now draws: the changed
  area of a turned element nested in another was taken in the wrong pixels.
- An element turned in 3D whose content changed while it turned (a knob or fader moving on a
  turning panel) could show parts of earlier frames: as the turn changed how sharply it is
  drawn, tiles of its old content stood in for the new. Only tiles of the current content
  stand in now.

## [2.0.0] - 2026-12-05

A major release: elements in 3D needed changes to engine-level and markup types that
`cargo xtask semver` counts as breaking against 1.7.0, and cards lose their built-in padding.
What an app may need to do:

- Cards (`w::card`, `ui.el("card")`, `.rui` `card { }`) have no default padding: add
  `.padding(Space::S4)` (`Insets::all(16.0)`; `padding: s4` in markup) to keep the old look.
- Hand-written `remedy_ui_markup::rt::Common` literals add `..Default::default()` (generated
  markup code already does).
- Compositor backends outside RemedyUI that match `compositor::CompositeOp` exhaustively add
  `PushProjection` and `PopProjection`, and `compositor::Layer` literals add
  `projection: None`.
- Hosts of scripted widgets that match `script::Node` exhaustively add `Node::Turned`
  (scripted widgets are experimental).

Nothing was removed or renamed, so no `cargo remedy migrate` step is needed.

### Added

- "Did you mean" on every name a person types: `.rui` markup (element, argument, word
  value, `$signal`, `!command`), script descriptions (element kind, text style), Lua
  easings and CSS gradients (gradient name, direction, radial shape or extent, color
  keyword, color function) now end their error with the known name a typo is one or two
  edits from (`no element is called `colum`; did you mean `column`?`): 13 error sites that
  only listed or named nothing before. The matcher, already behind effect errors, is public
  as `remedy_ui_core::suggest` (`closest`, `did_you_mean`, `with_suggestion`,
  `edit_distance`) and ignores letter case.
- CSS `repeating-linear-gradient`, `repeating-radial-gradient` and `repeating-conic-gradient`
  (`Gradient::Repeating`, `Gradient::repeating()`): the first-to-last stop run is laid end to
  end over the box (a radial one out to the farthest corner); a period too fine to draw
  (over 4,096 stops, or empty) fills with its average color. Gradient stops placed in
  lengths (`#000 20px`, `3rem`) along the gradient line or a radial's horizontal radius
  (`Gradient::PixelStops`, `Gradient::stop_px()`). `Gradient::stops_in(theme, size)` gives
  the stops for a box, as drawing uses; `stops(theme)` measures in a 100 px box. Both new
  variants wrap a gradient, so `GradientStop` is unchanged. Before, both forms were parse
  errors; now 20 px stripes draw 0/255 exactly, CPU and GPU within 0.
- CSS gradients run toward a corner: `linear-gradient(to top right, ...)` and the other
  corners (`style::Gradient::LinearToCorner`, `style::Corner`), at the angle that depends on
  the box's shape as browsers draw it (the other two corners lie on the middle color). Before,
  a theme or stylesheet using one failed to parse.
- Fuzzing: `fuzz/` holds coverage-guided cargo-fuzz targets for what RemedyUI reads from
  outside (`.rui` markup, HTML paste, image decoding, CSS gradients, script widget output,
  shared boards and themes), with committed seeds, and `cargo xtask fuzz` runs them. Two
  minutes each on Linux (41 million inputs in all) found no crash, hang or runaway memory.
  Further targets cover the text editor (any sequence of edits, moves, selections, undo and
  redo keeps the selection inside the text and undoing all of it restores the start), font
  files (read, laid out, every glyph rasterized), display lists drawn by the CPU renderer,
  layout trees of any shape and style, and the media readers: Matroska and WebM subtitles,
  HLS playlists, MPEG-TS segments, MP4 files and subtitle files. The media readers are reached
  through `remedy-ui-media-playback`'s `fuzzing` feature (a hidden module, not public API);
  the test fixtures of each format are their seeds, read in place.
- Markup: every `.rui` element takes `preserve3d: true` (`El::preserve_3d`), so a screen can
  build a cube or a ring of cards in one 3D space, interpreted or compiled.
  `remedy_ui_markup::rt::Common` gains `preserve3d` (generated code fills the rest with
  `Default`; hand-written `Common` literals add `preserve3d: false` or `..Default::default()`).

- Shared 3D space helpers in `view::space3d`: `cube` builds a cube from six faces,
  `cube_face` gives one face's turn (`CubeFace`, non-exhaustive) and `prism_side` places side
  `i` of an `n`-sided ring; `El::preserves_3d` reads the flag. Scripted widgets: a turned
  element's `preserve3d = true` key is `El::preserve_3d` (`script::Turn` gains `preserve3d`;
  the struct is non-exhaustive). Checked in Firefox and Chrome on the CPU and WebGL2.
- Reference-scene benchmarks: `cargo xtask bench` times start-up, first frame, an idle
  frame, scrolling a 100,000-row list and three 3D scenes in a release build and fails when a
  scene is more than 25% slower than the baseline saved in `docs/benchmarks/` for the machine
  kind (`--save` writes it).
- Shared 3D space: `El::preserve_3d` (CSS `transform-style: preserve-3d`) lets a turned
  element's turned children turn on top of it in 3D, seen through its camera and drawn
  farthest first, so six faces make a cube and a child can stand out of its parent's plane or
  behind it. Each plane keeps its cached picture; hit testing follows the composed turns; the
  CPU and GPU renderers agree. Opacity below 1, glass, filters and scrolling flatten it, as on
  the web.
- Frosted glass inside a turned (3D) element: it frosts what the element drew under it (the
  turned element is its backdrop root), is warped and cached with the element's picture, and
  matches on the GPU and CPU renderers. Before, it was skipped.
- Scripted widgets: a turned element's `motion` key (`"quick"`, `"standard"`, `"emphasized"`
  or `"none"`, `script::TurnMotion`) eases a turn that changes between renders to its new
  value on the host, with no script running between frames. `script::Turn` gains `motion`
  (the struct is non-exhaustive).
- Elements in 3D ([docs/design/17-3d.md](docs/design/17-3d.md)): `El::transform_3d` turns any
  element in space and shows it in perspective (`paint::Transform3d`: `rotate_x`/`y`/`z` in
  degrees, scale, translation, depth, transform and perspective origins, `Perspective::Distance`,
  `Relative`, `FieldOfView`, `None` or `Auto`, a raw `Matrix3d`, `Backface::Hidden`), composed
  with 2D transforms. `El::shared_perspective` gives children one camera. Animatable with
  `Target::Transform3d`, `RotateX`, `RotateY`, `RotateZ` and `Depth`. Presets: `El::flip_to`,
  `El::tilt_on_hover`, and `view::space3d::{flip_front, flip_back, page_turn, carousel, overview}`.
  The element is painted once and warped by the compositor (perspective-correct, mip-mapped,
  anisotropic, clipped at w ≤ 0) on the GPU and the CPU renderer alike, which agree to within
  1/255; turning it paints nothing. Hit testing uses the exact inverse projection, hidden back
  faces and edge-on planes catch nothing, pointer events arrive in the element's flat space
  (`El::local_point`), and accessibility reports the projected box.
- Markup: every element takes `rotate_x`, `rotate_y`, `rotate_z`, `depth`, `perspective`,
  `backface`, `tilt` and `flipped`.
- `remedy_ui_core::Projective` (3×3 homogeneous maps, with inverse and `map_rect` clipped at
  the near plane) and `tree::Tree::{set_unproject, unproject, unproject_point, project_rect}`.
- Example `gallery_3d`: a card flip, tilt on hover and an overview switcher.
- The RemedyOS shell port draws soft shadows (`Shadow`, primitive kind 9) for popups and panels.

### Changed

- Cards (`w::card` / `ui.el("card")`, including `.rui` `card { }`) no longer have a built-in
  16 px padding (`spacing.unit * 4`, Space::S4). The 1 px border, background and large radius
  stay, so a sized card's content is inset only by that stroke. To keep the old look, add
  `.padding(Insets::all(16.0))` or `.padding(Space::S4)` (in markup, `padding: s4`).

- In a shared 3D space, planes at the same depth (to 1/64 px) are drawn in tree order, the
  parent first: a child turned back flat over its parent is drawn over it, as on the web.
  Before, float noise in the composed turns could put it behind.

- Start-up: windows with system fonts share one listing of them and the fallbacks every
  text asks for, resolved once per UI thread (fontconfig, DirectWrite, Core Text). Before, each
  window's font collection matched its fallbacks again. Reference scenes on Linux: a process
  to its first frame 864 → 92 ms, a settings page's first frame in a running app 843 → 21 ms,
  scrolling a 100,000-row list p95 34 → 3.5 ms. A face one window adds still stays its own.
- Scripted widgets: element protocol 3 (`script::PROTOCOL`) adds `Node::Turned` and
  `script::Turn`, so any element a script describes may carry the 3D keys above. Hosts that
  match `Node` exhaustively add an arm (scripted widgets are experimental, docs/STABILITY.md).
- Engine surface: `compositor::CompositeOp` gains `PushProjection` and `PopProjection`,
  `compositor::Layer` a `projection` field (`compositor::Projection`), and
  `render_cpu::CompositeTarget` a `projection_group` method (with a default) taking a
  `ProjectionGroup`. Compositor backends outside RemedyUI that match `CompositeOp`
  exhaustively add the two arms, and `Layer` literals add `projection: None`.

### Fixed

- A font's autohinter styles are worked out once for the face, not again for every size
  hinted, and a face whose hinting fails or takes more than 500 ms of processor time to set up
  (or to hint one glyph) is drawn unhinted from then on; a glyph whose own hinting fails is
  drawn unhinted rather than left blank. Before, a hostile font (a few bytes off Inter,
  found by the `font_file` fuzz target) took about a second per size in a release build,
  twenty sizes 146 s in a debug build; now they take milliseconds after the first. Zooming
  text in any autohinted font (the bundled faces among them) no longer repeats that setup.
- A text field's caret is drawn on the device-pixel grid: its edges on whole device pixels
  of the field's snapped box and its width whole device pixels (at least one). Before, at
  125%, 150%, 175% and 200% it was blurred over one or two device pixels; now none.
- Layout holds every length to what browsers allow (2^25 px either way; a missing number is
  0, a flex share is not negative, an aspect ratio that is not a positive number is none) and
  every box it reports is a number. Before, lengths near f32's limit (a runaway animation, a
  huge number in a file) added up to infinity, and the boxes after them came out not a number.
  Found by the new layout fuzz target.
- A grid item's line and span are held to 1,000, as browsers hold them. Before, an item at
  line 16,092 made sixteen thousand implicit tracks and took 21 s to lay out. Found by the
  layout fuzz target.
- A blur under a zoom of more than 4× is held to four times
  `PaintLimits::filter_std_dev` in device pixels. Before, its bound was in its own units at
  any zoom, so under a zoom of thousands a 48 × 48 frame's blur buffer grew to the 65,535-pixel
  limit (2.5 GB) or the frame failed to draw. Found by the new display-list fuzz target.
- The keyboard focus ring and the drop-target outline are drawn on the device-pixel grid, as
  the box's own border is: around its snapped box, with the gap and the line whole device
  pixels. Before, an element at a fractional position (or any position at 125%, 150%, 175%)
  had a ring blurred over two device pixels on each edge; now none, at 100% to 225%.
- Gradient stops past the ends (`#000 -100%, #fff 200%`) draw as browsers draw them: cut
  where the box ends, with the color the line has there (a linear gradient shows grey 85 to
  170 here, on the CPU and GPU alike), and a radial gradient's stops past its shape grow it to
  reach them. Before, they were moved to 0 and 1, which drew black to white.
- A board layout from a peer is checked for overlapping areas in near-linear time. Before,
  every pair was compared: 192,000 one-cell areas took 169 s to check (a debug build); now
  the whole check takes under 0.3 s.
- Windows: GPU video decoding is offered only where a Direct3D 11 video device can really be
  made on the renderer's adapter. Before, a renderer on WARP (or any adapter without video
  support) announced it, and players fell back to the CPU after a failed start.
- Windows: the media isolation helper works when the app runs elevated. Its restricted token's
  default DACL now grants the user and the AppContainer, so the helper can open its own token
  (on an elevated admin it granted only Administrators, deny-only in that token, and SYSTEM).
- The updater's signature test looks for a signed program on the machine (Git, then Edge) and
  uses the test binary itself as the unsigned one, so it runs on CI's Windows runners.
- Web: an app started in a page after one that drew with WebGL2 quit draws on the GPU again.
  The first app's device, kept for the page, could draw only on its own (now gone) canvas,
  so every later app stayed on the CPU renderer with no graphics problem reported.

## [1.7.0] - 2026-12-04

### Added

- `media_image::set_max_pixels` sets the largest image or SVG size decoded (default
  `DEFAULT_MAX_PIXELS`, 128 megapixels); `media_image::max_pixels` reads it.
- `view::MAX_FAILURES`: how many caught failures a window keeps.
- Updates are protected against downgrades. `cargo remedy package` signs each download for its
  version, and Windows installers say which version they are. The updater refuses a release
  older than the running version, and one that was not signed as the version the feed claims,
  so an old, genuine release can no longer be served as a new one. Installed apps from before
  this version still accept the new signatures.

### Changed

- An image whose header declares more pixels than `media_image::max_pixels`, or an SVG drawn
  larger than it, is `DecodeError::TooLarge` before anything is allocated, so a small hostile
  file can no longer ask for gigabytes.
- A window keeps its latest `MAX_FAILURES` caught failures, so a handler or painter that fails
  on every event no longer grows the list without end.
- Updates with checksum trust read the checksum file of a GitHub release only: a JSON feed
  with `Trust::Checksums` is refused, since the feed would carry both the address and the hash.
- The updater needs the version in what the publisher signed: `version:1.2.0` in the minisign
  trusted comment, or the version in the signed file name (`notes_1.2.0_x64-setup.exe`, as
  `cargo remedy package` and Tauri name theirs). Releases signed by hand under a name without a
  version need `-t "version:1.2.0"`, and an installer trusted by its Authenticode publisher
  needs its product version set.
- With `AppConfig::vsync(false)`, animations still draw at most once per display refresh.
- `Ui::set_occluded(true)` tells elements watching their visibility at once, not in the next
  frame: an app put away on a phone may draw none.
- On Android, an app put away whose only foreground work is `DataSync` looks for work once a
  second instead of ten times.

### Fixed

- On Android, Enter, Tab and Space typed on a touch keyboard are those keys, and Enter ends
  the word being composed first. The keyboard starts afresh when the app empties the field.
- Menus, popovers and tooltips open at their anchor and clear of the system bars on phones.
- A timeline's items keep what they made (an image's state) for as long as they show, so they
  no longer panic with "the signal was disposed".
- HLS playlists are refused when they list more than 500,000 segments, a URL over 8 KiB, or
  segment URLs taking more than 64 MiB together, so a remote playlist cannot exhaust memory.
- Compressed SVG (`.svgz`) inflates to at most 32 MiB.
- Media handed to the platform player through a temporary file is written to a new file with
  an unguessable name, readable only by the user, never through a file or link already there.
- The developer tools' workspace check refuses a path through a link whose target is missing,
  which could otherwise write outside the workspace.
- `ReplaceExecutable` updates write the new program beside the old one first and swap them
  by renaming, so an interrupted update never leaves a truncated executable.
- A window larger than the GPU's largest texture falls back to the CPU renderer instead of
  aborting.
- On Windows, an idle app that quits from a timer closes at once instead of staying open until
  the next input or window message.
- Plain text fields no longer keep a record of every edit for as long as they live.
- A `SignalVec` reader that falls far behind catches up with one `Replace`, and the vector no
  longer keeps every change for it in the meantime.
- Inserting new children one at a time (filling a long list) no longer rebuilds the parent's
  whole layout list for each one, and each frame no longer sorts the whole tree to order
  repaint and accessibility work it does not need in order.
- Where there is no `XDG_RUNTIME_DIR`, the single-instance socket lives in a directory only
  the user can open, so another account on the machine cannot pose as the running instance
  and read a launch's arguments. A launch's message is capped at 4 MiB.

## [1.6.1] - 2026-12-03

### Changed

- CPU rendering uses less work to draw rounded shadows. Vello CPU source-over rendering
  skips strip rows that have nothing to draw.

### Fixed

- CPU rendering handles partial depth buckets on very wide surfaces and rejects dimensions
  outside its tile-aligned viewport.
- A window's CPU compositor redraws when its background changes, even on an otherwise idle frame.
- The CPU renderer releases image and video eviction notifications after each draw.
- CPU rendering returns a size error when a padded filter exceeds the viewport limit.
- The renderer skips malformed images with oversized dimensions and uses each transform axis
  to choose mipmaps for nonuniformly scaled images.
- Box shadows respect individual corner radii and disappear when negative spread collapses them.
- Vello CPU applies inline filters to blurred rounded rectangles.

## [1.6.0] - 2026-12-03

### Added

- `TextRendering::smooth`: letters are fitted to the pixel grid vertically only and placed to a
  quarter pixel across, so spacing and strokes are even, and light text is drawn a little
  heavier so it does not look thin on dark. Opt-in per window; the default is unchanged.
- `Ui::set_hover_fade`: backgrounds fade over the theme's quick time when the pointer comes, goes
  or lets go. A press still shows at once. Opt-in per window. Disabling fades or enabling
  reduced motion finishes any active hover transition immediately.

### Fixed

- Lists (`for_each`, `for_each_with`, `list`, `virtual_list`) no longer panic when their items signal is disposed while the list still stands: the rows stay as they were. `ListItems::get` returns an empty vector for disposed items instead of panicking.
- A list's binding now records the app's call site (`#[track_caller]`), so a contained binding panic names the list that failed instead of `lists.rs`.

## [1.5.1] - 2026-12-02

### Changed

- Packaged web apps show an accessible startup status and offer a reload button if
  initialization fails. Offline caches are scoped to each app, deployment path and
  build, and open pages can finish using their current worker before an update takes over.
- Full-width CPU damage renders directly into the retained frame. The browser copies
  contiguous pixel spans, and agent snapshots and plain local HLS paths allocate less.

### Fixed

- Web pages draw a window whole again when the browser drops what its canvas showed. Moving
  the browser window (to another monitor, or a tab dragged into another window), resizing it or
  changing its pixel ratio, focusing it, restoring the page from the back-forward cache and a
  canvas losing or regaining its context now present everything, once the change has settled.
  Before, only a tab becoming visible did, and the page stayed grey until something in it
  changed.

- Image callbacks tolerate disposed reactive signals. Cancelled image jobs and queued
  reactive callbacks do less work while the queue is being drained.
- Browser accessibility events target live controls. Mirrored controls stay
  keyboard-focusable, and links that open new tabs isolate the opener.
- Agent actions and commands recheck the grant and approved target at confirmation.
- Web packaging validates asset paths and detects collisions with generated worker
  files, including wasm-bindgen snippets. Byte-range requests bypass the offline cache.
- Retained-frame allocation failures return a render error. Updated the yanked
  pin-project-lite dependency, and added portable HLS coverage for MP3 audio.

## [1.5.0] - 2026-11-30

### Added

- Freestanding apps can embed RemedyUI's reactive runtime and retained element tree in
  application-owned threads. RemedyOS examples exercise scoped signals, keyboard focus and pointer input.
- Freestanding rendering supports CPU rasterization, pitched framebuffer output, outline text and
  shared sliders. The RemedyOS shell port adds a C interface for vector layers, editable text,
  host-supplied fonts and tiles of larger panels.
- Freestanding controls can expose a reading-order accessibility tree and incremental AccessKit
  updates, with protected text redacted.
- Media players can configure subtitle font families and size.

### Fixed

- Browser playback places a replacement video as soon as it has dimensions, including when
  playback switches sources in Firefox. It reuses the video element's identity across frames.

## [1.4.0] - 2026-11-29

### Added

- Opt-in portable HLS playback for native applications and web apps. The software decoder
  handles H.264 with AAC or MP3. The browser worker supports playback in Firefox over plain
  HTTP. Applications supply the matching decoder binaries.
- `cargo remedy package --target web --portable-codecs <dir>` includes the decoder worker
  and WebAssembly assets. Use `--features <list>` to enable app Cargo features during packaging.

### Fixed

- Exported web ZIPs and their service-worker caches include the JavaScript modules generated
  by wasm-bindgen.
- A queued resize callback is skipped when another callback detaches its element.

## [1.3.1] - 2026-11-29

### Changed

- Browser CPU rendering reuses pixel buffers and converts premultiplied alpha faster while
  preserving the same output pixels. CPU compositing also skips repeated processing of
  dirty regions in scenes without backdrop filters.

### Fixed

- Browser work queued before an app exits is discarded. A stale callback can no longer
  throw after the app closes or disrupt a restart.
- Isolated media decoding accounts for helper launch latency separately from processing
  time. Slow launches get more wall-clock time without increasing the decoder's CPU budget.

## [1.3.0] - 2026-11-29

### Added

- **Rendering statistics.** The performance overlay and `Ui::last_rendering_stats` report
  tiles rastered, reused, and left pending, plus the time spent rastering.
- **Optional WebGL rendering in a browser worker.** Package web apps with
  `cargo remedy package --target web --webgl-worker` to run WebGL compositing in a dedicated worker.
- **`[windows.replaces] tauri_updater = true`: an update from a Tauri app installs silently.** A Tauri updater runs the downloaded setup as `<setup> /P /R /UPDATE /ARGS ...` and quits; Inno Setup knows none of those switches, so the person saw the wizard. With this set, setup started that way starts itself again with `/VERYSILENT` and the first copy ends without a word; with `relaunch_after_update` the new app then starts. Any other launch is unchanged.

### Changed

- **Smoother scrolling and zoom.** Tile planning reuses cached work as content moves.
  Tables mount visible rows first after large jumps. Document previews stay visible while
  sharp tiles arrive and upload over several frames.
- **Less work on the browser's main thread.** CPU canvas drawing reuses upload buffers,
  and accessibility geometry updates touch fewer DOM nodes.
- **CPU raster worker pool.** The vendored CPU renderer uses standard-library workers
  for native parallel drawing.

### Fixed

- **Browser input and rendering.** The first pointer press brings keyboard focus into the app.
  Focus survives accessibility mirror updates and character shortcuts work when the browser
  returns focus to the page. Closed windows cancel their pending frames.
- **Browser GPU startup.** The CPU canvas keeps drawing while the GPU initializes.
  Startup failures are reported so the app can keep presenting on the CPU.
- **Faster Firefox rendering startup.** Browser surfaces with the same pixel format as the
  compositor reuse its GPU renderer and pipelines.
- **Tile bounds and transparent video.** Invalid tile coordinates are bounded and transparent
  holes in opaque GPU windows stay transparent.
- **Media playback on macOS.** HTTP and file reads for HLS respect the configured byte limit.
- **Markdown layout.** Tight lists keep their configured line height.
- **`[windows.replaces]` can remove a shortcut from a Start menu folder.** An earlier installer that used one (Tauri's NSIS `startMenuFolder`) left a broken shortcut behind. Name the folder as `start_menu_folder`: setup removes the app's shortcut in it, and the folder only if that leaves it empty.
- **A slow frame never turns the graphics card off.** 1.2.0 still counted a second slow present in a run as a hang, and apps that load a long first view (a chat with its history) hit that seconds after start, then drew on the software adapter. A present that returns is now always a slow frame: its record is withdrawn, the device stays, and the frame is written to `render_gpu::health::SLOW_FILE` (`gpu-slow.txt` in the health folder) with how long it took. Only a present that never returns is recorded as a hang.
- **Windows never draw on a software adapter.** WARP or llvmpipe run the GPU code path on every core (nine busy cores for an idle window on Windows); app windows now skip that rung and fall back to the CPU renderer, which redraws only what changed. `LadderOptions::default` keeps the software rung for code that wants a device anyway.

## [1.2.0] - 2026-11-28

### Added

- `App::graphics_problem`: why windows are not drawn on the GPU when they are not (the device error, and the backends this machine's record passes over, with why), also logged as a warning. A silent fall back to the CPU left people with a slow window and nothing to say why.
- `render_gpu::health::unusable`: the backends the ladder passes over here, each with its reason.
- `render_cpu::threads` and `render_cpu::set_threads`: how many worker threads CPU drawing uses.

### Changed

- **The CPU renderer draws on every core but one** (at most 8; `render_cpu::set_threads` chooses), single-threaded in a browser page. A full frame at 2560x1440 took about 90 ms on one core. Frames with filter layers (blur, shadow, glass) draw on the calling thread, as vello's threaded drawing has no filters.

### Fixed

- **A slow frame no longer turns the graphics card off for a day.** The watchdog times the whole present, raster and pipeline builds included, so one long frame on a working card recorded it as hung. A present that returns is a slow frame: the first in a run withdraws the record and keeps the device; a second still counts as a hang, and a present that never returns is still recorded at once.
- **A device's first present is given ten times the hang limit** (`render_gpu::health::FIRST_PRESENT_FACTOR`): it builds the pipelines and shaders, which on a fresh install or a new driver takes seconds.
- **Swiping an Android app away from recents ends it, and its foreground work with it.** The activity's destroy waited for the app's event loop, which does not end for a destroy the app did not ask for, so with foreground work running (a call holding the microphone) the process lived on with its threads and the microphone open. The activity now ends the process unless the app itself asked it to finish, and the foreground service ends its work and the process in `onTaskRemoved`.

## [1.1.2] - 2026-11-26

### Fixed

- **One slow frame no longer keeps an app off the graphics card for good.** A present that ran past `PRESENT_HANG` was recorded as a hang with no end, so every later start drew on the software adapter (on Windows, WARP on every core: fifteen cores busy for a window the graphics card draws with a tenth of one). A recorded hang now carries its time and is passed over for `render_gpu::health::HUNG_RETRY` (a day); after that, and for a hang recorded by an earlier version, the backend is tested and tried again. Time the watchdog's own thread did not run (the computer slept, or every core was busy) is no longer counted against the present.
- **The media playback crate builds for macOS again.** Its macOS reader had fallen behind the shared HLS reader, so `remedy-ui-media-playback` 1.1.1 did not compile there.
- **A QR code never draws wider than its place.** In a panel narrower than the code's own size it ran past the edge and lost a corner marker, so it could not be scanned. It now shrinks to fit and stays square.

## [1.1.1] - 2026-11-26

### Added

- `TestApp::at_scale`: a test app on a headless display of a given scale, for pictures of an app at 125% to 200% without changing a display.
- **Automatic tooltips.** `widgets::auto_tooltips(ui, text_for)` gives everything in a window that can be pressed, typed in or moved a tooltip when it has none of its own: its accessible description, else its name (`widgets::auto_tooltip_text`), or whatever `text_for` returns. An element with its own `tooltip` keeps it, and nothing doubles. Underneath, `Ui::set_hover_watch` hears the hovered chain change, `Ui::hovered` returns it, and `El::set_has_tooltip` and `ElementInfo::has_tooltip` mark an element that shows its own.

### Changed

- **A new window fits its screen.** On Windows, macOS and X11 a window asked for at a size larger than its screen (1080 × 760 at 150% on a 1080p display) is shrunk to the screen, less a strip for the taskbar, and moved onto it before it is shown.

## [1.0.0-rc.2] - 2026-11-26

### Security

- **wasmi 2.0.3.** The WebAssembly interpreter behind `script-wasm` moves from 2.0.2, which was withdrawn from crates.io, to 2.0.3, which fixes a memory-unsafe `v128.store8_lane` and `v128.store16_lane`.

### Removed

- **The Rhai script engine.** `remedy-ui-script-rhai`, the facade feature `script-rhai`, `remedy_ui::script_rhai`, `Language::RHAI`, `Package::rhai` and `Language::for_extension("rhai")` are gone. Rhai was a placeholder for RemedyLua. There is no feature flag that keeps it. WebAssembly (`script-wasm`, `Language::WASM`) is unchanged.

### Changed

- **The engine is 15 crates, down from 68.** Apps that depend on `remedy-ui` change nothing:
  its features and `remedy_ui::…` paths are the same. The crates behind it were merged, each
  old crate becoming a module behind a feature of the same name:
  `remedy-ui-core` (input, a11y, layout, motion, tree, style, host, reactive, testing),
  `remedy-ui-engine` (paint, view, compositor, render_cpu, render_gpu, effects,
  media_effects, script, script_lua, script_wasm), `remedy-ui-platform` (the `bridge_*`
  modules for Windows, macOS, Linux, Android, winit and headless, `services_desktop`,
  `services_net`, `services_i18n`, `services_webstorage`, `embed_webview`, `embed_gpu`),
  `remedy-ui-media` (media_image, media_anim, media_video, media_isolated) and
  `remedy-ui-widgets` (base, nav, forms, data, extra, stage, music, board, viz, themes,
  customize, rui, doc_rich, doc_code, doc_pages, devtools, automation, spell, update).
  `remedy-ui-macros`, `remedy-ui-text`, `remedy-ui-bridge-web`, `remedy-ui-widgets-term`,
  `remedy-ui-media-playback`, `remedy-ui-fonts`, `remedy-ui-fonts-cjk` and `remedy-ui-build`
  are as they were. An app that names an old crate directly runs `cargo remedy migrate`,
  which rewrites `remedy_ui_viz::bars` to `remedy_ui_widgets::viz::bars` and the like, and
  changes its `Cargo.toml` by hand to the new crate with the module's feature
  (`remedy-ui-widgets = { features = ["viz"] }`).

- **The tools are one crate.** `remedy-tools`, `remedy-templates` and `remedy-mcp` are parts
  of `cargo-remedy` (`cargo_remedy::devkit`, `templates` and `mcp`). `cargo install
  cargo-remedy` builds the command as before; the MCP server is still the `remedy-mcp`
  binary, built with `cargo install cargo-remedy --bin remedy-mcp --features mcp-full` (or
  `mcp` with the `mcp-*` tool groups wanted, without the default features).

- **Catalogs sit under their names.** A crate's translations are `i18n/<catalog>/<locale>.ftl`
  (`engine_strings!("viz")` reads `i18n/viz/`), so one crate can hold several.

- **Touch**: a finger dragged over a view that scrolls itself (a page view, a text area)
  now scrolls it, as the wheel does, and a second finger brings the first with it, so a
  pinch starts. A file dialog filter of `*` matches files without an extension on Linux
  and lifts the filter on macOS.

- **Page view keys are commands**: the scroll and zoom keys match their shortcuts exactly
  (Shift+ArrowDown no longer scrolls); rebind them with `PageView::rebind`. `TabEvent` has a
  `length` field and `FretMark` has `opacity` and `pulse`: build them with their
  constructors. `Release` has a `page` field. `remedy_ui_bridge_web::history` entries carry
  a fourth value, the entry's state.

- **Handwritten widgets are RemedyLua.** Enable `script-lua` (it is part of `full`, where `script-rhai` was). The module is `remedy_ui::script_lua` (`LuaEngine`, `LuaWidget`, `Grants`). `Language::LUA` and `Package::lua` are the package language; `Language::for_extension` accepts `lua` and `rlua` (the typed dialect, selected when the source's first non-empty line is `-- rlua`). `cargo remedy migrate` rewrites `remedy_ui::script_rhai` to `script_lua`, `Language::RHAI` to `LUA` and `Package::rhai` to `lua`. A path that names the old type, such as `remedy_ui::script_rhai::RhaiEngine`, has to be edited by hand to `remedy_ui::script_lua::LuaEngine`. `ScriptWidget` gains `advance`, `unmount` and `next_frame` (defaults: no clock). `Limits::expr_depth` is ignored by RemedyLua, whose parser does not recurse.

- **Colorblind palette names**: the `protan`, `deutan` and `tritan` palettes are labelled **Protan**, **Deutan** and **Tritan** (ids unchanged, so a saved theme still matches).

### Added

- `remedy_ui_text::text_is_rtl`: whether a text reads right to left by its own first strong letter.
- HLS on macOS, decoded by VideoToolbox and AudioToolbox and fetched with NSURLSession. Cross-compiled only: it has not run on a Mac.
- Android apps take links in their `[app] url_schemes`: a link pressed in a browser or a scanned code opens the app, which reads it with `remedy_ui::android::launch_url`.
- **Page view: a page at a time, input the app sets, and taps**: `PageMode::Paged`
  (`PageView::set_page_mode`) shows one row of pages (a page or a spread) and turns it with
  `next_page` / `previous_page`, the wheel at the page's edge, the scroll keys and a swipe;
  the current-page signal is the row's first page. `PageInput` sets the wheel's zoom step
  (with and without Shift, or none so an ancestor takes Ctrl+wheel), the key zoom step and
  the reset zoom. `PageCommand` names what the keys do, with ids and default shortcuts;
  `rebind`, `chords` and `run` change and run them. `on_tap`, `on_double_tap`,
  `on_long_press` and `on_swipe` give the page and the point on it. `Fit::Height` and
  `fit_once` fit to the current page or spread without following later resizes.

- **Page view: a colour filter on the pages alone, changed pages, images**:
  `set_page_filter` recolours page pixels (paper, tiles, thumbnails) and nothing around them;
  `ColorMatrix` gains `warm`, `cool` and `ink_paper`. `pages_changed`, `document_changed` and
  `set_source` render and read again while keeping zoom, scroll and page (the thumbnail rail
  follows `page_count_signal`). `AnnotationKind::Image` places a picture, moved by dragging
  and resized by a corner, with undo, named in every locale.

- **A window can refuse to close**: `Window::on_close_request` hears the title-bar button,
  Alt+F4, the Back key and `App::quit` (`CloseReason`), and answers whether to close, for a
  Save / Discard / Cancel prompt. `Window::close` and `App::quit_now` do not ask.
  `App::on_return` pairs with `on_leave`.

- **Tab staff**: `tab_staff_view` and `tab_staff_editor_view` take a `TabView`: a playhead
  signal in quarter notes that lights the whole column and scrolls it into view, and a
  `TabDecor` of per-note colour, faint notes, tooltips and a dimmed column range.
  `TabOptions::flow(TabFlow::Row)` lays the piece out as one line for a sideways scroller,
  `column_numbers` numbers the events, `tab_columns` gives every column's rectangle and
  time, and `TabEvent::free` holds a length in free beats.

- **Fretboard and chord diagram**: `FretboardOptions::on_pick` hears every press (the same
  fret twice too), `FretMark::dimmed` and `pulsing`, `shaded` frets, `sounding_classes`
  (pitch classes ringed in every octave) and `reverse_strings`. `ChordShape::with_roots`,
  `with_labels` and `with_string_names`.

- **Sound an app makes**: `MediaHost::audio_output_with(format, Latency::Interactive)` opens
  a short device buffer on every platform (WASAPI two periods with a 1 ms timer, AAudio's
  low-latency mode with a two-burst buffer, a 12 ms Audio Queue, a 20 ms GStreamer queue,
  WebAudio's interactive hint). `AudioFeed` feeds an output by callback from a worker of
  its own. `synth` has `Wave`, `Adsr`, `Sound` (tones and clicks), a polyphonic `Mixer`, a
  `Sequencer` (tempo, loop, count-in, metronome with subdivisions; sounds start on the
  exact frame of their beat) and `Transport`, which plays one and gives the position as a
  signal.

- **Media as samples, and from memory**: `decode_pcm` decodes a source to mono at any rate
  (in a browser page the browser decodes it, so mp3, wav, ogg and flac work there);
  `resample` is band-limited, so 44.1 kHz brought to 16 kHz does not alias; `to_mono`.
  `MediaSource::bytes` plays a file held in memory. `MicrophoneOptions::raw` (the default)
  turns the system's voice processing off on every platform, WASAPI included; on Android a
  device that refuses the unprocessed preset is opened with its own.

- **Pointer shapes**: `El::cursor(Cursor::…)` gives the mouse pointer a shape over an
  element (the standard set: pointer, text, grab, not-allowed, the resize arrows and the
  rest); `Ui::cursor` is the shape now, and `Host::set_cursor` shows it on Windows, Linux,
  macOS and the web. Links have the hand and text the I-beam.

- **Smaller additions**: `El::animate_keyframes` loops steps (`Repeat`, `Keyframes::stop`)
  and `Target::ShadowSpread` animates a shadow's spread. `BarsOptions::min_bar` and
  `tween`. `number_input_within` takes its bounds from signals. Markdown headings have ids
  (`heading_id`, `headings`, `scroll_to_heading`; links to `#an-id` scroll). `Router`
  entries carry a state (`push_with`, `state`, `set_state`), and `Router::for_window_at`
  keeps a browser page's routes in the address's path. `PartTooltip` shows tooltips for the
  parts of a widget that paints them itself. Icons `Headphones`, `AudioLines` and `Music`.
  `services-update`: `download_with` and `CancelDownload`, and `Release::page`.

- **A text field's selection can be set, and what a search found highlighted**:
  `TextField::set_selection` selects a byte range and scrolls it into view at the next
  paint, also while the field is not focused (a find bar keeps the focus while the match
  shows). `Decoration::highlight` (`DecorationKind::Highlight`) fills behind a range of a
  field's text, under its glyphs, in the theme's mark color or the decoration's own.

- **Toasts stack, and can sit in a corner**: toasts showing at the same time used to lie on
  top of each other at the bottom center. They now share one layer and stack, the newest
  lowest, and stay above a dialog opened while they show (its scrim used to dim them).
  `widgets::toast_at` takes the bottom's start, center or end (`toast` stays centered).

- **Grid tiles with their own gap and style variant**: `Tiles::gap` sets the space between a
  grid's tiles, and `Tiles::variant` the `grid_tile` variant their boxes are styled by, so an
  app can show a grid of cards and a list of rows (`Tiles::fluid` one column wide) that look
  different in every state.

- **`widgets::modal_fitted`**: a modal whose content fits itself to the window, for the
  dialog with a head and a foot that stay while its middle scrolls, or with panes that scroll
  on their own (settings beside their sections). `modal`'s dialog scrolls as a whole, and
  what is inside a scroll container never shrinks, so such a dialog lost its foot below a
  short window.

- **`widgets::disclosure`**: a part that opens and closes under its title, as a page's
  `<details>` or an expander: a marker and the title in a head that Enter, Space or a click
  flips, the body shown only while open, and the expanded state told to screen readers.
  Style it as `disclosure` and `disclosure_head`.

- **Color emoji actually paints**: the rasterizer draws COLRv0/v1, CBDT/CBLC and sbix
  glyphs as premultiplied RGBA (it previously tried to hint an outline, so a thumbs-up
  from Noto Color Emoji or Twemoji was a blank gap even when the text was in the tree).
  The CPU and GPU renderers keep the glyph's own colours and only apply the run's alpha.
  A bundled **Remedy Emoji** face, our own art from the RemedyEmoji repository (COLRv1:
  1,670 emoji and 46 stickers, every standard single emoji among them, six skin tones), is the default
  emoji fallback in `remedy-ui-fonts` (`remedy-emoji`, on by default), tried ahead of the
  system's emoji font so the emoji it has paint the same on every machine. A flag or another
  emoji sequence, which it does not have yet, comes from the system's emoji font. No third-party emoji art is
  bundled, so the crate's licence is `(MIT OR Apache-2.0) AND OFL-1.1` again.

- **Filled span backgrounds**: `SpanBackground` (color, inline and block padding, corner radius)
  paints behind a span, the way an inline code chip does. Set it with
  `TextStylePatch::background` or `TextStyle::background`. Inline padding is laid out, so the
  chip is wider than its glyphs and does not cover the words beside it; block padding is
  painted and does not change the line height. `SpanBackground::chip(color, font_size)` is the
  compact chip (0.4em on each side, 0.12em above and below, corners of 4).

- **Web view script, user agent and DevTools**: `WebView::eval` runs a script and calls back
  once with JSON text (WebView2's `ExecuteScript` shape; WebKitGTK is wrapped so the text
  matches, `undefined` included). `WebView::set_user_agent` sets the page's user agent, and
  an empty string restores the engine default. `WebView::devtools` calls a Chrome DevTools
  protocol method on WebView2; WebKitGTK reports that the protocol is not available. A
  callback is invoked with an error when the view is missing or closed, including a command
  that was still queued while the view started. The page still cannot call any of these.

- **AhmiPrint Light, Semilight and Semibold**: `remedy-ui-fonts` ships all five weights of AhmiPrint (Light, Semilight, Regular, Semibold, Bold), the same hinted TrueType builds already in the family repo, so code and monospace text can use the lighter and semibold faces the Regular and Bold pair did not cover.

- **Tauri `latest.json` feeds**: `Feed::Json` reads the multi-platform document Tauri publishes (`platforms.windows-x86_64.url` and the rest, including the usual aliases) as well as the existing flat `{version,url,signature}` form, so one file can serve a last Tauri build and a RemedyUI app. An empty platform signature is refused. `Apply::RunInstaller` already takes installer arguments (a silent Windows NSIS update passes `/S /UPDATE`); the app stops its own sidecars before apply.

- **Dashed and dotted borders**: `StylePatch::border_style(BorderStyle::Dashed)` and
  `Style::border_style` (CSS `border-style`; `Solid` by default) draw a border as dashes three
  widths long or as dots (round from 3 pixels wide), following the box's corners, per-corner
  radii included, on the CPU and GPU renderers and in a page. `Path::rounded_rect` builds the
  outline.
- **A border per side**: `StylePatch::border_side(BorderEdge::Top, BorderSide::new(width,
  color).style(BorderStyle::Dashed))` and `Style::border_side` (CSS `border-top`,
  `border-inline-end` and the like) give a side its own width, color and line style in place
  of the box's border. Round corners carry each side halfway round, per-corner radii
  included, start and end swapped right to left, on the CPU and GPU renderers and in a page;
  layout, text and fields sit inside each side's own width
  (`ResolvedStyle::border_on`, `border_insets`, `inner_insets`).
- **Text alignment from style**: `El::text_align(TextAlign::Center)`, `StylePatch::text_align`
  and `Style::text_align` (CSS `text-align`: start, end, center, justify; inherited) set
  where every line of an element's text sits, wrapped lines too. `TextAlign` lives in
  `remedy-ui-core`; `remedy_ui_text::Align` is now the same type.
- **A select's value can sit at the start**: `w::select` has no empty label in front of its
  value any more, so `.justify(Justify::Start)` puts the value at the start edge and
  `Justify::SpaceBetween` the chevron at the end too; it stays centered by default.
- **Dates with seconds, all in numbers**: `CalendarSymbols::format_date_time(date, time,
  second, DateTimeStyle::Numeric)` and `format_instant(local_seconds, style)` write a date and
  time as a browser's `Date.toLocaleString()` does ("11/21/2026, 1:32:31 PM" in en-US,
  "21.11.2026, 13:32:31" in de) in every shipped language; `DateTimeStyle::Medium` is
  `date_time`'s minute-precise form.
- **Offsets at any instant**: `Ui::local_time_at(unix_seconds)` gives the local time with
  that instant's own UTC offset (the other side of a daylight-saving change gets its own),
  from the system's time zone on Windows, Linux, macOS and Android and the browser's `Date` in
  a page: `Host::time_zone` and `TimeZone`, `Ui::set_time_zone`,
  `HeadlessHost::set_time_zone`. `PlatformHooks::utc_offsets` gives a bridge's offset
  function; `utc_offset` now calls it.
- **Text field maximum length**: `TextField::max_length(chars)` and `set_max_length` limit
  what people type, paste or compose in, as HTML's `maxlength` does: a key that does not fit
  types nothing, and a paste or an input method's text (in a page too) is cut to the room
  left. No limit by default; the app's `set_value` is not limited.
- **Focus without a Tab stop**: `El::focus_target()` lets an element take focus from code
  and from a click while Tab passes it by (HTML's `tabindex="-1"`); Tab from it goes on from
  where it stands. `Tree::set_tab_stop` and `is_tab_stop` underneath.
- **`Player::leave_remote_paused(at, status)`**: a cast can end with the player paused here
  at `at` (where the device was), an optional `StageStatus` shown as the app's polite status
  (not a failure or an alert), waiting for Play, which seeks there and plays (through
  `on_seek_outside` outside the stream). `set_remote(None)` is unchanged.
- **`Player::replace_subtitles(i, track)`, `replace_subtitles_stream(i, track)` and
  `remove_subtitles(i)`**: the app's caption tracks can be swapped in place or taken away
  (later tracks move down one; the shown track and the captions pick follow). The media's own
  tracks are refused (`false`).
- **`Player::replace_work(source, timeline)`**: another title in place of the current one;
  the app's caption tracks and the caption delay go with the old one (`replace_source` keeps
  them, for more of the same work).
- **Player widget**: a long caption track name on the captions button ends in "…" as the
  bar runs out of room, at most the theme's `player-captions-max-width` wide (none by default).
- **Per-corner radii**: `StylePatch::corners(CornerRadii)` and `Style::corners(top_start,
  top_end, bottom_end, bottom_start)` round each corner on its own (CSS
  `border-radius: 16px 16px 0 0`); a `radius` set over them rounds every corner alike again.
  Backgrounds, borders, shadows, clips, frosted glass, focus rings and pictures (video,
  images, embedded GPU content, through the new `PaintCx::corners`) follow them, start and
  end swapped right to left, on the CPU and GPU renderers and in a page.
- **`App::on_leaving`**: called at once whenever the app may be ended without another word
  (its page hidden, closed or reloaded, every window out of sight, suspended, quitting, its
  last window closed): inside the browser's own `visibilitychange` and `pagehide`, so a
  `Request::keepalive` started there still goes out as the tab closes. A page's `pagehide`
  now always suspends the app, not only when the page goes into the back-forward cache.
- **`App::on_leave(|why: Leaving| ..)`**: `on_leaving`, told why: `Hidden` (a tab hidden,
  every window minimized), `Frozen` (a page frozen or put into the back-forward cache, a phone
  app sent to the background), `Closing` (a page closed or reloaded for good, told apart by
  `pagehide`'s `persisted`) or `Quitting`. Work that should survive a tab switch stops on
  `Closing` and `Quitting` only. New `HostEvent::Closing` from hosts whose app goes for good.
- **`Role::ComboBox`** (ARIA `combobox`): the drop-down `select` is one now, its list a
  `ListBox` of `Option`s (the chosen one selected), with its value
  and whether its list is open (`expanded`); a focused one keeps its keys from a player.
- **Player widget**: `PlayerParts::next_up_placement(NextUpPlacement::Corner)` floats the
  "Up next" card over the picture's bottom end corner (Portal's page) instead of across the
  foot of the stage (`Below`, the default), `player-next-width` and `player-next-margin` in
  the theme's metrics. The compact picture's size is the theme's `player-compact-width` and
  `player-compact-height` (17 and 9.5 units as before; a height of 0 follows the picture's
  shape). A theme's `player-narrow` (window width, none by default) gives the bar and its
  parts the sheet's `narrow` variant at that width and under, and the compact picture its
  `-narrow` metrics; the Portal theme sets Portal's 720 px sizes (2.1 rem buttons, a 0.8 rem
  time, an 8.5 rem mini picture, 7 rem under 720 px). The theater button is named for what a
  press does ("Exit theater mode" while on), and the volume slider says its level ("Volume,
  100%", "Volume, muted"; the value "100%"), as Portal's page.
- **Firefox plays through the media element** under `WebBackend::Auto`, as a page's own
  `<video>` does: Portal saw an HLS stream stay in Buffering on Firefox's WebCodecs, which no
  run here has reproduced yet. `WebBackend::WebCodecs` still asks for its decoders there.
- **Plain storage items** (`Persist::plain`, `Plain::Json`, `Plain::Text`): a persisted value
  kept alone, with no version around it, under exactly its key. In a page that is the
  origin's own `localStorage` item, outside the app's `remedy:<app>:` prefix, so an app's
  older web version on the same origin and its RemedyUI one read and write the same items in
  the same format (`"midnight"`, `{"text":"remedy-sans"}`); natively it is the key's file in
  the app's store. `Persist::session` keeps one for the session only: the tab's own
  `sessionStorage` item in a page, memory for the app's run elsewhere, written at once.
  `PersistStore::forget` removes a value of any kind.
- **The device's interface font** (`App::load_system_ui_font`): text styled `system-ui` draws
  in it. In a browser page it reads the font the browser draws `system-ui` text in through
  the Local Font Access API (Chrome and Edge on desktops; the face is told by measuring text
  against each installed family, so it is the browser's own choice), after the person allows
  it once, and reports why where a browser cannot. `FontCollection::set_generic_family` and
  `generic_family` point CSS's generic families at faces and say what they draw in;
  `remedy_ui::web::fonts` has the pieces (`system_ui_faces`, `system_ui_family`,
  `fetch_bytes`, `asset_url`).
- `Ui::update_fonts` and `Ui::fonts_changed`: change a window's fonts, or shape its text again
  once faces it waited for are in.
- `WebConfig::assets`: where a page fetches the files it needs later, when not beside it.
- remedy-ui features `cjk-fonts` (the Chinese and Japanese faces alone) and
  `web-embed-fonts` (fallback faces built into a page's module); remedy-ui-fonts and
  remedy-ui-fonts-cjk feature `embed`; `remedy_ui_fonts::needs` (which characters each script
  face is for) and `Face::file` / `Face::is_remote`.
- **Scroll bars**, drawn by the compositor over each scroll container at the offset of the
  frame (`Layer::scrollbars`, `Scrollbars`, `CompositeOp::Fill`), and styled as CSS styles
  them: `Style::scrollbar_width` (`ScrollbarWidth::Auto`, 12 px; `Thin`, 8 px; `None`; `Px`),
  `Style::scrollbar_color` (`ScrollbarColor { thumb, track }`, inherited) and
  `Style::scrollbar_visibility` (`ScrollbarVisibility::Auto`: overlay bars that show while the
  content moves, stay `Scrollbars::LINGER` and fade over `Scrollbars::FADE`, as browsers draw
  them on Windows 11, macOS and phones; `Always`; `Never`). The default is the platform's
  overlay bar in the theme's text color at half strength. The types live in
  `remedy-ui-core` (`remedy_ui_core::scrollbar`).
- **List boxes and options** for assistive technology: `Role::ListBox` and `Role::Option`
  (AccessKit `ListBox` and `ListBoxOption`, ARIA `listbox` and `option` in a page's mirror),
  each option `selected` or not, and `Semantics::multiselectable` (`aria-multiselectable`,
  AccessKit's multiselectable) for a list box that takes several.
- **Where a picture sits in its box** (CSS `object-position`): `ImageOptions::position(x, y)`,
  fractions of the room left on each axis (`position(0.5, 0.25)` is `center 25%`); centred
  by default.
- **Lazy images** (`loading="lazy"`): `ImageOptions::lazy(margin)` fetches and decodes a
  picture only once its element comes within `margin` logical pixels of the window and of the
  scroll containers around it. Underneath, `El::on_visibility_within(margin, f)` is
  `on_visibility` with a margin (as `IntersectionObserver`'s `rootMargin`).
- **The CSS `ch` unit**: `Length::Ch(n)` is `n` advances of "0" in the element's own font, for
  widths, heights, their limits and flex bases (`LayoutStyle::ch`, set by the view).
- **Modal inertness and popups**: `Semantics::modal` (ARIA `aria-modal`, AccessKit's modal)
  makes everything outside a showing modal inert to assistive technology (hidden from it, and
  in a page's mirror `aria-hidden` and `inert`); the engine's modal, trusted prompt and
  drawers are modal. `Semantics::has_popup(Popup::Menu | ListBox | Tree | Grid | Dialog)` is
  `aria-haspopup` (AccessKit's `has_popup`).
- **Search fields are search boxes**: a single-line field with `InputPurpose::Search` is
  `Role::SearchInput` (AccessKit `SearchInput`, ARIA `searchbox`).
- `PaintCx::pixel_box`: the element's box with its edges on the device-pixel grid, where its
  background and border are drawn, for painters that place pictures as browsers do.
- **Line height as a style property** (CSS `line-height`): `Style::line_height`,
  `StylePatch::line_height` and `El::line_height` take a `LineHeight` (`Relative(1.5)` for a
  multiple of the text size, `Absolute(24.0)` for pixels, `FontMetrics` for the font's own);
  descendants inherit it, and the default stays `Relative(1.33)`. `LineHeight` now lives in
  `remedy-ui-core`, re-exported by `remedy-ui-text`, `remedy-ui-style` and `remedy-ui-view`.
- **Web playback without WebCodecs**: where a page may not use WebCodecs (browsers offer it
  only to secure pages, so not to a page at a LAN address over `http:`) or has none, a
  player plays through a hidden `<video>` element: HLS is remuxed from MPEG-TS to fragmented
  MP4 by the crate's own reader and fed to a Media Source Extensions `SourceBuffer` per
  stream (`MediaSource`, or Safari's `ManagedMediaSource`; the element's own HLS where there
  is neither), other sources go to the element as they are. Its sound and clock are the
  element's; each frame it shows (`requestVideoFrameCallback`) is uploaded from the element
  on the GPU renderer (WebGL2's `texSubImage2D`, WebGPU's copy) and drawn through a 2D canvas
  for the CPU renderer. Seeks, timelines, `replace_source`, captions, volume, speed, the end
  and the leak counters work as on WebCodecs. Chosen by itself; `PlayerOptions::web_backend`
  (`WebBackend::Auto`, `WebCodecs`, `MediaSource`) and `platform_host_with` force one. How
  far ahead the stream is handed to the element and how much played it keeps are
  `MediaLimits::mse_ahead` and `mse_behind` (30 s each).
- **A source that plays by itself**: `Decoder::playout` hands the player a `Playout` (its
  clock, play, pause, seek, volume, speed, waiting, and its own picture in picture), for
  decoders whose source plays its own sound; the player then opens no sound output.
- **The mini player pauses**: `PlayerOptions::compact_pauses` and
  `Player::set_compact_pauses` make going compact pause what plays here, as Portal's mini
  player; a device the player casts to plays on, and coming back does not play again. Off by
  default.
- **Picture in picture**: `Player::request_pip`, `exit_pip`, `is_pip` and the tracked
  `pip_available`, and `PlayerParts::pip_button` for a button in the widget's bar (hidden
  where there is no window). In a page it is the media element's own picture in picture
  when that plays, else Document Picture-in-Picture with the picture drawn in it; on Windows,
  macOS and Linux `run` opens an always-on-top frameless window showing `player_picture`,
  moved by dragging, resized from its edges, closed by a double click or Escape
  (`set_pip_window` replaces it). The element's window stays open across a quality or sound
  switch. New icon: `Icon::PictureInPicture`.

- **A question from a tray app** (`App::confirm(ConfirmSpec, done)`): a small window of the
  app's own, drawn in its theme, that works with no other window open. It opens sized to its
  text (`ConfirmSpec::width` 420 and `max_height` 640 by default, with setters), centered,
  above other windows, in front and focused (Windows and X11; Wayland's compositor places it).
  Enter presses the focused button, the no button under `ConfirmSpec::danger` (drawn as a
  warning), Tab and Shift+Tab stay among the buttons, Escape and closing answer no, and
  screen readers meet a dialog named by its title and described by its text. `notice()`
  makes it a message with one button; the default words are "OK" and "Cancel" in the app's
  language. Underneath: `Window::set_size`, `Window::center`, `Host::center_window` (winit:
  the middle of the window's display; elsewhere `Unsupported`, the platform places windows),
  `HeadlessWindow::is_centered`, and `El::focus_visibly` (focus with its ring shown).
- **A second launch that waits for the first's answer**:
  `AppConfig::single_instance_reply(timeout)` makes later launches wait for the running
  instance's reply and exit with it (an installer's `--stop` getting its exit code), and
  `single_instance_await_exit(timeout)` also waits for that instance's process to end (30 s
  reply wait by default when only this is set: `SINGLE_INSTANCE_REPLY`). What
  `App::on_second_instance` returns is the reply: nothing (0, so existing handlers compile
  unchanged), an `i32`, or `InstanceReply::later()` for a code sent from any thread once slower
  work is done (`ReplyLater::send`). Windows (the pipe is now duplex, one instance per waiting
  launch) and Linux and macOS (the socket) both carry it; a reply that does not come in time
  makes `run` fail with `RunError::SingleInstance`. `remedy_ui_platform::bridge_windows` adds
  `claim_single_instance_replying`, `ReplyWait`, `Claim` and `Replier`.
- **Pointer hardware detection**: `SystemSettings::pointer_devices` says what the pointing
  hardware attached can do (`PointerCaps::of_devices`: a mouse or touchpad, else a touch
  screen, else a pen) and `Ui::set_pointer_hardware` starts `Ui::pointer_caps()` from it; the
  pointer last used still refines it. Windows reads the system metrics (mouse, digitizers,
  tablet posture) and hears of devices through `CM_Register_Notification`, Linux reads
  `/proc/bus/input/devices` and watches `/dev/input`, Android reads `InputDevice` sources and
  listens for devices; each hot-plug delivers the settings again.
- **The touch keyboard's Enter key** (`EnterKey`: `Enter`, `Done`, `Go`, `Next`, `Previous`,
  `Search`, `Send`): `TextField::enter_key` picks it, `TextInputState::enter` carries it and
  `TextInputState::enter_key` resolves the default (a line break for several lines, search,
  go for an address, else done). The web sets `enterkeyhint` from it and Android the IME
  action; `Next` and `Previous` move focus as Tab and Shift+Tab do. Addresses now show "go"
  on the web too, as on Android.
- **Android autofill**: a field's `InputPurpose` sets the view's autofill hints (username,
  email, password, new password, SMS code) and the field reports to `AutofillManager`, so
  password managers and SMS code autofill fill it.
- **Scroll snapping**, as CSS's: `El::scroll_snap(SnapAxis, SnapStrictness)` on a scroll
  container and `El::snap_align(SnapAlign)` on its cards, with `scroll_padding`,
  `snap_margin` and `snap_stop_always`. It settles after flings (from where the fling would
  end), wheel gestures, drag releases, key steps and pages, focus moves (spatial navigation
  included) and `scroll_to` (`scroll_to_exact` does not snap), keeps its card through
  relayouts, and glides on the compositor (CPU and GPU, every platform), jumping under reduced
  motion. Tuning has defaults and setters: `scroll_snap_proximity` (0.3 of the viewport),
  `scroll_snap_motion` (250 ms decelerating) and `scroll_snap_wheel_idle` (150 ms). Underneath:
  `compositor` `ScrollSnap`, `SnapPoint`, `Compositor::wheel_at`, `scroll_to_snapped` and
  `scroll_step`; `input` `ScrollAxis::rest`; `view` `Request::ScrollToExact` and
  `Request::ScrollStep`; `CompositorThread::scroll_to`, `scroll_step` and `scroll_to_exact`
  (its `scroll_at` snaps wheel gestures too). Unhandled Page Up, Page Down and arrow keys now
  scroll the scroll container around the focus (or the pointer); `Ui::set_scroll_step` sets
  the arrow step (default `SCROLL_STEP`, 40 px).

- **Sticky positioning** (CSS `position: sticky`), for Portal's blurred page header and its
  Info dialog's close bar: `Position::Sticky` in `remedy-ui-layout` lays the box out in the
  flow and the inset sides not `AUTO` say how close it keeps to its nearest scroll
  container's edges (the window's when there is none); only those axes stick, top and start
  win when both sides of an axis cannot hold, and it never leaves its parent's content box,
  so a section header leaves with its section. `El::sticky(StickyInsets::top(0.0))` sets it,
  and style sheets with `StylePatch::sticky` and `Style::sticky` (`remedy-ui-style`'s
  `StickyInsets`, logical sides). Scrolling moves it without layout: it is drawn in a layer of
  its own carrying a `Sticky` (`remedy-ui-compositor`, `Layer::sticky`, `Sticky::offset`)
  that the compositor offsets from the scroll container's offset in the same frame; hit
  testing and the accessibility bounds follow; nested scroll containers each move their own;
  frosted glass on a sticky header blurs what scrolls under it. While it is moved from its
  place it has `States::STUCK`, so a sheet can style it stuck (a shadow under a stuck header).

- **The rest of the engine's limits are configurable**, each default kept and public:
  `text` `LazyLimits` with `set_lazy_limits` (shortest lazy paragraph 32 KiB, piece size
  8 KiB, pieces kept 48), `GlyphAtlas::set_page_size` (1024), `set_max_list_level` (5) and
  `set_undo_pause_ms` (1000); `view` `set_paint_cache_limit` (512 pictures) and
  `AmbientPolicy::max_dt` (250 ms); `core` `set_max_color_matrix_entry` (256);
  `script` `Limits::handlers` (4096), `image_side` (4096), `gap` (64) and `expr_depth`
  (64 / 32, Rhai's parser); `rui` `set_max_depth` (128); `widgets-term`
  `TerminalOptions::sync_timeout` (150 ms); `devtools` `set_remote_timeout` (10 s);
  `media-effects` `EffectView::set_max_side` (4096, `FrameInput::DEFAULT_MAX_SIDE`);
  `widgets-stage` `fx::set_fx_limits` (noise side 4096, textures kept 64); `doc-pages`
  `PageView::set_zoom_range` (1% to 6400%); `services-net` `PoolLimits` with
  `set_pool_limits` (idle connections 10, 3 to one host, kept 15 s); `AppConfig`
  `keepalive_grace` (10 s, natively and on Android), `single_instance_wait` (5 s, Windows) and
  `drop_waits` (2 s and 10 s, Linux), with `bridge-android` `set_held_grace`,
  `bridge-windows` `set_instance_wait` and `bridge-linux` `set_drop_waits` beneath them. The
  safety bounds say what raising them risks. The text, network and performance guides have
  tables of them.
- **Gradient backgrounds** in `style`: `StylePatch::background_layers` and
  `Style::background_layers` take `Gradient`s drawn over the background colour, the first on
  top, as CSS `background-image`: `Gradient::linear(angle, stops)`, `Gradient::ellipse(at,
  stops)` and `Gradient::circle(at, stops)` with `.size(RadialSize::Extent(Extent::ClosestSide
  | ClosestCorner | FarthestSide | FarthestCorner))` or explicit radii, and
  `Gradient::conic(from, at, stops)`. Stops (`GradientStop::new(color).at(0.62).alpha(0.16)`)
  take theme roles, which resolve through the theme and again on each theme change, and an
  alpha, as `color-mix(in srgb, var(--gold) 16%, transparent)`. `Gradient::parse` and
  `parse_layers` read CSS gradient text (`var(--role)`, `rgb()`, `#hex`, `color-mix` with
  `transparent`, `px`/`rem`/`%`, angles and `to <side>`); `Gradient::geometry` places one in a
  box as CSS does, and `remedy_ui_engine::view::gradient_brush` turns it into a brush. Portal's
  gradients (page glow, poster art, cast screen, hero and info scrims, full-screen scrims,
  seek track) match Chrome drawing the same CSS to within 5 levels
  (`devtools/tests/portal_gradients.rs`); the GPU matches the CPU.
- `paint`: `Brush::Elliptical { center, radii, stops }` (an axis-aligned elliptical radial
  gradient) and `Brush::Conic { center, start_angle, stops }`, drawn the same by the CPU and
  GPU renderers (a unit gradient under a paint transform).
- `themes`: Portal's CSS variable names as custom colours of `portal_theme` (`gold`, `raised`,
  `well`), and `portal_page_layers()` / `PORTAL_PAGE_CSS`, Portal's page background.

- **Locale formats** in `services-i18n`, as Portal writes dates, counts and languages:
  `CalendarSymbols::medium_date` ("Nov 21, 2026", `21.11.2026` in de, `2026/11/21` in ja),
  `CalendarSymbols::date_time` (a date and a time to the minute on the locale's 12- or 24-hour
  clock: "Nov 21, 2026, 2:30 PM", `21.11.2026, 14:30`), `NumberSymbols::compact` ("1.2K",
  "3.4M"; `340万` in ja, `34 লা` in bn) from ICU4X's compiled data (`icu_decimal`'s compact
  formatter, no new crate; `compact_with` and `CompactOptions` set where shortening starts and
  how many significant digits stay, defaults 2 and the locale's first unit), and `language_name(ui, code)` / `language_name_in(locale, code)`
  ("Französisch" for `fr` in de, "Brazilian Portuguese" for `pt-BR`, "German" for `ger`):
  every language CLDR names in every locale CLDR has, from ICU4X's display names
  (`icu_locale`, the `language-names` feature, on by default in `remedy-ui`, about 3 MB;
  without it, the engine's shipped languages), ISO 639-2 codes as media files tag tracks, and
  apps' own `language-<code>` messages (`add_messages`) first. `SystemSettings::locales` is the user's
  preferred languages in order (`navigator.languages`, the Windows display languages,
  `LANGUAGE` then `LC_ALL`/`LC_MESSAGES`/`LANG` on Linux, `NSLocale.preferredLanguages` on
  macOS, Android's locale list; `[locale]` where there is no list), read by apps as
  `App::preferred_locales()`. `SystemSettings::locale` is unchanged.
- **Every drawing and rendering limit is configurable**, each default kept and public, and
  read the same by the CPU and GPU renderers: `paint` `PaintLimits` with `set_paint_limits`
  (groups open at once, glass depth and panes per raster, colour-matrix depth and groups per
  raster, the blur and offset of filter chains; the `MAX_*` constants are its defaults, and
  `FilterBudget::full` reads it); `effects` `set_max_effect_pixels` and `set_max_overdraw`;
  `render-gpu` `GpuLimits` with `set_gpu_limits` (errors kept, health-file entries and line
  length, present hang, Vulkan and DXGI swapchain wait, DMA-BUF video wait, hardware video
  imports kept), reachable as `remedy_ui::gpu`. The performance guide has a table of them.
- The GPU effect kernel runs programs past 64 registers (up to the encoding's 255, with
  `Limits::max_registers` raised) on a wide form built the first time one needs it, and runs
  every instruction a program has instead of stopping at 16,384, so raised `Limits` draw on
  the GPU as on the CPU. `effects::MAX_TEXTURES` (4) names the texture bindings; a
  `Limits::max_textures` above it is held to it, where the GPU used to draw the extra
  textures as transparent. An effect buffer's side is bounded by the renderer's texture limit
  alone (it was also held to 16,384).
- **Every media limit is configurable**, each default kept and public:
  `media-image` `set_memory_limit` (64 MiB), `set_disk_limit` (256 MiB) and
  `set_known_sizes_limit` (1024); `media-playback` `MediaLimits` with `set_media_limits` (HLS
  read-ahead, held bytes, fetch and playlist sizes, retries, pauses and timeouts; subtitle
  file and cue sizes; Matroska and MP4 header caps; Linux system-sound queue) and
  `PlayerOptions::caption_step` and `caption_delay_limit`; `media-isolated` `IsolationLimits`
  with `set_isolation_limits` (the sandboxed helper's time slack and memory budget). The
  media guide has a table of them.
- The `media-image` disk cache reads `Expires` when there is no `max-age` (RFC 9111: less
  the server's `Date`; an `Expires` that is not a date is already stale), in all three HTTP
  date forms.
- **`services-net` reaches the local network on request**: `Http::policy(HttpPolicy::PrivateNetworks)`
  allows plain `http` to RFC 1918, link-local and unique-local IPv6 addresses and `.local`
  names, for a native app talking to a Portal server at home. Off by default
  (`HttpPolicy::LoopbackOnly`). Natively the resolved address is checked before connecting
  (no DNS-rebinding way round it), plain `http` skips proxies, and redirects are followed hop
  by hop with each hop checked; in a page Chrome's local network access is asked for.
- **A real cookie jar** in `services-net` natively (RFC 6265): `Domain` and host-only cookies,
  `Path`, `Secure`, `HttpOnly`, `Expires` and `Max-Age`, `SameSite` kept; `CookieJar::cookies`
  lists them as `Cookie`s. Each redirect hop sends and keeps its own address's cookies.
- **Streaming bodies**: `Http::stream` hands the body over chunk by chunk (natively from
  ureq's reader, in a page from the `fetch` body's `ReadableStream`), cancellable between
  chunks, ending with `NetError::TooLarge` past the size limit.
- **Every `services-net` limit is configurable**: `Http::max_body` and `Request::max_body`
  (256 MiB by default), `Http::timeout` and `Request::timeout` (30 s), `Http::max_redirects`
  (10), `CookieJar::max_cookies` (3000); `None` lifts one. The defaults are public constants.
- **Keepalive requests finish in the background on Android**: while one is under way the
  bridge's new `Keepalive` service (declared by `cargo remedy package`) keeps the process
  from being frozen, and the way out waits for them as on the desktop
  (`remedy_ui_platform::bridge_android::hold_process`, `remedy_ui_platform::services_net::on_keepalive`).
- `HttpError` carries the response headers (`HttpError::header`), so a `304 Not Modified`
  exposes its new `ETag`, `Last-Modified` and `Cache-Control`. The `media-image` disk cache
  now keeps them, so a revalidated image gets the new validators and freshness.
- **Android: an app can offer an APK it already has to the system installer** (`android::install_apk`), served through the existing share `FileProvider`. The person taps Install, and their data is kept. If the “install unknown apps” setting is off, the settings page for this app is opened instead (`android::can_request_package_installs`). Share cleanup leaves named (non-numeric) folders under the share cache, so a downloaded APK is not deleted when a later share starts. Launch extras and these installer calls keep working after the event loop has started (the activity is no longer taken out of the process hook when the loop begins).

- **Spatial navigation** for TVs, remotes and d-pads (engine gap #4 of Portal's whole-app
  audit): `Ui::set_spatial_navigation(true)` makes an arrow the focused element does not take
  move focus to the nearest focusable element that way, inside the current focus scope (an
  open dialog keeps it), by the W3C CSS Spatial Navigation draft's distance (edge to edge,
  plus along the axis, plus the cross axis weighted, less the cross-axis overlap), and
  scrolls it into view. Sliders, lists, menus, text fields and the player's keys still get
  their arrows first; modified arrows are left alone. `El::focus_group()` keeps arrows
  inside a row or grid while it has something that way, lets them out at its edge, and returns
  focus to the child it last had; `El::focus_wrap()` comes round at its ends instead (a
  carousel). `Ui::set_spatial_tuning(SpatialTuning)` changes the distance weights. A gamepad's
  d-pad, A and B arrive as arrows, Enter and `Key::Back` on Android and the web (Gamepad API). On by default on TVs and in touch-only browsers (`SystemSettings::
  spatial_navigation`, new: Android's `UI_MODE_TYPE_TELEVISION`; a browser's
  `(any-pointer: coarse)` without a fine pointer, or a TV browser's user agent), off on
  desktops; `Ui::set_system_spatial_navigation` is what the runner sets. With it on, an Escape
  nothing took goes back as `Key::Back` (the `Router`'s back), and a Tizen remote's
  `XF86Back` arrives as `Key::Back`. `Tree::focus_candidates` lists a scope's focusables.
- **Gamepads on Windows and Linux, and held directions that repeat.** The d-pad and left
  stick arrive as arrow keys, A as Enter and B as `Key::Back` on Windows (XInput: Xbox and
  XInput-compatible pads, found within a second of being plugged in) and Linux (evdev under
  `/dev/input`, with pads plugged in later found through inotify; devices the user may not
  read, or no `/dev/input` at all in a sandbox, mean no pads rather than an error), going to
  the focused window as the keyboard's keys do. A held d-pad or stick now repeats on every
  platform that reads pads itself (Windows, Linux, the web) after the system's keyboard repeat
  delay and at its rate (`SystemSettings::key_repeat_delay` and `key_repeat_interval`, new:
  Windows' keyboard settings, GNOME's through the desktop portal, 500 ms and 33 ms elsewhere);
  the web also reads the left stick now. `App::set_gamepad_tuning(GamepadTuning)` sets the
  app's own delay, interval and stick dead zone (0.5 by default), through
  `Host::set_gamepad_tuning`. `remedy_ui_core::input::GamepadKeys` is the shared state machine,
  and a platform bridge hands the shared core its pads through `PlatformHooks::gamepads`.
- **Every controller on Windows, and the real keyboard repeat on any Linux desktop.**
  Windows now also reads PlayStation, Switch Pro and generic HID gamepads through
  Windows.Gaming.Input (`RawGameController`), in the slots after XInput's four: A and B are
  the south and east face buttons by the driver's labels (Nintendo's letters swapped to their
  position), or by the vendor's HID layout when it labels none; the first hat is the d-pad
  and the first two axes the stick, an axis counting only once it has been near its center
  (so a resting pedal or throttle holds nothing). Xbox-class pads stay XInput's and are not
  reported twice. Linux reads the keyboard repeat from the Wayland compositor
  (`wl_keyboard.repeat_info`), else the X server (XKB), then GNOME's settings, then KDE's
  `kcminputrc` (Plasma's 600 ms and 25 a second where it sets none); 500 ms and 33 ms only
  when none of them answers.
- **Images from addresses** in `media-image`: `Source::Url(String)` fetches the image off
  the UI thread. Elements showing the same address share one fetch, cancelled when they all
  go. The bytes stay in a bounded memory cache (64 MiB). Natively they are also kept on
  disk in the app's cache folder (256 MiB, least recently used dropped first; `remedy_ui::run`
  sets it, `set_cache_dir` changes it), following `Cache-Control` (`max-age`, `no-cache`,
  `no-store`) and revalidated with `ETag` and `Last-Modified`. In a page the browser's
  HTTP cache does that. The fetch goes through `services-net` (feature `http`, on by
  default): natively ureq with rustls and the platform's certificates, refusing plain `http`
  beyond the loopback interface; in a page `fetch` with an `AbortController`. An app can use its own client by implementing the `Fetch` trait and
  installing it with `set_fetcher`. A failed fetch is `DecodeError::Network`.
- **`image_ext` and `ImageOptions`** in `media-image`: the app's own `placeholder` while
  loading, a `fallback` built when the image cannot be shown (Portal's letter tile) that sizes
  the element when nothing else does, and `on_state`, whose `Sized` and `Ready` carry the
  image's real size, for framing wide or square art.
- In a browser page an image from another site is fetched with CORS. When its server does not
  allow that, the engine tries once more through the app's own proxy if `set_web_proxy`
  names one (`/image-proxy?url=` plus the encoded address). Otherwise the load fails with a
  reason that says so and the element shows its fallback. The engine does not lay a DOM
  `<img>` over the canvas, because that image could not be clipped, rounded, layered under
  popups, faded or hit-tested with the rest of the UI.
- **The router survives a reload and opens links elsewhere**: in a browser page each history
  entry carries the router's entries (routes and scroll positions) in `history.state`,
  written again on `pagehide`, so after a reload (`App::reload` too) the router has every
  entry back in its place and back and forward land where they did, scrolled as they were
  (`web::history::entries`; `write` takes the list, `listen` a `hiding` callback). A middle
  or Ctrl (Cmd) click on a `link_to` link, drawn or on the mirror's `<a href>`, opens the
  route in a new tab; on the desktop `Router::open_windows(spec, build)` opens it in a new
  window with its own router at that route, and without it the click navigates in place
  (`Router::open_elsewhere` does the same from code). In a page the mouse's back and forward
  buttons now go through the router, and the bridge cancels the browser's own move on their
  release, so each press moves one entry. Tested in headless Firefox and on the headless
  host.
- **Text in at most n lines (CSS `line-clamp`).** `El::max_lines(n)`, `Style::max_lines(n)`
  and `StylePatch::max_lines(n)` for style sheets, and `ParagraphOptions::max_lines(n)` in
  `remedy-ui-text`: text that would take more lines ends the last one in "…", cut at the last
  grapheme boundary that fits as the shaper measures it (letter spacing, every alignment and
  right-to-left text included; the "…" follows the text in logical order, so it lands on the
  line's visual end either way). Screen readers, copying and searching get the whole text;
  `widgets::full_text_tooltip(&el)` shows it on hover. `El::truncate()` is now `max_lines(1)`,
  so a hard line break in truncated text ends its first line in "…" too. A long text is laid
  out only as far as its first lines reach (growing starts of it), so clamping 50,000
  characters to 3 lines takes about 1 ms instead of 37 ms (release build).
- **Text transforms (CSS `text-transform`).** `TextTransform::{None, Upper, Lower,
  Capitalize}` on `TextStyle::transform`, `TextStylePatch::transform(..)` for spans,
  `El::text_transform(..)`, and `Style::text_transform` / `StylePatch::text_transform` for
  style sheets (inherited, as in CSS). The text is cased at shaping time by the window's
  locale (Turkish and Azerbaijani dotted İ and dotless ı, German ß as SS in capitals and Ss in
  title case, Greek final sigma, Greek capitals without accents or breathings as ICU's Greek
  upper case (dialytika kept, and added where a dropped accent broke a diphthong: άι → ΑΪ),
  Dutch "IJsland", the dž lj nj dz title forms); the paragraph's offsets (hit
  tests, carets, selections, lines, glyph clusters) stay those of the text as written, so
  selection, copying and screen readers get the original. The player's "Up next" label uses
  it instead of upper-casing its string in code.
- **Input purposes.** `TextField::purpose(InputPurpose)` (on `text_input`, `secret_input`
  and the forms' fields; `search` sets `Search`, `number_input` `Digits` or `Decimal`) tells
  keyboards, input methods and password managers what a field holds: text, digits, a
  decimal, a URL, an email address, a search, a username, the current or a new password, or
  a one-time code. `TextInputState::purpose` carries it to every bridge. On the web, one-line
  fields now edit in a hidden `<input>` carrying `type`, `inputmode`, `autocomplete` and
  `enterkeyhint`, so password managers fill the username and current password; on Android it
  sets `EditorInfo.inputType` and `imeOptions`; on Windows the touch keyboard's input scope
  through TSF; on Linux winit's password purpose.
- **Pointer capabilities.** `Ui::pointer_caps()` returns a `Signal<PointerCaps>` (`hover`,
  `fine`): the web's `(hover: hover)` and `(pointer: fine)` media queries, followed live;
  natively the pointer last used (mouse, finger or pen), so a convertible switching modes
  updates it. `SystemSettings::pointer` carries what a platform reports.

- **Tray menus with check marks, submenus and a bold default**, as Portal's launcher has
  (Server submenu; Allow TVs, GPU encode and Start with Windows checked; Open Portal bold):
  `TrayItem::Check { id, label, enabled, checked }`, `TrayItem::Submenu { label, items }` and
  `TrayItem::Item`'s `default`, with `TrayItem::item`, `check`, `submenu`, `chosen_id` and
  `label`. Windows builds them as native menus (`MF_CHECKED`, `MF_POPUP`,
  `SetMenuDefaultItem`); Linux's StatusNotifierItem sends dbusmenu `toggle-type` checkmark
  entries and submenus (and answers `GetLayout` for a submenu); the X11 tray's menu draws the
  mark, the default in bold and a submenu's entries indented under it; macOS uses `setState`
  and `setSubmenu` (macOS menus have no default item). The headless host records them.
- **Notification urgency**: `Notification::urgency(Urgency::Warning)` (`Info`, the default,
  `Warning`, `Error`). Linux sends the spec's urgency (critical for errors) with the stock
  `dialog-warning` or `dialog-error` icon when the app gives no picture; Windows raises the
  toast's priority, and an error is Windows 11's urgent toast; macOS asks for time-sensitive
  delivery (macOS 12 and later); Android files it as `CATEGORY_ERROR`; a browser keeps it until
  dismissed (`requireInteraction`).
- **Autostart from the Windows Run key** in `services-desktop`:
  `autostart::Entry::windows_run_key(true)` starts the app from its value under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`autostart::RUN_KEY`) rather than a
  Startup-folder shortcut, as Portal does. Either way, a Run value already there (an
  installer's) reads as enabled and is adopted rather than doubled with a shortcut, and turning
  autostart on in one place removes the other, so the app never starts twice.
  `enabled_at` and `set_at` take the folder and Run key to use (tests use their own).
- **The installer's "Start when I sign in" choice**: `[windows] autostart_args` in
  `remedy.toml` makes `cargo remedy package` add an unchecked task that writes that Run value
  (removed on uninstall) and no Startup shortcut beside it, as Portal's installer does.

- **Landmarks and the current item** in `a11y`: `Role::{Navigation, Main, Banner, Region,
  Search, Article, ContentInfo, Complementary}` and `Semantics::current(Current::{Page, Step,
  Location, Date, Time, True})`, mapped to AccessKit's roles and `aria_current` on every
  platform and to `role=` and `aria-current` in the web bridge's ARIA mirror; screen readers
  hear "current page". The nav rail's and bottom bar's chosen item is `Current::Page`.
- **`remedy-ui-services-net`, an HTTP client for native apps and browser pages** (facade
  feature `net`, `remedy_ui::net`, in `full`). `Http::new(base)` with default headers, a
  timeout and natively an optional `CookieJar`; `Request::get/post/put/delete` with headers,
  JSON, raw or `Multipart` bodies, a per-request timeout and `keepalive()` for a last save
  that must finish while the page or app closes (`fetch` keepalive in a page; natively
  `finish_keepalive`, which `remedy_ui::run` calls on the way out). `Http::send` and
  `send_json::<T>` never block; a status outside 200-299 is `NetError::Http(HttpError {
  status, body, detail })`, `detail` read from a JSON body's `detail` field.
  `Http::resource` is a reactive `Resource` whose fetch is a request: a new key aborts the
  old one (`AbortController` in a page). Natively ureq on rustls with the platform verifier
  (the updater's stack, no new crates), refusing plain `http` beyond loopback; in a page,
  `fetch` with same-origin cookies. Tested against a loopback server natively and in
  headless Firefox (`tools/web-test.sh`).
- **`Resource::with_reply`** in `reactive`: a resource whose fetch answers later through a
  `Reply` sent from any thread, instead of blocking a worker, which is how fetches run in a
  browser page. `Resource::with_executor` is built on it.

- **Routes and deep links** (`remedy_ui::router`, feature `widgets`), for Portal's
  `#/home`, `#/browse/<path>` and `#/settings/<id>`: a `Router` holds the route (a signal of
  `Route`: path, decoded segments, query, `matches("/settings/:id")` and `"/browse/*path"`)
  with `push`, `replace`, `back` and `forward`, titles the window after each route
  (`set_title`; `document.title` in a page), and keeps each entry's scroll position
  (`remember_scroll`). `Router::view` builds the route's page, rebuilt on each change; Alt+Left
  and Alt+Right, the system back key (Android's back) and the mouse's back and forward buttons
  move through the history, and a `NavStack` inside a page pops its own pages first. In a
  browser page `Router::for_window` keeps the route in the address's fragment through the
  History API (read at load, so a deep link opens its page; the browser's back and forward and
  a typed address route too). On the desktop `Router::follow_links(app, &["portal"])` opens
  links in the app's scheme, also from a second launch. `Router::link_to` is a link whose
  `Semantics::url` (new, in `a11y`; `ReaderNode::url`) makes the web ARIA mirror an
  `<a href="#/…">`, so middle and Ctrl clicks open a new tab. `App::reload` reloads the page,
  or natively rebuilds every `Router::view`. `web::history` exposes the page's history.
- **Fluid poster grids** in `widgets-data`, as Portal's library: `Tiles::fluid(min_width,
  aspect, extra_height, draw)` fills the width as CSS `repeat(auto-fill, minmax(min, 1fr))`
  does (`GridGeometry::fluid`), recomputed as the width changes; `grid_view_with(.., GridOptions
  { own_scroll, interactive_tiles }, ..)` puts the grid in the page's scroll (virtual rows
  follow the window through any scroll around it) and keeps a card's buttons (Play, Details,
  Watchlist, Bookmark, Info) for the keyboard and screen readers: Enter moves into the
  cursor's card, the arrow keys between its buttons, Escape back. `grid_view` is unchanged.
  The 2,000-poster scene (`widgets-data/tests/poster_grid.rs`) holds the 8 ms frame budget.
- **Repeated grid tracks** in `layout`: `Track::Repeat(Repeat::AutoFill | AutoFit |
  Count(n), tracks)`, as CSS `repeat()`, through taffy's own.
- `El::scroll_rect_into_view(rect)` shows part of an element through the scroll containers
  around it, and `El::focus_step(forward)` moves focus between the focusable elements inside
  one, wrapping.
- **The player's keys from anywhere in the window** in `media-playback`, as Portal's page
  hears them page-wide: `Player::keys_from(&ui.root())` routes the keys nothing focused took
  to the player under its own `KeyScheme` (Classic or Arrows; in remote mode to the device),
  except that a focused text field keeps every key, a focused slider its own, a focused
  button Space and Enter, and nothing reaches the player while a menu or dialog has focus or
  is open; keys with Ctrl, Alt or the system key held never do. It acts only while the
  player shows (a `player` widget or `player_picture` of it is seen, compact and remote
  included), as Portal's keys only while its dock is open, so the app need not switch it.
  `Player::handle_key` applies the same key map to one key and says whether it took it; the
  `player` widget uses it too, so there is one key map. Each key either of them hears wakes the
  full-screen controls, as a key inside the player does (Portal's `wake()`).
- **Going compact closes the player's menus** in `media-playback`, as Portal's mini player
  does: `Player::set_compact(true)` closes the captions menu and any menu the app opened
  anchored to the player's buttons (the cast menu from `on_cast`). Full screen leaves them
  open, as Portal's page does. `widgets-core`'s new `close_menus_in(&el)` closes every open
  menu opened from `el` or from inside it, without moving focus.
- **Caption cue settings** in `media-playback`: WebVTT's `line` (a percentage or a line
  number, with its alignment: `line:50%,center`), `position` (with its anchor), `size`,
  `align` and `vertical`, SRT's `{\anN}`, and ASS/SSA's `\anN` with its styles' alignment and
  margins in the script's `PlayResX` by `PlayResY` (MarginV above a bottom line) are read into
  `Cue::settings` (`CueSettings`), from files and from Matroska's and MP4's embedded tracks
  (a Matroska ASS track's styles from its codec private data). While any cue showing has
  settings, the `player` widget lays every cue showing out by WebVTT's rules on the
  letterboxed picture (its video viewport): cues are moved apart where they meet (lines
  stepped away for snapped cues, a percentage cue past the cues it meets the way its line
  alignment points, so two ASS lines of one alignment stack as ASS stacks them) and kept
  above the bar; `vertical` cues run down the picture as CSS's `text-orientation: mixed`
  sets them, CJK, kana and Hangul upright one under another and Latin runs turned to read
  downward. Cues with no settings stay centred lines at the foot, above the bar in full screen.
  `Player::caption_cues` gives the cues showing with their settings. `Cue` has a new
  `settings` field (`..Default::default()` in literals).

- **Portal's full-screen overlay** in `media-playback`. In full screen the `player`
  widget's bar floats over the foot of the picture on a gradient, the title the app gives
  (`Player::set_title(Some(..))`) over its head, and both fade 2.6 s after the last pointer,
  touch or key activity; they stay while paused or busy, while the app's status shows, while
  scrubbing, with the captions menu open, under the pointer, or with keyboard focus in the
  bar. The mouse pointer hides with them; captions sit above the bar while it shows;
  `Player::controls_shown` says which. Better than Portal's page: a faded bar stays in the
  accessibility tree and the tab order, so nothing is announced as it fades, and focus
  moving into it brings it back; a tap or press on the faded controls only brings them back
  (Portal's paused or pressed what could not be seen); a hold ending gives a whole 2.6 s
  before the fade; going full screen brings focus to the player when it is elsewhere, so
  its keys work; the gradient is the theme's background, so the theme's own colors read
  over it; and under reduced motion the controls show and hide without fading. The "Up
  next" card floats over the picture's end side above the bar, on a raised panel, as
  Portal's does: it does not fade or move with the bar, coming up shows the controls,
  under the pointer or with keyboard focus it holds them, and Tab reaches its buttons.
- **Captions are centred**, each line in its own box as a browser draws a cue (Portal's
  page): they were one box across the picture with the text at its start edge. Cue
  settings (WebVTT `align`, `position`, `line`; SRT and ASS `{\an}`) are still dropped by
  the parser, so every cue shows at the foot, centred.
- **Hiding the mouse pointer.** `El::cursor_hidden(true)` hides the pointer while it is over
  the element; the runner tells the platform through the new `Host::set_cursor_hidden`
  (a default no-op): winit's `set_cursor_visible` on Windows, macOS, X11 and Wayland
  (Android has no pointer), `cursor: none` on a page's window, recorded by the headless host
  (`HeadlessWindow::is_cursor_hidden`). `Ui::cursor_hidden` says what the window wants.
  Checked on real windows with a full-screen player: `GetCursorInfo` on Windows, XFixes'
  cursor image on X11 (WSLg's XWayland) (`remedy-ui/tests/real_cursor.rs`, run with
  `--ignored`: it takes the screen and the mouse), and the canvas's computed `cursor` in
  headless Firefox (`media-playback/tests/web_cursor.rs`, in `web-test.sh`). On Windows
  winit hides the pointer while it is over the window.
- The accessibility audit skips the contrast of text faded out entirely (opacity 0): there
  is nothing to read.
- **The player owns what Portal worked around** in `media-playback`.
  `Player::set_next_up_delay` and `set_next_up_lead` (with tracked `next_up_delay()` and
  `next_up_lead()`) change autoplay while it plays: a countdown running counts to the new
  length from when it began, `None` stops it, and at the end one starts, so the app no longer
  sets the delay to `None` and calls `play_next()` on Ended itself. `PlayerOptions::keep_awake`
  and `Player::set_keep_awake` hold the screen on while video plays here and is seen (not
  paused, ended, remote, unseen or sound only), let go on pause, end and drop; the hold is the
  system's with the new `keep-awake` feature (also in the facade), or the app's own through
  `Player::set_awake_hold` (tests use a fake). `RemoteStatus::reported_at(Instant)` and
  `age(Duration)` say when the TV reported: a playing device's position is moved on from then,
  at once and between reports. `Player::add_subtitles_stream` adds a track timed to the stream
  (subtitles a server cut to its stream); the player moves it onto the work's time, so it stays
  right across `replace_source` with a new origin. New message `playback-keep-awake` in all 11
  locales (the reason the system lists).
- **Keeping the screen on on Android and in a browser** in `services-desktop`:
  `power::inhibit(Inhibit::Display, ..)` sets the activity's `FLAG_KEEP_SCREEN_ON` through the
  Android bridge's Java (`MediaControls.keepScreenOn`; the dex is rebuilt) and takes the Screen
  Wake Lock (`navigator.wakeLock`) in a page, where it said `Unsupported` before; the browser
  lets go of the lock while the page is hidden, and a hold asks for it again when the page
  shows. Checked for real: `tools/android-keep-awake-check.sh` reads `FLAG_KEEP_SCREEN_ON`
  back from `dumpsys window` (set while a hold lives, cleared after the last), the web bridge's
  `tools/web-test.sh` runs `keep_awake_web` and media playback's `web_keep_awake` in headless
  Firefox, and on Linux the player's test serves a stand-in `org.freedesktop.ScreenSaver`
  under `dbus-run-session`.
- **Input and pictures for automation and end-to-end tests** in the facade:
  `Window::send_key`, `press_key`, `send_pointer` and `click_at` hand keys and pointer events to
  a live window as the platform would (focus, shortcuts and gestures as for real input, where
  harnesses called `Ui::key` after focusing by hand), and `Window::snapshot_png` (feature
  `devtools`) encodes the window's picture as PNG with straight alpha, reusing the devtools'
  `Snapshot::to_png`. Agents (`remedy-ui-automation`) still never send synthetic input.
- **Portal's control bar and mini player** in `media-playback`. The captions control
  does all Portal's CC does, without its problems: one button (not a toggle beside a 22 px
  arrow) that says what shows in words, "Off", "Auto · English" or "Loading…" (Portal showed
  on/off only, loading only by a pulse), and opens a menu built from the `menus` components:
  Off, Auto when the app listens (`Player::on_caption_pick`, called with a `CaptionPick`), the
  player's tracks, the app's choices not loaded yet (`Player::set_caption_choices(vec![
  CaptionChoice::new(id, label).detail("Hearing impaired · Best match")])`, details in
  words where Portal wrote "HI"), the app's note (`set_caption_note`), and the timing
  (Earlier and Later by 0.5 s, saying where it is now, "now 1 s later", and Reset), steps
  that keep the menu open (new `MenuItem::stays_open` in `widgets-core`). Each entry is a
  menu item with its mark for screen readers; the button names the state, says the timing
  when it is not in sync and whether the menu is open. `Player::set_captions_loading(true)`
  shows "Loading…" until the app shows the track; the glyph pulses as Portal's does, except
  under reduced motion. C turns captions off and back on as last picked. The pick carries to
  the next media (Off stays off, Auto is asked again, a track is picked again by its name)
  with its timing, where Portal forgot the choice and the timing each episode. The button
  shows whenever there is something to pick. `skip_buttons(true)` adds Back and
  Forward 10 seconds (new `Icon::Back10` and `Icon::Forward10` in `widgets-core`),
  `speed_button(false)` hides speed, `two_rows(true)` puts the seek bar above the buttons.
  `player_with(ui, &p, label, PlayerParts::default().end(vec![pip]).title(heading))` adds the
  app's controls after captions (where Portal's PiP is) and its title for the compact layout.
  `Player::set_compact(true)` (or `PlayerOptions::compact`) shows the mini player: the
  picture, play and pause, the time and the title, playback carrying on; it leaves full
  screen and theater mode, and coming back restores theater mode. `player_picture(ui, &p,
  label)` is the picture alone: the newest one shown takes the pictures and the player is
  seen while any of its pictures is, so moving the picture to a picture-in-picture or another
  window never pauses it. The widget uses it, so its root no longer reports visibility itself.

- **HLS on Android.** A `.m3u8` source plays through the crate's own HLS reader, as on
  Windows and Linux (it said `Unsupported` before): MediaCodec decodes the H.264, AAC and MP3
  streams (pictures on the GPU path as for files), and playlists and segments come over
  HTTP/1.1 on a socket of the crate's own (http), through Java's `HttpURLConnection` on the
  app's VM (https), or from disk. A Java fetch that waits too long is ended by a watchdog
  thread that disconnects it (12 s to the first byte, 2.5 s quiet, 60 s in all), as WinHTTP's is
  on Windows. `tests/hls.rs` passes on an Android 14 emulator, and
  `tools/android-hls-check.sh` plays the clip over https inside `app_process` (a real Java VM)
  from a local server with a self-signed certificate: answering at once, 5 s slow to answer,
  and stalling mid-segment (fetched again).
- **Media keys and the system's media controls.** The `player` widget answers the media keys
  (Play/Pause, Play, Pause, Stop, Next, Previous, Rewind and Fast-forward ±10 s, as Portal's
  TV page), and `Player::now_playing(Some(NowPlaying::new(title).subtitle(..).art(..)))`
  (feature `media-session`) shows what plays in Windows' SMTC or a browser's
  `navigator.mediaSession`, kept in step with the player's state, position, timeline and
  remote mode, its buttons coming back to the player (`desktop::media_session` for apps
  without the player). Linux (MPRIS), macOS and Android say `Unsupported` for now.
- **Retry after a failure, and the app's words on the picture**, as on Portal's page.
  `Player::on_retry(f)`: after playback fails here, Play, K, Space or a click on the picture
  (in either key scheme) calls `f` with the last position (film time on a timeline), and the
  failure ends "Press Play to try again."; the app answers with `replace_source` or fails
  again. Without a listener nothing changes. `Player::set_status(Some(StageStatus::new(text)
  .busy(true)))` says what the app is doing over the picture (Portal's resolve phases,
  "Preparing the video.", "The stream did not arrive."), announced politely; while busy a
  spinner shows, the seek bar is disabled, play and seeks wait, and `offer_cancel` shows the
  same Cancel as for skips. `Player::fail(message)` stops fetching and fails with the app's
  words (an alert, retried through `on_retry`). `Player::play()` while the player is still
  opening now plays once it opens (it was dropped, so a just-picked video under reduced
  motion did not start).

- **Scrubbing, as on Portal's page**: pressing or dragging the player's seek bar (mouse, pen
  or touch) holds the thumb, the time and the bar's value at the pointer
  (`Player::scrubbing()`) and seeks once on release; a cancelled pointer goes back. Keys on
  the bar still seek at once. On a TV and on a timeline only the release seeks. A tip over
  the bar shows the time under the pointer (film time on a timeline). A big Play glyph shows
  over a paused picture; unmuting at volume 0 sets half; while casting the volume slider is
  "TV volume" and the mute button "Mute the TV". `Player::volume_known()`: a TV's volume is
  unknown until it reports one, and the slider and volume keys wait; volume sends to a TV
  wait until it rests 300 ms.

- **A hold for a new source** (`Player::hold_for_source(at)`), for a quality or sound
  track switch where the app's server replaces the stream, as on Portal's page: skipping
  without a seek (paused, the bar disabled, ±10 presses adding up from `at`), "Preparing the
  video." over the picture, ended by `replace_source` or `cancel_skip` (which plays the old
  stream on from where it was). Skipping, holding and remote mode now leave the old engine's
  decoder alone, so a stream is not fetched meanwhile (an HLS playlist the server rewrites no
  longer fails the player); it fetches again when they end. **An empty player**
  (`Player::empty`, `Player::empty_platform`) has no source: put it in remote mode at once
  (a cast already running when the page opens) or give it one later with `replace_source` or
  `start_next`.

- **A next made later** (`NextUp::later(title)`), for an app whose server makes the next
  episode's stream only when it is due, as Portal's does. At the end (after the countdown, at
  once with a zero `next_up_delay`), on Play now, Shift+N (N) or `play_next`, the player asks
  `Player::on_next_needed`, pauses, and shows "Starting <title>" over the picture (with the
  app's `next_status` detail, announced as an alert; the bar disabled, play and seeks doing
  nothing); the app answers with `start_next(source, timeline)` (volume, speed, the embedded
  caption choice and delay carry over), `next_failed(message)` (shown; the current media
  stays usable and Play now tries again) or `cancel_next()`. Never asked while remote. A TV
  that starts its next by itself says so with `RemoteStatus::starting_next(title)`: the
  casting stage reads "Starting <title> on <device>", the bar waits and the time is blank,
  and `Player::set_remote_poster` changes the poster without leaving remote mode.
  `Player::offer_cancel(true)` shows a Cancel button under the spinner in the middle of the
  picture while the next starts or a skip runs (as Portal's page does when the add-on says
  its work may be stopped); pressing it calls `Player::on_cancel`, disables it and says
  "Canceling." until the app ends the work.

- **The "Up next" card can show before the end** (`PlayerOptions::next_up_lead`), as on
  Portal's page: the last N seconds of media over a minute long, in film time on a timeline;
  Cancel puts it away for that next, and while casting no card shows (the TV moves on by
  itself). A zero `next_up_delay` plays the next at once at the end, also under reduced
  motion. The card's title and countdown are now announced politely. The default is unchanged.

- **A player timeline for streams that hold part of a film** (`Timeline`,
  `Player::set_timeline`, `PlayerOptions::timeline`, `NextUp::timeline`). With an origin (the
  film's time at the stream's 0) and the film's length, position, duration, seeks, buffered
  ranges, the seek bar, the time and the caption timing of tracks the app adds are in film
  time. A seek outside what the stream holds goes to `Player::on_seek_outside` while the
  widget shows "Skipping to …" with the bar disabled and ±10 presses adding up;
  `Player::replace_source` hands over the new stream (volume, speed, captions and remote mode
  kept) and `Player::cancel_skip` gives up. Without a timeline nothing changes.
- **A casting TV's position moves on between reports** while it plays, for at most 15
  seconds and never past the end, as on Portal's page.

- **The player can answer to streaming-site keys** (`KeyScheme`, `PlayerOptions::keys`).
  `KeyScheme::Arrows` makes Left and Right skip 10 seconds, Up and Down change the volume by
  5% and N play next anywhere in the player (focused sliders and text fields keep their own
  keys); `KeyScheme::Classic`, the default, is unchanged. Double-clicking the picture asks for
  full screen or leaves it (with `Arrows`, a single click plays and pauses after 220 ms), and while casting the full-screen and theater buttons, F, T and
  the double click only leave a mode casting started in. With `Arrows`, a click on a control hands the
  keys back to the player, as in Portal.
- **`menu_press_through`** (`widgets-core`): a menu whose closing press also reaches what is
  under it (a player's picture plays or pauses).
- **Casting**: the stage centers "Playing on" and the device's name over the app's poster under a
  dark scrim; the speed button is hidden while remote; `RemoteStatus::new` with `length`,
  `volume` and `muted`; `Player::remote_status_sender` (a `Send` handle) delivers status news
  from any thread; and a poll from before a seek landed no longer pulls the seek bar back.
- **The seek bar shows what a stream has downloaded on more platforms** (`Decoder::buffered`,
  `Player::buffered`). GStreamer keeps a progressive stream's bytes and is asked in percent
  when it has no answer in time (before, a stream reported nothing). Media Foundation resolves
  a URL to a byte stream, reads through it, and reports the byte ranges it has cached, placed
  in time in proportion to the stream's length. MediaCodec reports how far ahead its extractor
  has cached (an estimate from the bitrate, kept at its furthest since the last seek), and
  streams URLs from threads attached to the app's Java VM, which the NDK's HTTP source needs:
  before, a URL failed to open on Android; with no VM it now says `Unsupported`. In a browser a
  URL is fetched a chunk at a time: the page opens it once its movie box is in, samples still
  downloading wait, and what has arrived is reported. AVFoundation still shows only what is
  decoded ahead. `remedy-ui-media-playback/tools/slow-serve.py` serves a file slowly for
  the browser test, and `tools/web-test.sh` starts it.
- **GPU windows present only what changed, on unmodified wgpu.** On D3D12 and Vulkan a window
  presents through a swapchain of RemedyUI's own on wgpu's device: its images keep what they
  showed, each present copies in only what changed since that image was shown and tells the
  system only those rectangles (DXGI dirty rectangles; `VK_KHR_incremental_present` where the
  device has it, which the Vulkan device is now opened with). Measured on an RTX 3080 against
  the earlier patched wgpu: about 10% less time a frame on Vulkan, level or better on D3D12.
  `present_cost` (run by hand) measures it.
- **The rest of the desktop services** (`remedy-ui-services-desktop`, `remedy_ui::desktop`
  behind the new `desktop` feature):
  - **App badges** in the host contract (`Badge::Count`/`Badge::Dot`, `Host::set_badge`,
    `App::set_badge`): a taskbar overlay icon on Windows (`ITaskbarList3`, drawn by
    `Badge::image`), the Dock tile's label on macOS, the launcher entry API on Linux (read by
    KDE, Dash to Dock, Plank; `AppConfig::app_id` names the desktop entry), and the Badging
    API for installed web apps. The headless host records it (`HeadlessHost::badge`).
  - **URL schemes** (`desktop::scheme`): `register`, `unregister`, `is_registered` and
    `urls`. A URL protocol under `HKCU\Software\Classes` on Windows; `x-scheme-handler/…` in
    the app's desktop entry and `mimeapps.list` on Linux; the bundle's `CFBundleURLTypes` on
    macOS, which `cargo remedy package` now writes from `remedy.toml`'s `[app] url_schemes`.
    `App::on_url` hears the launch's link and, with single instance, every later one through
    the existing hand-off; on macOS the bridge turns the "get URL" Apple event into the same
    hand-off.
  - **Jump lists and recent files** (`desktop::jump`): `set_tasks` (Windows jump list Tasks,
    a Linux desktop entry's actions), `add_recent` and `clear_recent`
    (`SHAddToRecentDocs`/`IApplicationDestinations`, `recently-used.xbel` edited in place,
    macOS's Open Recent list). Dock menu tasks on macOS say `Unsupported`.
  - **Power** (`desktop::power`): `on_battery`, `watch` (sleeping, resumed, power source
    changes) and `inhibit` (keep the system, or the screen too, awake while a guard lives).
    UPower, logind and the session's screen saver on Linux; power requests and callback
    notifications on Windows; IOKit power sources, assertions and system power messages on
    macOS. `App::on_power` brings the events to the UI thread.
  - **Notifications on macOS** through the User Notifications framework (buttons, a picture
    attached as a thumbnail, presses and dismissals back to `App::on_notification`); it needs
    the app in a bundle and says `Unsupported` otherwise.
  - What a platform cannot do says `DesktopError::Unsupported` (new), and a bad scheme
    `DesktopError::Invalid` (new).

- **Reference-shape tests for Arabic, Hebrew and Chinese** (`remedy-ui-text`): fixed
  paragraphs shape to HarfBuzz's glyph ids, clusters, advances and mark offsets, their runs
  come out in the order GNU FriBidi's levels give, and they wrap where ICU4C allows. The
  fixtures are small OFL Noto subsets, written with their references by
  `tools/shape_references.py`. `GlyphRunInfo` gains `advances` and `clusters`, each glyph's
  advance and the byte offset where its cluster starts.
- **A queue for next-up in the media player**: `Player::set_queue`, `enqueue` and `queue`
  hold what plays after the current media, in order. At each end the first counts down and
  plays in the same player, taken off the queue as it starts, until the queue is empty;
  the widget's "Up next" card shows each in turn. `set_next_up` now sets the queue to the
  one given (or empties it), and `next_up` is the queue's first.
- **Captions inside Matroska and WebM files on every native platform**: SubRip
  (`S_TEXT/UTF8`), ASS/SSA (`S_TEXT/ASS`, `S_TEXT/SSA`) and WebVTT (`S_TEXT/WEBVTT`, WebM's
  `D_WEBVTT/SUBTITLES` and `D_WEBVTT/CAPTIONS`) tracks, with their language or name, are read
  from the file by the media crate's own Matroska reader and show in the player's captions
  menu on Windows, macOS, Android and Linux (in place of GStreamer's late copy). Only the
  header elements, the cue index and the subtitle blocks are read; a file without an index
  (written to a pipe) is walked cluster by cluster, skipping the pictures and sound unread.
  Every size is checked against its parent and the file, and a damaged file shows no
  embedded captions rather than wrong ones. Bitmap subtitles (PGS, VobSub, DVB) are not
  read, nor text tracks compressed with zlib or encrypted (header stripping is undone).
- **Captions inside MP4 files on every platform**: MPEG-4 timed-text (`tx3g`) tracks, with
  their language, are read from the file by the media crate's own MP4 reader (only the movie
  box and the cue samples are read) and show in the player's captions menu where the
  platform's decoder hands out none (Media Foundation, AVFoundation, MediaCodec).
- **Media playback runs on Android**: the whole playback suite passes on an Android 14
  emulator (MediaCodec and AAudio).
- **Playback speed in the media player, with the pitch kept**: `Player::set_speed` (0.25× to
  4×, `MIN_SPEED`/`MAX_SPEED`; not-a-number is 1×), `Player::speed`, `step_speed` and `SPEEDS`.
  Sound goes through a pitch-preserving WSOLA time stretcher of the crate's own (no new
  dependency), and pictures follow the same clock, on the sound device or the wall. The
  widget gains a speed button (in all 11 languages) and Shift+> / Shift+<. The speed carries
  over to what plays next. At any speed the sound plays to the very end of the media.
- **A start-up self-test frame and a present watchdog for the GPU** (`remedy_ui_engine::render_gpu::health`).
  Each rung of the backend ladder draws a small reference scene that must match the CPU
  renderer before it is used (`LadderOptions::self_test`, on by default), or the ladder moves
  down. Every present is watched from a thread: one running past `PRESENT_HANG` (3 s) marks
  the backend hung at once and lets the device go, and recovery walks the ladder past it.
  Verdicts (`health::Verdict`) are remembered per adapter, driver and backend in the app's
  data folder (`health::remember_in`, set by the runner), so the test runs once per driver and
  a backend that hung is skipped from the next start.
- **Next-up in the media player**: `Player::set_next_up(Some(NextUp::new(source, title)))`
  sets what plays after the end. At the end a countdown runs (`PlayerOptions::next_up_delay`,
  `NEXT_UP_DELAY` = 5 s; `None` waits for the person; no countdown under reduced motion),
  then the next plays in the same player, every signal about the media starting over and its
  volume, picture and visibility carried over. `Player::countdown`, `cancel_countdown` and
  `play_next`. The `player` widget shows "Up next: …" with the countdown, Play now and Cancel,
  in every shipped language; Shift+N plays it.
- **Buffered ranges on the player's seek bar**: `Player::buffered()` (a signal of time ranges)
  holds what can play without waiting: all of a local file; for a stream, what has arrived
  where the decoder says (`Decoder::buffered`, a new provided method; GStreamer answers its
  buffering query) joined with what the player has decoded ahead. The seek bar draws them
  in a light tone behind the played part. `merge_ranges` sorts and joins ranges.
- **Mipmaps for images drawn scaled down**, on both renderers alike: an image drawn smoothly
  at half its size or less is drawn from a halved copy (built once in the shared painter,
  freed with the image), so it no longer shimmers, and only the level drawn is uploaded to
  the GPU (a 1024² image shown at 64² uploads 16 KB, not 4 MB). Pixel art (nearest sampling)
  is untouched.
- **Colour-matrix filters** on any element and in display lists, on both renderers with
  matching results: `Style::saturate`, `hue_rotate`, `grayscale`, `sepia`, `brightness`,
  `contrast`, `invert` (the CSS filter functions) and `Style::color_matrix` (SVG
  `feColorMatrix`), chained into one matrix (`StylePatch::color_matrix`,
  `ResolvedStyle::color_matrix`); `Filter::ColorMatrix` and `ColorMatrix` (in
  `remedy_ui_core`, re-exported by `remedy_ui_engine::paint`: presets, `then`, `limited`, `apply`,
  `apply_premultiplied`). vello runs no colour matrices, so RemedyUI draws the group into a
  picture of its own and runs the matrix itself (unpremultiply, matrix, clamp, premultiply),
  on the CPU and in a GPU pass; it works inside display lists and on layers the compositor
  filters. Bounded for untrusted themes: finite entries within `MAX_COLOR_MATRIX_ENTRY`, at
  most `MAX_FILTER_MATRIX_DEPTH` nested and `MAX_FILTER_MATRIX_GROUPS` per raster.
  `DisplayList::bounds_of` gives the bounds of a run of items.
- **Blur, shadows and frosted glass on any element**, on both renderers with matching results
  (within two levels): `Style::shadow` (CSS `box-shadow`, a `Shadow` value),
  `Style::blur` (`filter: blur()`), `Style::drop_shadow` (`filter: drop-shadow()`, a shadow
  of the shape of everything the element draws, text and icons included) and
  `Style::backdrop_blur` (`backdrop-filter: blur()`: the element gets a compositor layer and
  the compositor blurs every layer below it, back to its backdrop root), with the same on
  `StylePatch` and `ResolvedStyle`. Display lists gain `Item::PushFilter(Filter)` /
  `Item::PopFilter` (`Filter::Blur`, `Filter::DropShadow`; `DisplayList::push_filter`,
  `pop_filter`, `has_filters`, `Filter::outset`) and `Item::Backdrop`; layers gain
  `Layer::backdrop` (`Backdrop`, `Layer::with_backdrop`) and the composite
  `CompositeOp::Backdrop` (`CompositeOp::backdrop_root`, `backdrop_reach`). Drawn through
  vello's filter layers, so tiles stay seamless and both renderers blur alike.
  `examples/glass_and_shadows` shows all four over a Prism aurora. A filter takes children
  that are compositor layers of their own: the element becomes a layer with
  `Layer::filters`, composited through `CompositeOp::PushFilter` / `PopFilter`. Glass fades
  with its element's opacity, and scroll containers can be glass.
- **Eight more built-in Prism effects** (38 in all): `shimmer` (the sweep of light over a
  loading placeholder), `mesh_gradient` (drifting pools of colour for backdrops), `confetti`,
  `smoke`, `galaxy`, `code_rain`, `frost` (ice creeping in from the edges, by `amount`) and
  `retro_grid`. All fit `Limits::untrusted`, have golden images, and match on the GPU kernel.
- **Filters are bounded**: a filter's blur is at most `MAX_FILTER_STD_DEV` (64) device pixels
  and a drop shadow's offset at most `MAX_FILTER_OFFSET` (2048) on each axis
  (`Filter::limited`), wherever a renderer or compositor draws one, so a theme asking for a
  blur of a million pixels, infinity or NaN gets the bound and no huge buffers (tested on
  both renderers).
- **Effect tools for people and agents**: `cargo remedy rfx check <file or name>
  [--untrusted]` (each problem under its line, or the parameters and each pass's cost),
  `rfx render … --png <file>` (a frame on the CPU reference renderer, with sizes, time and
  parameter values) and `rfx library`; the same as the MCP tools `rfx_check`, `rfx_render`
  (a PNG image) and `rfx_library`, from the new `effects` group of `remedy-tools`.
- **Prism effects polished and cheaper**: effects that do not move (`Effect::animated` false:
  paper, frost) are drawn once per size and parameter change and ask for no frames.
  `starfield` draws its soft dust band at a quarter of the resolution (cost 268 to 184, at
  most a level of difference) and `heat_shimmer` its air at half (148 to 62, the same
  picture). `plasma` has a softer palette whose colours drift over time, and `fog` is
  denser by default with a haze above its banks. `lightning` forks, stays unbroken where
  it runs sideways (its core is measured across the bolt, not only sideways), tapers at
  its tip instead of stopping at a line, strikes twice down the same channel and lights
  the sky more; its still frame (reduced motion, paused) shows a strike (cost 33 to 127,
  for the picture). `film_grain` is soft clumps of any size, mostly faint, instead of
  square cells (26 to 56). The golden-image test draws an effect that shows nothing at its
  time at its still moment instead, and fails on a blank picture: lightning's had been
  blank. The compiler turns `pow(x, n)` for a whole `n` from 2 to 8 into
  multiplies (the same pixels, cheaper than `pow`), and a multiply used only by an add
  into one `fma`, in every effect, people's own included: `ripples` costs 114 instead of
  145, and most effects 3 to 10% less with identical pixels. `crystal` marches in the
  gem's own turning space (390 to 241) and has a smooth outline (a grazing ray covers
  part of its pixel; 301 with it), `orb` too, with four-sample normals (2279 to
  2058), and `volumetric_clouds` probes its light with one octave less (548 to 482); each
  within a few levels of before, on a handful of edge pixels.
- **Prism's CPU interpreter is faster with the same pixels** (every golden image unchanged,
  noise checked bit for bit against the old code): instructions read their operands in
  place instead of copying them (registers are boxed and swapped), each common operation
  has its own loop, gradient noise shares the hashes of a cell's corners (14 per 3D noise
  instead of 24) and picks its gradient from a table instead of a branch the random hash
  mispredicted. Twelve of the costliest effects at 640x400 on four cores: 1064 to about
  610 ms in all; `orb` 520 to 188, `crystal` 89 to about 45. The GPU kernel picks noise
  gradients with selects instead of a `switch`, so neighbouring pixels no longer diverge
  (not measured on a hardware GPU).
- **Prism in `.rui` markup**: `remedy_ui::effects::register_markup` adds the `effect`
  element (`effect(name: "fire", param: "intensity", value: $heat) { … }`): a built-in
  effect, one parameter driven by a number signal, children drawn over it
  (`markup_element`, `MARKUP_PARAMS` for build-time markup).
- **Prism diagnostics**: "did you mean" for a misspelled function, name, parameter, pass or
  type; an effect over its cost budget is reported at its costliest pass with the passes that
  cost most; particle and pass-count limits are reported where they are written.
  `CompileError::report(source)` and `Diagnostic::render(source)` draw each problem under its
  line with a caret.
- **Per-effect GPU timing and a GPU quality ladder** for Prism: `GpuEffect::take_gpu_time`
  samples an effect's GPU time every eighth frame with timestamp queries, without waiting
  for the GPU; the effect element steps down to half, then a quarter resolution (at most
  30 fps) when it stays over `EffectView::set_gpu_budget` (2 ms by default), and climbs back.
  `EffectStats::gpu_time`.
- `GpuCompositor::read_surface` (a picture of what a GPU window shows),
  `GpuCompositor::last_composited`, and `FramePlan::redraw_rects` (the rectangles a renderer
  that keeps its frame draws again; both compositors use it).

- **Prism, the effects system** (`remedy-ui-effects`, `remedy-ui-media-effects`, the
  `effects` feature, `remedy_ui::effects`; in `full`): `.rfx`, a language for animated,
  procedural pictures (types float to mat4, functions, `if`, constant loops; passes at their
  own resolution, blur, bloom, stateless particles with trails, feedback through `last`; noise,
  colour, 2D and 3D signed-distance shapes, cameras and GGX lighting), compiled with
  optimizations (inlining, unrolling, folding, shared work, per-frame hoisting) against
  `Limits` (`Limits::untrusted` for themes and scripts) into programs for one fixed GPU kernel
  (`remedy_ui_engine::render_gpu::effects::GpuEffect`, GL 3.3 and WebGL2 included) and the CPU
  interpreter (`CpuEffect`), which match. `effect_view(ui, Instance)` draws one in an element
  under the ambient policy, with a still frame and a CPU quality ladder; parameters by name
  (`EffectView::set`). 30 built-in effects (`library`, `LIBRARY`): fire, embers, glow,
  light shafts, water, caustics, ripples, rain, snow, fog, clouds, volumetric clouds, aurora,
  starfield, nebula, fireflies, sparkles, bokeh, lightning, trails, bubbles, heat shimmer,
  paper, film grain, CRT overlay and screen, plasma, lava lamp, and raymarched 3D (orb,
  crystal). Reference: `docs/effects/rfx.md`; design: `docs/design/16-effects.md` and
  `17-3d.md`; `examples/effects_gallery`.
- **Ambient motion budgets** held by `tests/ambient_budget.rs` on both renderers (see
  `docs/design/09-performance-and-resources.md`). `CpuCompositor::present_frame` borrows the
  kept frame; `CpuCompositor::last_composited`.
- **The top 10 languages** (see `docs/I18N.md`): English, Spanish, Simplified Chinese,
  Hindi, Arabic, French, Brazilian Portuguese, Russian, Japanese, German and Bengali.
  Every word the engine shows itself (widget labels, menus, keyboard hints, the media player,
  the board editor, the customization pages, the agent prompts, the update strip, what screen
  readers hear) is a Fluent message in its crate's `i18n/<locale>.ftl`, compiled in as that
  crate's `STRINGS` (`remedy_ui_engine::view::strings`: `Strings`, `engine_strings!`, `add_messages`,
  `check`), following the window's locale live, with CLDR plurals, the locale's digits and
  isolated placeholders. Word structs gain `localized(locale)` (`BoardLabels`,
  `StepperLabels`, `spell::MenuLabels`, the update banner's `BannerText`). Windows lay out
  right to left from their locale (`App::set_direction`, `Ui::set_direction`,
  `WindowDirection`, `Ui::is_rtl`); directional icons and value controls mirror; RTL
  sideways scrolling (`Layer::scroll_origin`); `LayoutStyle::inset_physical`. Text fields
  move the caret visually through mixed-direction text. Bundled Noto faces for Arabic,
  Devanagari and Bengali, and on-demand Noto Sans SC and JP (`remedy-ui-fonts-cjk`), behind
  the default `script-fonts` feature. All translations are machine-assisted and await
  review by native speakers.

- **Ambient motion with a budget**: animated backgrounds and decoration that cost nothing
  while unseen. `AmbientPolicy` (`App::set_ambient_policy`, `Ui::set_ambient_policy`):
  `AmbientMode::{Full, Light, Off}`, frames a second focused (30) and in the background (10, or
  0 to pause), on battery or power saver (`power_saving_fps`, 15), and following reduced
  motion; minimized, hidden and covered windows never draw it. Painters animate with
  `PaintCx::ambient()` / `ambient_at(fps)` (`Option<AmbientTick { t, dt, light }>`: `None`
  draws a still frame) and get a compositor layer of their own; `PaintCx::request_frame_in`
  asks for one repaint later. `El::ambient_loop(AmbientLoop::{spin, sway, drift, pulse,
  breathe})` runs transform and opacity loops on the compositor with no UI-thread work
  (`Layer::ambient`, `Compositor::set_ambient`, `FramePlan::wake_in`). Painters asking for
  frames (`ambient`, `request_frame_in`, and now `request_next_frame`) keep no frames coming
  while their element is scrolled out, clipped away or its window hidden, and resume when it
  shows (`El::is_seen`, `El::resume_when`, `Ui::tick_interval(TickKind)`). `viz` tickers and
  the stage widgets follow the policy (`Ticker::ambient`, live tickers slow in the background
  and stop when hidden). `SystemSettings::power_saving` from Windows (`GetSystemPowerStatus`:
  on battery or battery saver) and Linux (a discharging battery or the low-power platform
  profile), read again when a window gains focus.
- **`Blend::Plus`**: additive blending, so glows, light pools and beams add up like light.
- **`remedy_ui::stage::fx`**: shader-free effects for scenes: `flicker`, `twinkle`,
  `breathe` and `noise1` curves, `value_noise`, `perlin` and `fbm`, `noise_image` (a seeded,
  tileable noise texture through a color ramp, made once and shared), `blur` (a cached
  three-pass box blur), `glow` and `light_cone` (additive gradients), `scroll_tiled` and
  `shimmer` (a cached texture moving with time).

- **Stage widgets for whole alternative presentations** (`remedy-ui-widgets-stage`, the
  `stage` feature, `remedy_ui::stage`; in `full`): the parts for scene-based, skeuomorphic and
  playful layouts, all themed from tokens, accessible, keyboard operable, still under reduced
  motion, animating only while seen and idle when nothing moves. `scene`: a stage of a design
  size scaled to its box (`Fit::Contain`, `Cover`, `Stretch`, whole-number pixel scaling) with
  art `Layer`s (behind or in front, optional pointer parallax) and children at named `Anchor`s
  that stay on their spot as the window resizes (`StageTransform` maps design to box).
  `sprite` and `pixel_art`: pixel art as code (`PixelArt`: a palette of `Ink`s and rows of
  characters) or `SpriteSheet` cells, crisp at whole-number scales, with named states chosen
  by a signal and frame animation. `orbit`: children on nested rings, optionally turning.
  `path_layout`: children along a `Route` (polyline or smooth curve), spread or at fractions,
  with the route drawn solid or dashed (`LineStyle`). `knob` and `tuner` (a line or arc dial
  of `Station`s whose needle snaps and glides), `fader` (ticks, a level meter beside it),
  `timeline` (items by time, virtualized, scrubbed by drag, wheel and keys, flowing as items
  arrive, asking for history near the oldest), `big_button` and `big_toggle` (round arcade,
  plate and switch-with-lamp looks; hold-to-talk through `held`), and `display_text` (LED or
  split-flap boards that stay real text, with a marquee). The theme sheet styles `knob`,
  `tuner`, `fader`, `big_button` (variants `accent`, `danger`, `ok`, `warn`), `display_text`
  (`led`, `split_flap`) and `display_flap`.
- **Missing system components, said plainly.** `MediaError::Missing(MissingDependency)`: which
  component is missing (GStreamer, a plugin set for a named element, a VA-API or NVIDIA driver,
  the screen-sharing portal, libpulse, an X server extension, Media Foundation on Windows N),
  what it is needed for, whether it is not installed or installed but unable to run here, and the
  package to install on Debian/Ubuntu, Fedora and Arch (`playback::deps` holds the catalog and
  `any_of` for "none of these can be used"). GStreamer loading, every element, the sound output
  and microphone pipelines, a file's missing codec plugin and Media Foundation's start use it.
- **Stream decoders proven before they are chosen.** Each candidate decodes a built-in test
  picture (a 64x64 I_PCM H.264 access unit) on this machine once per process; one that is
  installed but cannot run (NVIDIA's with no usable NVIDIA GPU, as in WSL) is never chosen.
  `MediaHost::video_stream_decoder_choice` names the decoder that would be used.
- **Encoding a video stream, reading a granted screen, and recording what other programs
  play.** `MediaHost::video_stream_encoder(&VideoEncoderOptions)` gives a `VideoStreamEncoder`
  (BGRx pictures in, `EncodedPiece`s out: H.264 Annex B access units with SPS and PPS before
  every key frame, `request_keyframe`, `set_kbps`). On Linux it uses the system's GStreamer at
  run time: the graphics card first (`vah264enc`, `vah264lpenc`, `vaapih264enc`, `nvh264enc`
  first when `vendor` is NVIDIA's), then `x264enc` or `openh264enc`, each used only after it
  encoded trial pictures here (an installed `nvh264enc` without a usable NVIDIA card is passed
  over). Without an encoder it says which packages to install.
  `MediaHost::video_stream_encoder_choice(codec, hardware)` names the one it would use. `MediaHost::screen_stream(ScreenSource::PipeWire { fd, node })`
  reads the stream a desktop's ScreenCast portal granted (`pipewiresrc`) as `ScreenFrame`s,
  and its end is `NotFound`. `MediaHost::output_capture(format)` records what every *other*
  program plays, mixed. On Linux it records each program's stream through PulseAudio monitor
  streams (`libpulse.so.0` at run time; PipeWire's pulse server answers too), so this app's
  own sound is never in it.
- **Video streams decoded as they arrive.** `MediaHost::video_stream_decoder(VideoCodec::H264,
  hardware)` gives a `VideoStreamDecoder`: Annex B access units go in with `push`, NV12
  pictures come out with `next` (the newest ready, never waiting), for a shared screen or a
  call rather than a file. On Linux it is the system's GStreamer, loaded at run time:
  `h264parse` and the graphics card's decoder first (VA, VA-API, NVIDIA, V4L2), FFmpeg's or
  Cisco's on the processor after, with a reason naming what to install when none starts; a
  decoder that starts but fails once the stream flows (a driver that cannot run here) is named in
  the error and not chosen again in that process.
  Other hosts say `Unsupported` until they have one.
- **Windows that cannot hide minimize instead.** Wayland has no request that takes an open
  window off the screen, so `Window::set_visible(false)` and closing a `hide_on_close` window
  used to leave it up while the app was told it was hidden. `Window::can_hide` (and
  `Host::can_hide`, default true; false on Wayland) says so, and there both, and
  `WindowSpec::hidden`, now minimize the window, which stays reported as shown.
  `HeadlessHost::set_hides_windows` tests it.
- **The toolbar role.** `Role::Toolbar` reaches every platform as a toolbar (AccessKit's
  `Toolbar`: UI Automation, AT-SPI and Android's, ARIA `role="toolbar"` on the web), reads
  "toolbar" in the reader view and counts as a container in the devtools audit;
  `nav::toolbar` uses it instead of a plain group.
- **Focus within.** `El::on_focus_within(f)` is told when keyboard focus comes onto an element
  or anything inside it and when it leaves all of it (moving between its children says
  nothing), and `States::FOCUS_WITHIN` styles it meanwhile, so actions that show on hover can
  show for the keyboard too.
- **Frame pacing and the graphics adapter.** `AppConfig::vsync(false)` presents GPU frames as
  soon as they are drawn (`GpuCompositor::create_surface_paced` underneath);
  `App::set_frame_rate_limit(Some(fps))` draws each window at most that often, holding a
  frame asked for sooner until its turn; `App::graphics_adapter()` names the adapter, its
  maker, driver and graphics API (`GpuCompositor::adapter`) for an app's settings or a bug
  report.
- **Sharp and subpixel text.** `Ui::set_text_rendering(TextRendering::new(sharp, antialias))`:
  letters fitted to the pixel grid or as designed, and grayscale, subpixel (LCD) or as the
  system draws its own text (`TextAntialias::System`, following ClearType on Windows through
  the new `SystemSettings::subpixel_text`). The default is unchanged (sharp, grayscale).
- **An app's own "reduce motion".** `App::set_reduce_motion(true)` holds animations and
  spinners still in every window even where the system does not ask for it; off follows the
  system again.
- **Tray state and closing to the taskbar.** `App::tray_shown()` (tracked) says whether the
  tray icon asked for is up (false where the desktop has no tray); `WindowSpec::minimize_on_close`
  and `Window::set_minimize_on_close` make closing minimize the window, for an app that keeps
  running when it cannot hide in a tray.
- **File dialogs that say when there is none.** `App::try_file_dialog` answers
  `Err(Unsupported)` where the system has no dialog to show (a Linux desktop without the
  file-chooser portal), and `Ok` with nothing chosen when cancelled, so an app can offer a
  field for a path instead; `App::file_dialog` is unchanged.
- **Text cut short with "…".** `El::truncate()`: one line, cut where it would run past its box,
  shrinking down to the "…" alone; readers, copying and searching keep every word (a long
  error in a band, a long name in a narrow list).
- **Options shown but not choosable in a segmented control.** `widgets::segmented_unavailable(ui,
  label, options, selected, unavailable)`: each `(index, why)` is drawn disabled, cannot be
  pressed or reached with the arrow keys, and says `why` on hover and to assistive technology
  (sharing "to one person" when nobody else is here). `segmented` is this with none.
- **The Linux tray on X11 desktops without a StatusNotifier host.** When no
  `org.kde.StatusNotifierWatcher` answers (older panels, window managers with a plain system
  tray such as stalonetray or trayer), the tray icon docks in the freedesktop XEmbed system tray
  instead: it shows the icon at the tray's size (`TrayIcon::image_at`), names itself with the
  tooltip, reports `TrayEvent::Activate` on a primary click, and opens the menu as a pop-up on a
  secondary click (pointer, or Up, Down, Enter and Escape), reporting `TrayEvent::Menu`.
  `Unsupported` now comes only when neither tray exists, with both reasons.
- **Icons drawn at several sizes, and pixel art.** `WindowIcon::with_size` adds the artwork as
  drawn at another size, `WindowIcon::pixel_art` scales by the nearest pixel instead of
  blending, and `WindowIcon::scaled` now takes a drawn size as it is (else the smallest larger
  drawing); `drawn` and `drawn_sizes` list them. Windows and Wayland window icons use the
  drawings at the sizes they show. `TrayIcon::artwork` (`with_artwork`, `image_at`, `images`):
  the Windows tray takes the size the notification area shows at the system DPI from it, and
  a Linux status notifier offers every drawn size.
- **`remedy.toml` icon sets for every package.** `[app] icon_sizes` (PNG files of the icon
  drawn at other sizes, used as they are) and `[app] icon_scaling = "pixel"` (other sizes by
  the nearest pixel) shape the Windows `.ico` (the standard sizes plus every drawn one), the
  Linux `hicolor` icons (256 px and every drawn hicolor size), the macOS `.icns` (256, 512 and
  1024 px) and the web page's icons. Android packages get the launcher icon at every density
  and an adaptive icon: `[android] icon_foreground` (default: the icon) filling the 72 dp the
  launcher shows, on `[android] icon_background` (a color, or two for a top-to-bottom
  gradient; default: the icon's corner color when opaque, else white), with
  `[android] icon_monochrome` (a PNG whose alpha is the shape) as Android 13's themed layer,
  which the status bar also shows for the app's notifications.
- `Window::snapshot`: a picture of a window's next frame (all of it, in device pixels, drawn
  by the CPU renderer whichever renderer the window uses), for picture tours, bug reports
  and tests on a real desktop.
- `Window::on_focus` and `Window::is_focused`: told when a window gains or loses keyboard
  focus (another window in front, minimized, hidden), so an app alerts only when the person is
  elsewhere.
- `WindowSpec::activate(false)` and `WindowSpec::in_taskbar(false)` (`WindowOptions::activate`,
  `WindowOptions::taskbar`): a window that appears behind the active one without taking focus,
  and one without a taskbar button (Windows; X11 window managers through `_NET_WM_USER_TIME`
  and `_NET_WM_STATE`), for windows automated tests open on a real desktop.
  `PlatformHooks::window_options` hands bridges the options winit cannot carry.
- `El::image_sampled` and `widgets::pixel_image`: pictures scaled by repeating pixels
  (`Sampling::Nearest`), so pixel art (an app's icon on its About page) stays sharp.
- **`remedy-ui-build`**, build-script help for apps: `WindowsResources` writes the Windows
  executable's icon (an `.ico`, every size as stored) and version information (file and
  product version, description, product, company, copyright, file names) as a `.res` file
  itself and links it into the package's executables (MSVC), with no resource compiler.
  `cargo remedy package` writes its resources the same way, so it no longer needs `llvm-rc`
  or the Windows SDK's `rc`, and sets `REMEDY_PACKAGE_RESOURCES` while building so an app's
  own build script stands aside.

- **Desktop menus and the menu bar.** `widgets::menu_bar(ui, menus)`: a row of menus with
  access keys; a click opens a menu (press, drag and release chooses), hovering another title
  while one is open switches to it, F10 or a lone Alt press reaches the bar (and leaves it),
  Alt and a menu's letter opens it from anywhere in the window (a text field included), Left
  and Right move between menus open or closed, Down, Enter or Space opens one (Up at its last
  entry), Escape closes it and then gives focus back where it was; right-to-left layouts
  mirror; titles that do not fit a narrow window move into a "…" menu. `MenuItem` grows
  separators (`separator`), submenus (`submenu`, `submenu_with`: open beside their entry,
  flipping at the window's edges; Right/Enter opens, Left/Escape closes one level, resting the
  pointer opens after a moment), check and radio entries (`check`, `check_signal`, `radio`,
  `radio_signal`, taking a value or a signal), disabled entries (`disabled`: focusable but not
  chosen, as WAI-ARIA asks), shortcut text (`shortcut`, or `chord`/`chords` written in the
  person's language), an icon (`icon`), an access key (`mnemonic`: underlined while Alt is
  held and in menus opened from the keyboard; pressing it in an open menu chooses), dynamic
  labels (`label`), and type-ahead by first letter. `menu`, `context_menu` and `menu_button`
  use the same menus (and `menu_button` reports whether its menu is open, and opens with Down
  or Up). Menus taller than the window scroll inside it. `nav::Commands::menu_item(id)` makes
  an entry from a command (label, shortcut, enabled, icon, destructive, action), so menus,
  toolbars and the command palette share one source. `fit_beside`, `place_beside` and
  `fit_near_dir` place submenus and right-to-left overlays; `Icon::Dot` marks radio entries.
  Themes style `menu_bar`, `menu_bar_item`, `menu_separator` and `menu_shortcut`. The recipe
  `examples/menu_bar.rs` and the guide's Qt page show them.
- **Menu roles in accessibility**: `Role::MenuBar`, `Role::MenuItemCheckBox`,
  `Role::MenuItemRadio` and `Role::Separator`, mapped to AccessKit (UI Automation, AT-SPI,
  NSAccessibility and Android's `AccessibilityNodeInfo`, where check and radio items are
  checkable) and to ARIA in the web bridge (`menubar`, `menuitemcheckbox`, `menuitemradio`,
  `separator`, with `aria-checked`, and now `aria-posinset`/`aria-setsize`).
  `Semantics::shortcut` and `Semantics::access_key` reach AccessKit's keyboard shortcut and
  access key, and `ReaderNode` carries both (a reader announces the shortcut). The devtools
  audit treats menus and menu bars as composite widgets and reports
  `ProblemKind::NoCheckedState` (a check or radio menu item that does not say whether it is
  checked) and `ProblemKind::OrphanMenuItem` (a menu item outside any menu).
- **Window menu keys**: `Ui::add_menu_keys` hears `MenuKey::AltTap`, `MenuKey::F10` and
  `MenuKey::Mnemonic` before the focused element (only these keys), `Ui::alt_held` (tracked)
  says Alt is down, and `Ui::set_window_focused` (the runner calls it) lets Alt go when the
  window loses the keyboard. `El::keeps_focus_on_press` leaves focus where it is when an
  element is pressed (a menu bar's titles, so the field keeps it).
- `Chord::label_in(platform, locale)`: a shortcut written with the key names of the person's
  language ("Strg+Umschalt+Z", "Ctrl+Maj+Z", "Entf"; German, French, Spanish, Italian, Dutch
  and Portuguese, English otherwise; Apple's symbols on Apple platforms).
- **System notifications**: `App::notify(Notification::new(id, title, body).action(..), ..)`,
  `App::withdraw_notification` and `App::on_notification` (pressed, a button, dismissed).
  Windows toasts (with buttons, replacing by id, the app's name and icon; the engine
  registers an identity for unpackaged apps under the current user and leaves the process's
  own id alone), the Linux desktop's notification server over D-Bus (buttons, icon, quiet),
  and the browser's Notification API. `Permission::Notifications` asks the browser (and
  Android 13). The host contract gains `Host::show_notification`,
  `Host::withdraw_notification` and `HostEvent::Notification`; the headless host records
  them. The tray recipe's reminder now notifies.
- **Android notifications**: `App::notify` reaches Android's shade: an alerting and a quiet
  channel, the app's icon made monochrome for the status bar, the notification's picture, up
  to three buttons, replacing and withdrawing by id. Pressing one brings the app forward (or
  starts it) and reports `Activated`; buttons and swiping it away report `Action` and
  `Dismissed`. `Permission::Notifications` shows the prompt on Android 13 and later and,
  before 13 (granted at install), answers at once whether the app's notifications are on.
- **Foreground work**: `App::start_foreground(ForegroundTask::new(ForegroundKind::Microphone,
  notification).kind(ForegroundKind::MediaPlayback), ..)`, `App::stop_foreground` and
  `App::on_foreground_stopped`: ongoing work that keeps the app running while it is out of
  sight (a voice call with the screen off, music, a recording, an upload), shown by its
  notification, whose buttons report through `App::on_notification`. On Android it is a
  foreground service of the matching types, with what Android would refuse (a missing
  declaration or permission, microphone work started from the background) reported at once
  as `Unsupported`; on the desktop and the web, where apps keep running anyway, it answers
  `Ok` and does nothing. The host contract gains `Host::start_foreground`,
  `Host::stop_foreground`, `HostEvent::ForegroundStopped`, `ForegroundTask` and
  `ForegroundKind`; `PlatformHooks` gains the same two calls; the headless host records the
  task (`foreground`, `refuse_foreground`).
- **`[android] foreground`** in `remedy.toml` (`microphone`, `media-playback`, `camera`,
  `data-sync`): `cargo remedy package` declares the foreground service with those types and
  adds their permissions (`FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_<TYPE>`, the microphone
  or camera, `POST_NOTIFICATIONS`).
- **The microphone** (`playback::Microphone`): the default sound input on a worker of its
  own, handed to the app as it arrives in the format asked for (converted from the device's
  own where the platform does not), with its state, error and level as signals. WASAPI on
  Windows, GStreamer on Linux, AAudio on Android (unprocessed input, low latency) and
  `getUserMedia` with an audio worklet in a browser page. `MediaHost::audio_input` and the
  `AudioInput` trait let an app bring its own input; `MediaError::Denied` says when the
  person or the system's privacy settings refused a device.
- **Run-time permissions**: `App::request_permission(Permission::Microphone, ..)`. Android
  shows its system prompt (a new fragment in the bridge's Java half) and answers later;
  other platforms answer at once. The host contract gains `Host::request_permission`,
  `PermissionStarted` and `HostEvent::Permission` (before 1.0, so the exhaustive host enums
  may still grow); the headless host scripts answers (`answer_permission`,
  `permissions_answer_later`).
- **`[android] permissions`** in `remedy.toml`: the manifest permissions `cargo remedy
  package` declares (`microphone`, `internet`, `notifications`, `camera`, or full names).
- `Window::on_visibility`: told when a window is shown or hidden, including when the user's
  close button hides a `hide_on_close` window, so a tray app can remember whether its window
  was open (Hearth restores it after an update).
- `El::inline_images` and `InlineImage`: pictures inside a paragraph (custom emoji in a chat
  message), each drawn in the box of the `RichText` inline object with its id; screen
  readers, `text_content` and copied selections read each picture's `alt` in its place.
  `InlineObject` is re-exported from `remedy_ui::view`.
- `Window::set_zoom` and `Window::zoom`: a window's content drawn larger or smaller (an
  app's interface size, Ctrl and +), with layout in the smaller logical size, and pointer,
  wheel, pinch and drag positions and the input method's caret mapped through it.
- `Window::set_hide_on_close`: whether closing hides the window, changed while it is open
  (a "keep running in the tray" setting).

- **Secret copies out of ordinary fields**: `TextField::copy_as_secret(keep)` sends Ctrl+C
  and Ctrl+X (Command on Apple platforms) in a single-line, multi-line, rich or code field
  through the secure clipboard path `App::copy_secret` uses: kept out of clipboard history and
  cloud sync, and cleared after `keep` if the clipboard still holds it. Rich fields copy plain
  text only. `TextField::on_copy` is told after each copy or cut; `TextField::secret_copy`
  reads the setting. The view asks its runner with the new `Request::CopySecret` (before
  1.0, so the exhaustive `Request` may still grow; a custom runner handles it as
  `App::copy_secret` does).
- **Per-window icons**: `WindowSpec::icon` and `Window::set_icon` with the new
  `host::WindowIcon` (square premultiplied RGBA8, `scaled` to the sizes a platform shows). The
  host contract gains `WindowOptions::icon` and `Host::set_window_icon` (default
  `Unsupported`), and `PlatformHooks::set_window_icon` in the winit core. Windows sets the
  small and big icons (`WM_SETICON`) at the window's DPI; X11 sets `_NET_WM_ICON`; Wayland
  uses `xdg-toplevel-icon-v1` where the compositor has it, with a buffer for every size it
  prefers; a browser page shows it as the page's icon (or in a floating window's title bar);
  macOS and Android say `Unsupported` (their windows show the app's icon); the headless host
  keeps it in the window's options for tests.
- **WOFF and WOFF2 fonts**: `FontCollection::add_static` / `add_owned` take WOFF and WOFF2
  files as well as TrueType and OpenType (pure-Rust `wuff`; a WOFF file whose tables claim
  more than zlib could unpack is refused before unpacking). `text::FontFile` reads and checks a
  font file once and shares it, and `AppConfig::font` adds it to every window, so apps ship
  their brand's typeface. Files of one family, weight and style that each cover other scripts
  (a web font's subsets, which CSS joins with `unicode-range`) join as one family: each
  character comes from whichever part covers it.
- **Icons**: `Icon::Home` (a house) and `Icon::Image` (a framed picture), drawn on the same
  24-unit stroke grid as the others; `Icon::accessible_name` gives every icon an English
  name for where the icon alone stands for something.
- `NumberOptions::min_fraction_digits` (and the matching field) for `number_input`: fraction digits
  always shown, with trailing zeros beyond them dropped, so a field with `precision(10)` shows `5`
  and `12.25` instead of `5.0000000000`. Applies to the bound value, to the text after Enter or
  blur, and to the spoken value. Unset keeps today's behaviour (all `precision` digits shown).
  `NumberOptions::format` writes a value the same way.
- **App data on Android and in browser pages.** `App::persist_store()` now works on every
  platform, so persisted signals, window geometry and an app's own documents survive restarts
  and reloads there too (found porting Craft Calc, which ships on Windows, Android and as a
  PWA):
  - Android: `remedy_ui::android::data_dir()` (the bridge's `data_dir`) is the app's private
    internal storage (`AndroidApp::internal_data_path()`, `/data/user/<user>/<package>/files`),
    and `App::data_dir()` returns it (without an app-name segment: the folder is the app's
    own). Before, the desktop's environment variables were read there and data went nowhere.
  - Browser pages: `PersistStore::local_storage(app)` and
    `PersistStore::local_storage_with_debounce(app, debounce)` (wasm32 only) keep the same
    versioned JSON envelope and migrations in the origin's `localStorage` under
    `remedy:<app>:<key>`, debounced and written between frames; a write the browser refuses
    (a full storage) is reported by `take_errors` and `flush`. `App::persist_store()` returns
    one in a page; `App::data_dir()` stays `None` there.
  - `PersistStore::remove(key)` forgets a saved value, `PersistStore::storage_key_of(key)`
    names a page store's `localStorage` entry, and `PersistStore::load` now sees a value saved
    but not yet written. `save`/`load`/`remove` are documented as the cross-platform way to
    keep an app's documents (guide: signals, web, packaging).
  - `GeometryStore::persisted_in(&PersistStore)` and `GEOMETRY_KEY`: window geometry kept in a
    persist store, which is how a page keeps its floating windows' places across reloads.
- **`remedy-ui-services-webstorage`, the facade's `webstorage` feature
  (`remedy_ui::webstorage`).** Apps moving off a web view keep what their users saved: a
  pure-Rust, read-only reader of Chromium's localStorage store (the LevelDB folder WebView2,
  the Android System WebView and Chrome keep): Snappy-compressed tables, write-ahead logs
  whose records span blocks, the manifest's live files, the newest write of each key with
  deletions, and Chromium's Latin-1 and UTF-16 item encoding. `ChromiumStorage::read_dir`
  (or `from_files`), `origins`, `local_storage`, `first_of`; on `wasm32`,
  `browser_local_storage` reads the page's own store into the same `LocalStorage`. Items
  that are not valid Unicode (lone UTF-16 surrogates) are kept as UTF-16, not changed. Path
  helpers for Tauri on Windows (`tauri_windows_dir`) and Capacitor on Android
  (`android_webview_dir`), and their origins. The guide's "Moving from React" shows the
  first-run import. Tested on stores Chrome 157 wrote and, in a browser, on Firefox.
- **Sharing**: `App::share(window, ShareOptions, done)` hands a title, a text and files made
  in memory (`ShareFile`: name, MIME type, bytes) to the platform's share sheet, and `done`
  gets a `ShareOutcome`: `Shared`, `Cancelled`, or `Unsupported` with the reason, where the
  app falls back to a save dialog or the clipboard. Android shows its chooser
  (`ACTION_SEND` / `ACTION_SEND_MULTIPLE`; shared once the person picks a target, which is
  all Android tells), with the files written to the app's cache and served read-only to the
  chosen app by a new `SharedFiles` provider; Windows its share window (`DataTransferManager`
  through `IDataTransferManagerInterop`, the files as read-only storage items; cancelled is
  reported from Windows 10 2004); a browser page `navigator.share`, with `File` objects where
  `navigator.canShare` takes them and the title and text alone otherwise (unless
  `ShareOptions::require_files`), in answer to a click or key press. Linux and macOS answer
  unsupported with the reason. The host contract gains `Host::share`, `ShareStarted`,
  `ShareId` and `HostEvent::Share` (before 1.0, so the exhaustive host enums may still grow;
  `Host::share` has a default that answers unsupported), and `PlatformHooks::share` in the
  winit core; the headless host records shares and scripts their outcomes (`shares`,
  `answer_share`, `shares_answer_later`).
- **Remedy Symbols** (`remedy-ui-fonts`, feature `remedy-symbols`, on by default, 9 KB): a
  fallback face of 85 interface symbols the Remedy text families lack (arrows, geometric
  shapes, stars, check marks and crosses, ⚠ ☰ ≡ ⌕ ⌘ ⌂ ⋮ ⋯ ⚙, media controls), drawn from
  geometry on Remedy Sans UI's metrics by `symbols/build.py` and licensed OFL-1.1;
  `REMEDY_SYMBOLS` and `SYMBOL_CHARS`.
- **Symbol fallbacks** in `remedy-ui-text`: `FontCollection::symbol_fallbacks`,
  `set_symbol_fallbacks` and `DEFAULT_SYMBOL_FALLBACKS`.

### Changed

- **Three small crates folded into the crates that use them.** `remedy-ui-trace` is now
  `remedy_ui_core::trace` (its `phase!` macro is `remedy_ui_core::phase!`);
  `remedy-ui-media-svg` is `remedy-ui-media-image`'s `svg` feature and module (with `svgz`,
  `svg-raster-images` and `svg-text`); `remedy-ui-secure` is a private module of `remedy-ui`.
  Apps going through the facade change nothing: `remedy_ui::svg` and the `svg` feature stay.
  Code that named the removed crates directly should use `remedy_ui_core::phase!` and
  `remedy_ui_core::trace`, `remedy_ui::svg` (or `remedy_ui_media::media_image::svg`), and the
  existing `App::idle_lock` / `App::copy_secret` APIs.
- **Web pages load their large data when it is needed, not with the module.** The fallback
  faces (`script-fonts`: Noto Sans Arabic, Devanagari, Bengali, SC and JP, about 9.5 MB) are
  no longer built into a `wasm32` module: each is a file `cargo remedy package --target web`
  writes beside the page under `fonts/`, fetched the first time text needs it and drawn as
  soon as it arrives (the service worker keeps them for offline use, caching them as they
  are used and in the background). Language names (`language-names`) come from the
  browser's `Intl.DisplayNames` there instead of ICU4X's data. Native builds are unchanged.
  A real app (Portal's web page) went from a 23.2 MB module (13.6 MB gzipped, 12.0 MB
  Brotli) to 10.0 MB (3.66 MB gzipped, 2.60 MB Brotli), with 9.5 MB of faces beside it that
  only a page showing those scripts fetches.
- `cargo remedy package --target web` builds releases with a `remedy-web` profile made for
  size (`opt-level = "s"`, fat LTO, one codegen unit, stripped; an app's own
  `[profile.remedy-web]` wins) and runs `wasm-opt -Os` when Binaryen is installed (`WASM_OPT`).
- `FontCollection::add_on_demand`: a loader that has no faces yet (still fetching them) is
  asked again for later text instead of being dropped.
- `remedy_ui_fonts::Face` has a new field, `file`; code building a `Face` itself adds it.
- **Images in a page are decoded and scaled by the browser** (`createImageBitmap`, with
  `resizeQuality: "high"`, off the page's thread), so a picture on the canvas has the pixels
  an `<img>` of the same CSS size and device pixel ratio shows. SVG and formats only the
  engine reads decode as before, and so does anything the browser cannot decode.
- **Images are decoded at exactly the size they show** (their box in whole device pixels,
  no longer rounded up to a power of two) and placed on the device-pixel grid, so they are
  drawn one pixel to one pixel; natively, scaling down uses a Lanczos-3 filter (as browsers
  downscale while decoding) instead of a box or triangle filter.
- **Text boxes keep fractional heights**: a paragraph's box is its size on a 1/64 px grid
  (Chrome's layout unit), no longer rounded up to whole pixels, so a 21.12 px line takes
  21.125 px instead of 22 and a stack of lines no longer drifts from a browser's.
- **Box edges are snapped to device pixels**, as Chrome and Firefox draw them: an element's
  background, border and clip go on its box with each edge on the nearest device pixel, and
  border widths are whole device pixels (at least one). Layout stays fractional.
- `widgets_core::list` is a list box of options to assistive technology (`Role::ListBox`,
  `Role::Option`) instead of a list of list items, as ARIA has a list of choices.
- `Layer` and `ResolvedStyle`/`StylePatch`/`Style` have new fields (`scrollbars`,
  `scrollbar_*`); `CompositeOp` has a new variant (`Fill`) and `Role` two (`ListBox`,
  `Option`): code matching every variant adds them.
- `Brush` has two new variants (`Elliptical`, `Conic`); code matching every variant adds them.
- `Theme::families` puts the body's families after a heading or monospace list, as a CSS font
  list ends in a face the page has: a heading face the app did not bundle draws in the body
  face instead of not at all (Portal's "Films" heading drew nothing in previews, which bundle
  Remedy Sans UI but not Ahmi Pixel or Remedy Sans; its colour was fine).
- **`TrayItem` has two more kinds and `Item` one more field** (a major change of the host
  contract, which is exhaustive on purpose). What to do: write `TrayItem::item(id, label)`
  (or add `default: false` to a `TrayItem::Item { .. }` literal), and give a `match` on
  `TrayItem` arms for `Check` and `Submenu` (`TrayItem::chosen_id` and `TrayItem::label`
  cover most of them). Not mechanical, so not in the migration table. A bridge outside this
  repository must show both kinds.
- `autostart::Entry` has a `run_key` field: add `run_key: false` to a struct literal, or use
  `Entry::current`. `enabled` and `set` now also see the Run key on Windows; `enabled_in` and
  `set_in` still see only the folder.
- `services-update` reads its feeds, signatures and checksum files through
  `remedy-ui-services-net` (same 60-second timeout, headers and https-only rule); the
  download keeps its own reader for its progress.

- `media-playback`: an HLS stream's decoders are kept by the player's host for the next
  stream (`replace_source`, `start_next`) and reconfigured when its streams allow (on
  Windows the H.264 transform always, the sound one for the same config; on Android the
  MediaCodec decoders for H.264 of the same size and the same sound, flushed), so the next
  stream's first picture comes sooner (release, the test stream: Windows 9-11 ms to 4-5 ms,
  the Android emulator about 120 ms to about 75 ms). They still go when the player drops.
  The player's next stream waits briefly, on its own worker, for the closed one's decoders
  to come back, so it reuses them every time. GStreamer keeps its pipelines too, emptied by
  a flush through the app source, across streams and seeks. Through the player, release,
  from the call to the first picture: Windows 32-43 ms to 4 ms, Linux with nvh264dec
  220-300 ms to 8-12 ms, the Android emulator 62 ms to 20-27 ms.
- `RemoteStatus` in `media-playback` has a new public field, `reported_at`: a struct
  literal adds `reported_at: None` (or `..RemoteStatus::default()`).
- `RemoteStatus::volume` is now `Option<f32>`, `None` (unknown) by default and on
  `Player::set_remote`: a struct literal writes `volume: Some(v)`; `.volume(v)` is unchanged.
- `NextUp::source` is now `Option<MediaSource>` (`None` for `NextUp::later`), and
  `RemoteStatus` has a `next` field: a struct literal adds `next: None`.

- **No patched crates.** wgpu is crates.io's 30.0.2 again (the fork is gone), and vello_cpu
  with RemedyUI's fix is its own crate, `remedy-vello-cpu`, which `render-cpu` depends on. The
  workspace patches nothing, so apps from `cargo remedy new` need no `[patch]` section, and
  `cargo deny` allows no git source.
- **`Surface` and `CompositeTarget` gain `size` and `color_matrix_group`** (required): what
  draws a colour-matrix group's picture. Only a custom renderer implements these traits; it
  renders what the callback draws into a picture of its own, runs
  `ColorMatrix::apply_to_pixels` over it, and places it back (see the CPU renderer's).
- **The GPU compositor draws only what changed.** Each window's frame is kept in a texture;
  a present composites only the plan's damage into it (each damaged rectangle a scene of its
  own size placed at its corner, only that rectangle cleared), before acquiring the swapchain
  image, then copies it to the swapchain (or draws it onto one that takes no copies). Damage
  over most of the window, a new size, a rebuilt device or the first frame draw it all.
  Tested to equal a full redraw pixel for pixel, frosted glass included. wgpu has no present
  with damage, so the GPU path presents the whole kept frame. `GpuCompositor::present_to_frame`
  keeps its frame the same way: hand it every plan. Tiles whose content holds filters raster
  on their own rather than in the small-tile atlas.
- **`Window::snapshot` of a GPU window** reads back the frame the GPU shows instead of
  drawing the frame again on the CPU, so pictures hold Prism effects, video, `gpu_view`
  textures, blurs and glass. The effects gallery's `--snapshot` no longer needs `--cpu`.
- Breaking (pre-1.0): `paint::Item` gains `PushFilter`, `PopFilter` and `Backdrop`, and
  `compositor::CompositeOp` gains `Backdrop`, `PushFilter` and `PopFilter`; exhaustive matches on them need the new arms
  (`PushFilter` closes with `PopFilter`, like `PushLayer`). `render_cpu::Surface` gains
  `push_filter_layer` (vello's `push_filter_layer`). `Layer` gains `backdrop` and
  `filters` fields (build layers with `Layer::new`), and `ResolvedStyle` gains `shadow`, `blur`, `drop_shadow` and
  `backdrop_blur`. `EffectStats::level` now counts the GPU's steps too.

- The CPU compositor composites only the damage: each damaged rectangle is recorded on its
  own (tiles and clipped subtrees outside it left out) and rasterized into the kept frame.
  Both compositors clip with clip paths instead of isolated clip layers. The GPU compositor
  reuses a tile's texture when it is rastered again at the same size, and rasters a frame's
  small tiles together in one render. 50 animated sprites: 2.4 to 0.9 ms a frame on the CPU.

- A child's repaint no longer re-records its ancestors' paint (they were re-recorded and
  thrown away identical): an animated element inside a costly backdrop redraws only itself.
- Secondary text (`DerivedTokens::muted`: labels, help under controls, unselected options,
  table headings) is balanced to 7:1 instead of 4.5:1, on the background and on panels and
  cards, and body text (`DerivedTokens::text`) holds 7:1 on all three too: quieter than body
  text, never faint, in every palette dark and light.
- Menus highlight the entry with keyboard focus whether or not focus came from Tab (arrow
  keys moved focus without showing it), and the pointer resting on an entry focuses it, so
  there is one highlight for the pointer and the keyboard. Tab closes an open menu and gives
  focus back. Nothing to change in apps.
- **Android APKs carry the bridge's Java.** `cargo remedy package --target android` (and
  `tools/build-apk.sh`) now ship the Android bridge's `classes.dex` with `hasCode="true"` and
  run the app in `dev.remedyui.android.RemedyActivity`, a `NativeActivity` that also hears
  new intents (a notification pressed while the app runs), with a not-exported
  `NotificationOpen` alias, the `SharedFiles` provider `App::share` serves files through
  (not exported, per-URI grants, authority `<id>.remedy.share`; Android makes providers only
  from the APK's own code) and, for `[android] foreground`, the `Foreground` service. The
  activity keeps the native activity's library, launcher entry, configuration changes,
  keyboard mode and theme. The bridge uses the APK's classes when they are there and still
  loads its dex from memory for apps on a plain `android.app.NativeActivity`. APKs now also
  carry the app's icon (`[app] icon`, or the default one) as their launcher icon. Scripts
  that start the activity by name use `dev.remedyui.android.RemedyActivity`.
- Persisted state and pending window geometry are written when the app is suspended or goes
  out of sight (every window hidden or covered, a page's tab hidden), not only when it quits:
  Android and browsers may end a background app or a hidden tab without warning.
- `remedy-ui-reactive`'s `persist` feature brings `web-sys` and `wasm-bindgen` on
  `wasm32-unknown-unknown` only.
- **Boards for apps that build on them** (`remedy_ui::board`, from FreeSpeak's Home):
  - `BoardLabels` (on `Context::labels`): every word a board says (editor, panel, empty
    states, refused-change messages, setting editors, built-in widgets, reactions), English
    by default; `BoardLabels::translated(|en| ..)` passes them all through a catalog or the
    app's `t()`, and `{name}` placeholders are filled after translation.
    `Registry::with_builtins_in(&labels)` and `reactions_in(.., &ReactionLabels, ..)` take
    the words too.
  - `BoardOptions` (`BoardState::with_options`, `BoardState::options`): `one_widget_per_area`
    (the editor offers adding only to an empty area and refuses moving a widget into a full
    one), `row_height` (fixed rows; areas scroll what does not fit), `panel` (`Panel::Beside`
    or `Panel::Off`), `settle_after` and `area_label` (the app's names for areas).
  - `board_panel(ui, state, registry, cx)`: the editing panel on its own, for one panel
    among several boards on a page, and `BoardState` operations to drive editing from
    outside: `add_area`, `add_widget`, `move_widget`, `move_selected`, `resize_selected`,
    `move_selected_widget`, `remove_selected`, `current`.
  - `BoardState::settled`: the document as of the last finished change. Typing in a setting
    reaches it once (when the field loses focus, on Enter, after `settle_after` without a
    keystroke, with any other change, or `finish_typing()`), so apps send one change rather
    than one a keystroke; `is_typing()` says whether typing is under way.
  - Setting kinds (`remedy_ui::script::SettingKind`): `Time` (seconds since 1970, edited with
    the form pack's date and time pickers in local time, clearable), `LabeledChoice` (stored
    values with their own labels, such as rooms and roles by id; a stored value no longer
    offered stays and says so), `List` (an array of strings, an item a field, add and remove)
    and `Picture` (a source the app shows with `Context::picture` and chooses with
    `Context::choose_picture`). Script manifests declare them as `time`, `list`, `picture`
    and `choice` options of `{ value, label }`.
  - `Registry::set_addable`, `is_addable` and `addable`: a kind boards show but this viewer
    cannot add.
  - `WidgetKind::label` (default `None`): what a placed widget is called, such as its title.

- **Board areas are named once**: an area reads as its title ("News area"), else as its one
  widget's label, else by its number ("Area 2"), no longer "Area area"; placed widgets read
  as their label ("Hello widget") rather than only their kind. A refused change names the
  area by its title rather than its id. Panel fields keep focus while their own editors
  change the board (it no longer builds again on each keystroke).

### Fixed

- A timeline (`stage::timeline`) asks for older history again after a page whose items share the oldest time, such as messages sent within the same second. It used to ask once and then never again.
- A drawer (`nav::drawer`, `nav::sheet`) shows its content every time it opens. Closing it used to remove the content with the panel, so a drawer opened a second time came up empty.
- A drawer (`nav::drawer`, `nav::sheet`) that was never opened takes its content with it when it goes. The content used to stay outside the tree with its bindings still running, so a view built inside `show` panicked on a signal disposed with it once the window changed size.
- A split-flap or LED board reads in its own text's direction: a Latin name keeps its letters in order in a right-to-left window, and an Arabic name reads from the right in a left-to-right one. A split-flap board used to mirror its flaps with the window.
- Android: an app no longer freezes when Android restarts its window for a change the app cannot take in place (switching the navigation style does it). The process ends and Android starts the app again; save what must survive in `App::on_leaving`.
- Android: HTTPS requests and update checks no longer crash. The platform verifier needs a Kotlin library in the app, so the certificates Android trusts are read from its own folders instead. Certificates the user added or switched off in Android's settings are not taken into account, and revocation is not checked.
- Android: a JSON update feed with `platforms` entries works, under `android-aarch64`, `android-armv7` and `android-x86_64` (each may name the same universal APK).
- A tap on a menu bar title opens its menu and leaves it open; on touch screens it closed again at once.
- With `REMEDY_UPDATE_KEY`, `cargo remedy package` writes a `.sig` for Linux, Android and macOS packages too, not only Windows ones.
- Layout no longer slows with depth. A growing container (`grow`) in a row takes the width left and has no automatic minimum width; working one out measured everything inside again at every level (a text twelve rows deep was measured over a thousand times, now nine at any depth). It also stays inside its parent when its content is wider than the room, where it used to push the row past it. A measured leaf (text, a picture) and a minimum the app sets are as before. Markdown nests 64 deep again.
- A held shortcut runs its command once. `Commands::set_repeats(id, true)` makes a command run again while its shortcut is held (undo, redo, zoom, next and previous).
- A disabled menu in a menu bar takes keyboard focus like a disabled entry in a menu, and stays shut.
- Custom color names from gradient CSS (`var(--name)`) are bounded: at most 4096 distinct names of at most 128 bytes are kept; a gradient naming more does not parse.
- Linux web view: `NavigationRequest::frame` is true for a frame's own loading (WebKitGTK 2.40 and later). WebKitGTK names the frame only with the response, so a load the page started by itself is asked about then.
- A second review pass closed the larger items the first left: the accessibility tree sends only nodes that changed; `hidden`, `disabled` and `pass_through` no longer undo one another's hit testing; an element keeps every `on_resize` and `on_hover` handler it is given; a move's completion runs when it is cut short; live HLS playlists slide instead of growing and read on after a server restart; the updater has no total time limit on a download, bounds it by the published size (`Release::size`) and never follows https to http; cookies follow RFC 6265bis limits and prefixes (`CookieJar::max_per_host`); a web view's page frames cannot reach the app's message handler on Linux; Linux settings are read once and followed by signal instead of on every focus.
- A hovered or pressed primary button keeps its text contrast: the accent now moves away from the text on it.
- A split-flap display is read once by a screen reader, and its flaps hold whole characters (grapheme clusters).
- Memory-pressure listeners can go with their owner (`on_memory_pressure_for`).
- `remedy_ui::android::main!` resolves again (broken by the crate merge).
- A review of every crate fixed about 170 defects: overflows and endless loops on extreme or hostile input (media files, playlists, effect programs, Markdown, theme files, terminal output, fonts), state left wrong after an error, leaks of listeners and handles, right-to-left arrow keys in tabs, trees, grids and calendars, and docs that still named the crates merged away.
- A script's time limit no longer counts one coarse step of the Windows thread clock as work, so a fair call is not stopped on a busy machine (`WorkClock::proven`).
- The updater takes plain `http` only from the loopback host itself (not a name that starts like it), and refuses an installer whose signature Windows could not check.
- `cargo remedy package --target web --out <dir>` no longer empties a folder that is not an earlier page; the Android keystore password goes to `apksigner` through the environment, not its command line.
- **Cut text fills its line.** Text cut with "…" (`truncate`, `max_lines`) was cut only
  inside the last line as wrapping left it, so a path or a long file name, which has few
  places to wrap, showed as little as `C:…` in a wide box. The cut now also tries the start
  of the word that wrapping pushed to the next line, as CSS `text-overflow: ellipsis` does:
  `C:\Users\Admin…`, and `hello world extr…` where it was `hello world…`.

- **Text fields take the theme's text size from their first frame.** A field kept the
  engine's built-in 14 px until one of its text properties changed, so its text was a
  different size from the labels around it in any theme whose body size is not 14 (the
  stock themes' is 13). Fields now start with the style their element has, as text does.

- **A closing tab's last requests** (web): `App::on_leave` never heard `Closing` when a tab
  was really closed in Firefox, and its keepalive requests never left. Firefox cuts off the
  first call into the module while a tab closes, so the `pagehide` listener is added twice
  and whichever call gets through reports it, once per event. And `fetch` is now called
  before `Http::send` returns, not on a later task: a closing page only sends what it
  starts inside `pagehide`.
- **Phones in Chrome's device emulation** (DevTools, automation): a page drew at CSS
  resolution stretched by the device pixel ratio, so it looked twice or three times too big.
  Chrome reports the device-pixel box in CSS pixels there; a size that disagrees with the CSS
  box times the ratio is no longer believed, so the canvas is at full device resolution.
- **Text inserted into secret fields in a page**: pasted from the browser's menu, filled by a
  password manager or inserted by automation, it now reaches the field (it was dropped;
  typed keys always worked). Secrets still take no composition, and the hidden password
  field is emptied again at once.
- **Late image results after an element went away** (a page reload, a closed view): loading
  a cached or sized image into a disposed signal panicked; it is dropped now, as decodes
  finishing late already were.
- **Popovers** give focus back to what had it when Escape closes them.
- **Web**: a menu or list box closing with focus inside it no longer leaves the page's focus
  on the body (keys stopped reaching the app); focus goes back to its trigger's mirror.
- **A page no longer freezes while the browser starts WebGL**: `getContext("webgl2")` blocks
  the page's thread until the browser's GL is up, which headless Firefox on Windows took
  minutes to do (eight on a loaded machine, ANGLE starting over Direct3D 11), so Portal's
  web app sat frozen right after its first frame. The WebGL2 rung now has a worker make a
  context on an `OffscreenCanvas` first and waits for it without blocking; the window draws
  on the CPU renderer meanwhile and moves to the GPU once the worker answers (the page's own
  context is then made in milliseconds). A browser that makes no WebGL2 context at all
  skips the rung at once.
- **The X11 tray's submenus cascade and take the keyboard** as the top-level menu does: a
  submenu opens beside its row (hovering it, clicking it, Right or Enter) and closes with Left
  or Escape; Up and Down skip what cannot be chosen; access keys pick an entry (the letter
  after `&` in a label, as on Windows, else the first letter; several entries sharing one
  take turns) and are underlined. Before, submenus were drawn inline and the keyboard only
  stepped through rows. StatusNotifierItem menus send the `&` access key as dbusmenu's `_`.
- `media-svg` recognises an SVG by its root element: the sniffer skips a byte order mark,
  the XML declaration, processing instructions, comments and a DOCTYPE (internal subset
  included) instead of looking for `<svg` in the first 1024 bytes, so an SVG behind a long
  licence comment loads and an XML file that merely mentions `<svg>` is no longer taken for
  one. It reads up to `DEFAULT_SNIFF_LIMIT` (64 KiB), set with `set_sniff_limit`; the image
  loader reads a whole file to sniff it when its header is no raster format.
- `media-anim` without its format features (as `media-isolated` takes it) compiles again,
  which also fixes `media-isolated` for `wasm32-unknown-unknown`; there `media-isolated` no
  longer pulls in dependencies it does not use.
- **`El::scroll_to` on content built this frame scrolls it**: the runner dropped a scroll
  asked for before the container had its scrolling layer (a page a router brings back, a
  list just filled); it now keeps it and applies it in the first frame that gives the
  container a layer, for as long as the container lives.
- **The Windows tray icon answers the keyboard and opens its menu where asked**: the icon
  is set to `NOTIFYICON_VERSION_4`, so Win+B then Enter or Space (`NIN_KEYSELECT`) activates it,
  and the menu opens at the point the shell names, for Shift+F10 and the menu key as well as a
  right-click, not at the mouse pointer. A double-click activates once, not twice: selects
  within the double-click time count as one, as Portal's launcher debounces them. The
  tooltip still shows (`NIF_SHOWTIP`).

- **An image's remembered size is never another image's** (`media-image`). Byte sources are
  keyed by address and length; the size and decode caches now hold a `Weak` to the bytes, so
  the address cannot be reused by a new download while an entry exists, and drop the entry
  once the bytes are freed. `probe` checks a file's size and modification time (off the UI
  thread) and re-reads its size when the file changed. Remembered sizes are capped at 1024,
  least recently used first (`known_sizes()` counts them).
- **On Android, tapping a text field now opens the on-screen keyboard.** The input-method
  view was a full-screen overlay; once a field focused it, it ate every later tap, and
  `showSoftInput` was asked before the view had focus and a window token, so the keyboard
  often never appeared. The view is now 1 px, it never takes touches (they stay with the
  app), and the keyboard is shown after focus, including through `WindowInsetsController`
  on Android 11 and later. A finger tap also always asks for a frame, so the field paints
  and the text session starts.

- **On Android, underlined keyboard text is kept when you leave a field, Save, or tap another control.** Words still being composed (the last underlined word, like “bar” in “Lavender bar”) were dropped because a field end, a restart, or a tap on another control finished the input session before the composition was committed. The input method now commits that text first (`commitCompositionIfAny` on end and update; a pointer-down flush of the runner’s preedit, without a second commit from `finishComposition`).

- **An HLS stream on GStreamer's software H.264 decoder shows its first picture at once**,
  not half a second late, on opening and on every seek. `avdec_h264` holds a picture for
  each of its frame threads (19 units on a 16-thread machine) before giving any out, and
  the reader waited 250 ms each time a decoder held 8, then 16, before handing it more. A
  decoder that has given nothing out yet is now handed more at once, and the depth it shows
  with its first picture sets how much it may hold from then on, across seeks. WSL, release:
  first picture and seeks 510 ms to 4-7 ms with `avdec_h264`; `nvh264dec` unchanged.
- **Text turns, skews and stretches with its drawing** on the CPU and GPU renderers. Glyphs
  were cached upright at one size and placed at their turned origins, so text under a
  rotation stayed upright letter by letter, and an uneven scale drew them at the average
  size. The painter (shared by both renderers) now rasterizes a run under any transform but
  a plain uniform scale through the transform itself (`GlyphRasterizer::rasterize_transformed`:
  the outline mapped by its linear part, the origin's subpixel offset on both axes, unhinted
  and grayscale), cached per transform. Upright text is drawn pixel for pixel as before.

- **The pointer hides reliably over a full-screen player on Windows.** winit hides it with
  `ShowCursor` only while it believes the pointer is inside the window; the Windows bridge
  now also answers `WM_SETCURSOR` with no cursor while it is hidden and clears the cursor
  at once when the pointer is over the window (`PlatformHooks::set_cursor_hidden`).

- The `remedy-ui` runner tests build for wasm32 again: the PNG check of
  `Window::snapshot_png`, which comes with the `devtools` feature, runs only with it.
- A cancelled pointer (`PointerPhase::Cancel`) over a pressed element panicked in the view.
- The media player could end before the last of the sound was played on a busy machine:
  the end was declared once the decoded sound was taken, while the time stretcher still held
  its last blocks (or an output a last partial block). It now waits until the output has
  been told nothing follows.
- On Linux, a notification's button press could be lost when its close came right after:
  the two signals were heard on separate threads and the close could be handled first. They
  are now heard in order on one stream.
- On Android, local files now play: they are opened by the app and handed to MediaCodec's
  extractor as a descriptor, since the media server may not open an app's own files by path.
- **Stacked glass could stall a frame for minutes.** Each pane of glass draws again what is
  under it, glass included, so every pane doubled the cost (16 stacked panes took 40 s on the
  CPU). Glass seen through more than `MAX_BACKDROP_DEPTH` (2) panes, and panes past
  `MAX_BACKDROP_REPLAYS` (128) in a raster, are now drawn without their frost, on both
  renderers and in the compositor: 40 stacked panes draw in milliseconds.
- A display list nesting thousands of groups crashed the GPU renderer: vello's layer handling
  recurses per level, so about 2000 nested `PushLayer`s overflowed a 2 MB thread stack
  (deeply nested compositor layers did the same in the composite walk). Renderers now keep
  at most `MAX_GROUP_DEPTH` (256) clips, opacity and blend groups, filters and glass layers
  open at once, in `Painter` and in `record_ops` alike: a push past it opens nothing and its
  pop closes nothing, so what it holds is drawn as if the group were not there, the groups
  around it stay balanced, and glass that deep is not drawn. Lists that deep also draw much
  faster on the CPU (tested on both renderers, directly and through the compositor).
- The compositor overflowed the stack on layer trees a few hundred layers deep: committing,
  walking (`Compositor::frame`), `LayerTree::for_each`, `LayerTree::find` and dropping a
  `Layer` each recursed once per level. They now use explicit stacks, so a tree of any depth
  is walked and dropped on any thread (tested at 20,000 levels).
- Element trees a few hundred levels deep overflowed the stack, and deep trees took time in
  the square of their depth. Now any depth works on any thread (tested at 20,000 levels on a
  2 MB test thread, and on a 512 KB one), in time that grows with the tree's size:
  - Layout runs taffy, which recurses per level, on a stack sized from the tree's depth.
  - The frame walk and memos reading memos (a chain of any length) run on a stack that grows
    (`stacker`). Disposing nested scopes and hit testing keep explicit stacks.
  - Attaching a subtree restyles only its root (its children follow when what they inherit
    changes), the style pass remembers depths on the way up, inserting a leaf skips the cycle
    walk, the accessibility tree finds merging ancestors in one pass per update, and removing
    a subtree clears its hover chain once. Unoptimized, at 10,000 levels: building 9 s to
    0.13 s, the first frame 46 s to 1.1 s, removal 0.6 s to 0.06 s; the accessibility tree's
    test at 20,000 levels 196 s to 0.3 s.
- `wasmi` 2.0.1, which runs compiled widgets (`script-wasm`), was yanked upstream: it is now
  2.0.2, the patch release that replaced it, so `cargo deny check` passes again.
- `cargo fmt --all --check` and `cargo clippy --workspace -- -D warnings` (Rust 1.97) are
  clean again: unformatted files in the bridges, script, viz and stage and board widgets,
  and a redundant `drop` in the themes' style sheet.
- Prism: an `if` that changed two or more variables merged them in a hash map's order, so
  the same source could compile to differently ordered (equally correct) programs. They now
  merge in name order.
- Animations at rest or finished sample their exact target (`Animation::sample`): colors
  move in Oklab and came back a few millionths off, so a reduced-motion `animate_style`
  never quite reached its color.
- A display list with a pop too many (`PopLayer`, `PopClip`, `PopFilter` with nothing open)
  or groups left open made the renderers panic ("some layers haven't been popped yet"); the
  painter now skips unmatched pops and closes what a list leaves open. A fuzz test draws
  random unbalanced lists, with absurd filter values, directly and through compositor tiles
  on both renderers.
- A snapshot of a window the GPU draws left out GPU content (Prism effects, `gpu_view`
  textures, video converted on the GPU): it was drawn again by a CPU renderer that cannot read
  GPU textures. It now reads back the GPU's own frame.
- Overlays placed near or beside something (tooltips, menus, submenus) are measured from
  the window's start edge, so one opened at the right edge keeps its width instead of
  wrapping its text into the few pixels left there and being placed at that size.
- Readable text: when no text color suits the background, panels and cards at once (light
  cards in a dark theme), the background keeps its contrast; the cards lost it to the
  background before only by accident of order, and the 7:1 change had reversed that.
- `remedy-tools` previews: each previewed function builds in a harness of its own, so two
  processes previewing one app (two MCP servers, `cargo remedy preview` beside one) no longer
  rewrite each other's harness mid-build and return each other's picture.
- Android: hardware keys (Back, keyboard shortcuts) reach the app again outside text fields.
  The bridge's input-method view was the window's one focusable view, so it held focus all
  the time and the input method took every key; it is now focusable only during a text
  session.
- `nav::drawer`: a press outside the panel closes it, read from the pointer on the scrim, so
  the panel no longer takes clicks it does nothing with (the accessibility check reported it
  as a control with no action); the scrim names Escape as its keyboard alternative.
- The bundled Remedy Sans and AhmiPrint fonts: curved letters no longer sit a pixel off the
  baseline. Their 1.201 builds put an outline point at the bottom and top of every curve, so
  e, s, C, G, S and the letters built from them hint onto the same rows as n and o, and 3
  reaches the baseline.
- `select`, `segmented` and `radio_group` with nothing chosen (an index past their options,
  as for a stored value none of them is): the arrows start at the first or last option and
  typing finds from the first, instead of overflowing.
- `cargo remedy package` reads a version inherited from the workspace
  (`version.workspace = true`) from `cargo metadata` instead of packaging it as 0.1.0.
- Android apps out of sight hear what other threads report. winit's Android backend ignores
  the loop's wake-ups while the activity is paused, so a notification's button, a finished
  `App::background` job or a microphone wake waited until the app was on screen again. The
  bridge now tells the core (`PlatformHooks::wait_slice`, new) to look every 100 ms while
  the activity is paused; Android freezes cached apps anyway, and one doing foreground work
  answers at once.
- On Android, pressing a notification that starts the app reaches `App::on_notification`:
  answers that come before the app's setup sets it are kept and handed over right after.
- **`App::tray_shown` and a window's maximized and full-screen state no longer vanish.**
  Their signals were made under whatever reactive owner was current where they were first
  asked for (a window's build, a binding), so that owner running again disposed them and the
  next read panicked ("the signal was disposed"). They now live in a scope of their own.
- **`App::set_tray(None)` removes the icon again.** Since `App::tray_shown`, the host was
  only told about a tray that was shown, so taking the icon away never reached it.
- **`El::truncate` and `El::nowrap` hold for a text that is bound inside a binding.** A
  text bound to a signal or closure while another binding runs (a band built by `show`)
  gets its first words only after that binding, and the two calls only marked a text that
  already existed: the band wrapped onto more lines instead of ending in "…". They now make
  the text (empty) when there is none yet, and its words keep their place on one line.
- **A chat list kept to a length no longer jumps to the top.** When the oldest messages are let
  go from the start (with or without new ones at the end) while someone reads higher up,
  `chat_list` keeps the view on what it showed (`Change::Trimmed`) instead of starting over at
  the first message.

- **A window shown again, or uncovered on X11, is drawn again.** X11 does not keep an unmapped
  or covered window's pixels, and with damage-only presents a window brought back from the
  tray stayed black until something in it changed. Showing a window and
  `HostEvent::Occluded(window, false)` now present all of it (`Compositor::damage_all`), and
  the winit bridge reports a redraw the app did not ask for (an X11 expose) as
  `Occluded(window, false)`.
- **A word longer than its line breaks instead of running past its box.** Paragraphs wrap with
  `overflow-wrap: break-word`: an invite, a link or a key pasted into a narrow text area (a
  phone) now wraps inside it. Text with spaces wraps as before, and min-content widths are
  unchanged.
- **Text taller or wider than its field scrolls inside the box.** A text area given a height (a
  dialog's invite box on a phone) drew its later lines over what sat below it, and a single line
  longer than its field ran past the field's edge. Fields now clip their text to the box, scroll
  to the caret as the person types or moves it, and scroll with the wheel (Shift for sideways)
  while there is more text that way, handing the wheel outward at either end. Clicks, the
  input method's caret box and `TextField::caret_rect` follow the scroll.
- **Removing an element no longer panics when its clean-ups change the view.** `El::remove`
  disposed the removed elements' scopes while the view was borrowed, so an `on_cleanup` that
  touched the view (a page closing the dialog it opened on the overlay as it goes away)
  panicked with "RefCell already mutably borrowed" and took the UI thread down. The scopes
  are now disposed after the view's bookkeeping, with nothing borrowed.
- **Padded text with a decided width wraps inside its padding.** A measured leaf (text, a
  text field) whose width the layout had already decided (stretched in a column) was
  measured at its border box's width, wider than the content box it is drawn in: it came out
  with too few lines and its last line drew under or past its box (a fingerprint in a
  padded code box on a phone). `MeasureInput::known_width` and `known_height` are now the
  content box's, as `available_width` and `available_height` already were.
- **A tap leaves no hover and no tooltip behind.** A lifted finger kept the element under it
  hovered, so on a touch screen every tap left its hover look on, and a tooltip opened a
  moment later and stayed over the screen until the next touch elsewhere. A touch's release
  (and any cancelled pointer) now hovers nothing; a long press still shows the tooltip while
  the finger is down. A mouse keeps hovering after its release, as before.
- **`widgets::lamp` shows the color of its kind of status.** A lamp on was always the
  theme's ok color, so a problem band's light (variant `danger`) was "all is well" green. It
  now shows its color from the style sheet: ok by default, and the danger, warn or accent
  color with that variant (`ok` names the default). Off is the line color, as before.
- `widgets::toast` offers assistive technology the click action that dismisses it. It
  reacted to a pointer click with none on its semantics, so the accessibility audit
  (`Unreachable::NoAction`) failed in every app that showed a toast.
- **An empty `show` takes no room**: a `show` with nothing to show (its condition false, no
  fallback, no exit transition still playing) no longer takes space or a gap in its row or
  column, so screens that take turns can each `grow` in one column. Apps that hid it
  themselves with `El::hidden` can drop that.
- Symbols such as ✦ ✧ ◈ ◆ ◇ ◎ ⚠ ☰ ⌕ ⇄ drew as missing-glyph boxes, with or without
  system fonts. They are in Unicode's Common script, so they took the script of the text
  around them, whose fallback fonts did not have them. A character that still has no glyph
  after its style's families and its script's fallback fonts is now laid out once more with
  the symbol fallbacks after its families (Remedy Symbols, then Segoe UI Symbol, Apple
  Symbols, Noto Sans Symbols, DejaVu Sans and the emoji fonts), keeping its span's color,
  link and other style; paragraphs without a missing glyph are shaped once, as before.
- **Text no longer grows by the display scale a second time**: a paragraph shaped at a
  device scale (`ParagraphOptions::scale`, which every text element passes) reported its
  sizes and positions in device pixels, while everything that reads them works in logical
  pixels, so on any scale above 1 text and the controls sized by it were drawn that many
  times too large: 2.625× on a 420 dpi Android phone (a default button 59 dp tall, body text
  about 35 sp), 1.5× on a Windows display at 150%. `Paragraph` now shapes at the device
  scale (hinting and rounding still land on device pixels) and reports widths, heights,
  baselines, lines, glyph runs, inline objects, carets and selections in logical pixels, and
  takes wrap widths and hit-test points in them; at scale 1 nothing changes.

### Fixed

- **Up, Down, Page Up, Page Down, Home and End work in multi-line text.** In a text area, a
  rich field and a code field, Up and Down did nothing and Page Up and Page Down only
  scrolled what was around the field; in a text area and a rich field Home and End jumped
  to the start and end of the whole text. Up and Down now move the caret a line as the text
  is drawn (wrapped lines too), keeping its column through shorter lines; Page Up and Page
  Down move it a page; Home and End go to the edges of the line the caret is on; Ctrl+Home
  and Ctrl+End (Command+Up and Command+Down on Apple platforms) go to the edges of the text;
  Shift extends the selection with each. On the first line Up goes to the start of the text
  and on the last Down goes to its end; a key that cannot move the caret further is not
  taken, so the page around the field scrolls as before. Single-line fields are unchanged:
  Up and Down stay with what is around them (a suggestion list, a spin button).

- **A text field in its own text color shows its caret and selection.** A field styled
  onto a surface that is not the theme's (dark text on a yellow note, in a dark theme) drew
  the theme's selection fill and caret: a dark block under dark text, which hid what was
  selected, and a light caret that did not show. A field whose text color is not the
  theme's now makes its caret, selection fill, search highlights and placeholder from that
  color. Fields in the theme's text color look as before.

- **Shortcuts work on keyboard layouts without Latin letters.** With a Russian, Greek,
  Hebrew or Arabic layout active, Ctrl+C, Ctrl+V, Ctrl+X, Ctrl+A, Ctrl+Z and Ctrl+Y in text
  fields, Ctrl+C on selected text, the window's undo and redo, and an app's commands
  (`CommandTable::match_key`) did nothing: the key was matched by the letter it types
  there. A key that types a letter outside ASCII is now matched by its place on a US
  keyboard, as desktops do (new `KeyEvent::shortcut_key` and `KeyEvent::is_shortcut_key`,
  for an app's own key handlers). Layouts that type ASCII letters in other places (AZERTY,
  Dvorak) keep their own letters.

- **Shift+Delete cuts, Ctrl+Insert copies and Shift+Insert pastes** in text fields on
  Windows and Linux, as they do in every other app there. Shift+Delete deleted one
  character and the other two did nothing.

- **The middle button reaches the element under it first.** The middle-drag pan took the
  press before any element saw it, so a terminal no longer pasted the primary selection on
  a middle click. An element's own pointer handler now gets the press; the pan starts only
  when nothing took it.
- **Accessibility updates stay linear in deep trees.** Each changed node walked to the root
  to check it was still attached, so an update of a tree 20,000 levels deep took minutes.
  The walk is shared within one update.
- **A malformed color font cannot panic the text renderer.** The COLR, CBDT and sbix painter
  indexed its buffers unchecked; a short bitmap, PNG or mask is now skipped or not drawn.

## [1.0.0-rc.1] - 2026-11-18

The first release candidate of 1.0.

### Added

- **Foundations.** `remedy-ui-core` (geometry, scale and pixel snapping, colors in sRGB,
  linear light and Oklab, generational arenas, constant-time tokens); `remedy-ui-reactive`
  (glitch-free signals, memos, effects, scopes, `SignalVec`, stores with field-level
  reactivity, the `Waker` for posts from other threads); `remedy-ui-macros`
  (`#[derive(Store)]`); `remedy-ui-tree` (elements, dirty flags, events, hit testing, focus,
  error boundaries); the headless test harness; the workspace rules (lints, layer graph,
  unsafe boundary, `cargo deny`).
- **Text.** `remedy-ui-fonts` (the Remedy families as data); `remedy-ui-text` (rich
  paragraph layout over parley with bidi and inline objects, hinted grayscale and LCD glyph
  rasterization, the glyph atlas, the editing core with undo and IME composition, secret
  text, deceptive-text defenses).
- **Layout, style, input and semantics.** `remedy-ui-layout` (flex, grid and block through
  taffy, right-to-left, snapping, virtual lists with anchoring); `remedy-ui-style` (themes as
  tokens, contrast-balanced derived tokens, cached resolution); `remedy-ui-input` (the event
  model, gesture arena, scroll physics, rebindable commands); `remedy-ui-a11y` (semantics to
  incremental AccessKit updates); `remedy-ui-motion` (easing, tweens, springs, the frame clock).
- **Rendering, the compositor and the bridges.** `remedy-ui-paint` (display lists);
  `remedy-ui-render-cpu` (vello_cpu with RemedyUI's glyphs, LCD text); `remedy-ui-render-gpu`
  (wgpu and vello_gpu, a backend ladder, a pipeline cache, device-loss recovery);
  `remedy-ui-compositor` (layer trees, tiles, damage, compositor-side scrolling and
  animation, its own thread); `remedy-ui-host` (the platform-neutral host model);
  `remedy-ui-bridge-headless`; `remedy-ui-bridge-winit` and the Windows (with TSF), macOS and
  Linux bridges (clipboard, capture protection, settings, tray, file dialogs, single
  instance, screen readers).
- **Views and the app shell.** `remedy-ui-view` (elements, the frame pipeline, input
  routing, editable fields); the `remedy-ui` facade and runner (CPU-first windows that move
  to the GPU when they need it); `remedy-ui-themes` (the twelve Remedy palettes, light and
  dark, high contrast); `remedy-ui-widgets-core`; `remedy-ui-widgets-forms` (exact numbers,
  colors, key capture, dates, times, forms); `remedy-ui-devtools` (the inspector, previews as
  golden images); `remedy-ui-secure` (idle lock, self-clearing secret copies, privacy cover);
  `remedy-ui-services-update` (signed updates); `cargo-remedy` (`new`, `run`, `package` for
  Windows).
- **Navigation and data.** `remedy-ui-widgets-nav` (commands, tabs, rails,
  stacks, toolbars people arrange, the command palette, drawers, sheets, a custom title bar);
  `remedy-ui-widgets-data` (tables, grids, trees and property grids at any size);
  `remedy-ui-media-image` and `remedy-ui-media-svg`; `remedy-ui-services-i18n` (Fluent,
  locale data, exact decimals); `remedy-ui-services-desktop`; drag and drop within the app
  and with other apps, Linux included.
- **Documents, media and scripting.** `remedy-ui-doc-rich` (Markdown, the rich text editor, find);
  `remedy-ui-viz` (the speaking ring, meters, sparklines, bars); `remedy-ui-services-spell`;
  `remedy-ui-media-anim`; `remedy-ui-media-isolated` (decoding in a sandboxed helper on every
  desktop platform); `remedy-ui-media-video`; boards people arrange with scripted widgets
  (Rhai and WebAssembly script engines behind one interface); chat lists, selection across
  messages, pop-out windows; `remedy-ui-bridge-android`.
- **Pages, code, playback and the web.** `remedy-ui-doc-pages` (paged documents with progressive zoom, spreads,
  selection, search, thumbnails, annotations); `remedy-ui-doc-code` (code views and the
  editor with several cursors); `remedy-ui-media-playback` (the platforms' decoders, the
  player, captions); `remedy-ui-widgets-music`; `remedy-ui-widgets-extra`; full-screen
  windows; `remedy-ui-bridge-web` (apps in a browser page, with `remedy_ui_core::exec` and
  `remedy_ui_core::time` so the engine runs without threads there).
- **Automation, markup and embedding.** `remedy-ui-automation` (agents with consent); `remedy-ui-rui` (`.rui`
  markup compiled at build time or loaded for people's own layouts); `remedy-ui-embed-gpu`;
  `remedy-ui-embed-webview`; `remedy-ui-widgets-term`; `remedy-ui-customize` (themes,
  shortcuts, toolbars, menus, text and layouts people change, with undo).
- **Stability and tooling:**
  - Editions: `remedy_ui::Edition` (`E2026`), `AppConfig::edition`, `Ui::edition`;
    `cargo remedy new` writes the newest edition.
  - `cargo remedy migrate` (`--dry-run`) with `crates/cargo-remedy/migrations.toml`.
  - `cargo xtask semver --baseline <rev>` (cargo-semver-checks 0.51.0) and `cargo xtask msrv`;
    `cargo xtask check` also checks publishing metadata. [docs/RELEASING.md](docs/RELEASING.md)
    and [docs/STABILITY.md](docs/STABILITY.md).
  - `remedy_ui::testing::TestApp`: tests find, press and type by role and accessible name.
  - `remedy_ui::a11y`, `remedy_ui::paint`, `remedy_ui::Store` (feature `macros`) and
    `remedy_ui::isolated` (feature `isolated`) through the facade.
  - `button_dyn`, `nav_item_dyn`, `App::tray_dyn`, `App::background_cancellable` and
    `BackgroundJob::cancel`, `Commands::export_bindings` / `import_bindings`,
    `Window::attach_agents`, `Agents::request_access`.
  - Constructors and setters for every type that became `#[non_exhaustive]`
    (`StylePatch::new()`, `KeyEvent::press`, `PointerEvent::new`, a setter per options field).
  - `cargo remedy new --template document|android`; `cargo remedy package --target
    linux|android|macos`.
  - Typed errors: `PngError`, `DesktopError`, `BackendError`, `PrepareError`, `Rejection`,
    `BindingsError`, `ParseEditionError`.
  - From the documentation guides: `TestApp::node` (a node's value and states: checked,
    selected, expanded, disabled, focused), `TestApp::key_press` / `key_release`,
    `TestApp::reader_view`, `TestApp::data_dir`; `ReaderNode::{checked, selected, expanded,
    disabled}`; `remedy_ui::{show, catch_errors, suspense}` (with `Show`,
    `SuspenseBoundary`, `CaughtError`, `Retry`) at the facade's top level; the spacing
    scale's half and layout steps (`Space::S0_5` … `S3_5`, `S10`, `S12`, `S16`, `S20`,
    `S24`, `Space::ALL`, `name` / `from_name`); `ListItems::get`; `AppConfig::web` (where the
    first window mounts in a page); `remedy_ui::web` on every target (types and docs, no web
    code natively); `cargo remedy package --target web` (any app as an installable page).

### Changed

- `.rui` spacing words are the theme's spacing scale, half steps and layout steps included
  (`s0_5` … `s24`); `remedy_ui_widgets::rui::rt::Space::Units(u8)` is now `Space::Token(Space)` and
  `spec::space_units` is `spec::space_token`. A wrong word lists the scale.
- Generated apps' README and `remedy.toml` describe `cargo remedy package --target web` and
  the other targets.
Breaking before 1.0; `cargo remedy migrate` applies the renames marked (m).

- `remedy_ui::text::StylePatch` is `TextStylePatch` (m); `remedy_ui::view::TextPatch` is
  `TextStylePatch` (m).
- Boolean states read `is_*`: `HeadlessWindow::{is_maximized, is_fullscreen, is_minimized,
  is_frame_requested}` (m), `HeadlessHost::has_exited` (m), `Player::{is_muted,
  is_fullscreen}` (m), `WebView::is_loading` (m), `Ui::is_occluded` (m),
  `Terminal::is_monospace` (m).
- `Ui::set_time(ms: u64)` is `Ui::set_clock(Duration)`, and the runner now sets it (undo
  steps group by time as they always should have).
- `widgets::label(ui, s, variant)` is deprecated for `widgets::text(ui, s).variant(variant)`
  (m).
- `remedy_ui::RunError` is an enum (`SingleInstance`, `Bridge`, `UnsupportedPlatform`,
  `NeedsFeature`); the bridges' and `exec::SpawnError`'s reasons are behind `reason()`.
- `App::open_url` reports `host::Unsupported` instead of a `String`; `App::background`
  returns a `BackgroundJob`.
- Error types replace `String` errors: `Snapshot::to_png` / `from_png` (`PngError`),
  `autostart::set`, `set_in` and `reveal` (`DesktopError`), `SpellBackend` and
  `BackendFactory` (`BackendError`; `SpellError::Backend` carries it), `GpuContent::prepare`
  (`PrepareError`), table edits, tree imports and moves and form validators (`Rejection`:
  `Err("why".into())` still works).
- Enums and option, config, settings, stats and report structs that will grow are
  `#[non_exhaustive]`: `match` needs a wildcard arm, and struct literals become the type's
  constructor or `Default` plus setters (`StylePatch::new().background(c)`,
  `MeterOptions::default().threshold(t)`, `KeyEvent::press(k).with_modifiers(m)`).
- Compiled `.rui` code reaches the runtime through `remedy_ui::markup` by default;
  `build::compile_dir_to` takes the root path first.
- `#[derive(Store)]` names the runtime the way the crate depends on RemedyUI.
- `rich::markdown` takes `impl IntoProp<String>` (a string, signal, memo or closure), and
  `rich::markdown_dyn` is gone (m): `markdown(ui, move || reply.get(), open)`.
- `data::chat_list` takes `impl Into<ListItems<T>>`: a `Signal<Vec<T>>` still works, and a
  `SignalVec<T>` now does too.
- `Space::units` returns `f32` (half steps); `Space::px` resolves through the theme as before.
- `TestApp::key` sends the key's press and then its release, as a keyboard does (it sent only
  the event given); `TestApp::find`, `find_all` and `press` match the accessible name screen
  readers get, so merged rows are found by their composed name and what they merge is not
  found on its own.
- `remedy_ui_bridge_web::run_single_instance` takes the `WebConfig` to start with; the
  bridge's `run`, `run_with`, `run_single_instance`, `launch_args` and `is_running` are
  documented on every target (they exist only in a page).
- `tools/build-web.sh` packages through `cargo remedy package --target web --example`; the
  page templates moved into `cargo-remedy`, and the demo's names and icon are in
  `crates/remedy-ui-bridge-web/remedy.toml`.
- `.github/workflows/ci.yml` runs only when started by hand.
- Every published crate's manifest has keywords, categories and a readme; `remedy-ui-test` is
  `publish = false`.

### Fixed

- Scripted widgets are no longer stopped as "too slow" or "out of steps" on a busy machine.
  Their time limit counts the work done on their own thread (new `remedy_ui_core::time`
  `ThreadTime` and `WorkClock`: over a budget only when both the thread's processor time and
  the monotonic clock say so), speed measurements last several ticks of the thread clock
  (`ThreadTime::resolution`, about 15.6 ms on Windows; `remedy_ui_engine::script::min_sample`), and
  until a device's speed is measured only the time limit applies (`Limits::step_budget`).
- On a virtual machine whose host takes the processor away, a script's own thread clock counts
  that time as run: the time limit now stops a call only when it also made its steps at the
  device's measured speed (`StepRate::ran_for`), so a starved fair call is not stopped while
  an endless loop still is.
- WebAssembly widgets compile when they load, so a call's fuel pays only for running the
  widget, never for compiling it (a first call could fail on compiling a large function).
- A page view fits its zoom as soon as it learns its size, so its first frames render only
  the tiles that show.
- A pause in typing starts a new undo step (the view's edit clock never advanced).
- Assistive technology can no longer press a disabled control, which let a screen reader (or
  anything driving one) press a trusted prompt's buttons during the moment they stay disabled.
- `submit_on_enter` works for plain multi-line fields, not only rich ones.
- `TestApp` (and so every `cargo remedy new` app's tests) no longer writes into the person's
  real data folder: a test app keeps persisted signals in a private temporary folder,
  removed when it is dropped, unless the test sets `AppConfig::data_dir`.
- A trusted prompt's button delay starts when the prompt is first seen (after the frame that
  shows it), and starts over when the window is covered or minimized and shown again: built
  outside an event, or in a window nobody could see, it was shortened or over before it
  showed.
- With nothing focused, accessibility focus is the window again, not the element that last
  had focus.
