# RemedyOS shell renderer

This static library paints the Habitat dock, taskbar, All apps drawer status strip and generic panels into a caller-owned XRGB8888 buffer. Geometry, hit testing, application identity and input stay with the host. Rendering uses the engine’s Vello CPU raster, Parley label layout and Skrifa glyph raster with the bundled Remedy Sans UI Regular font.

## Build and link

From the engine checkout, use Rust nightly with the rust-src component and a native RemedyOS user CRT. The following PowerShell commands build the archive and link a C service that supplies main. Set $service to the compiled freestanding service object and $crt to the native user_kern_libc.o produced by RemedyOS.

~~~powershell
$out = "ports/remedyos-shell/target"
cargo +nightly build --release --locked --manifest-path ports/remedyos-shell/Cargo.toml --target-dir $out -Z build-std=core,alloc -Z json-target-spec --target examples/remedyos-canvas/x86_64-remedyos.json
ld.lld -static -nostdlib --no-dynamic-linker -e _start --image-base=0x8000000000 -z max-page-size=0x1000 -z norelro --gc-sections --build-id=none -s -o shell.elf $crt $service "$out/x86_64-remedyos/release/libremedyui_shell.a"
~~~

The process needs the native wire entry point and permissions for private SHM allocations and process exit. Rust and the example canvas share a dlmalloc arena backed by these mappings. Ordinary renderer destruction releases the renderer’s resources into this reusable process heap.

## C service contract

Include [remedyui_shell.h](include/remedyui_shell.h). Create a renderer, call render for each snapshot, and destroy the handle once after the final draw. Serialize calls that use the same handle. A handle reuses the scene and pixmap at the same size and caches shaped captions. Each record supplies a signed rectangle relative to the surface, role, state flags and up to 72 UTF-8 bytes. A NUL ends a shorter label. A zero-count frame accepts a null items pointer.

Theme colors use the low 24 bits in RGB order. Both destination length and stride count 32-bit words. Render returns 1 on success and leaves row padding untouched. It returns 0 on invalid dimensions, destination, version, kind, role or flags. Supply disjoint initialized input and output regions and a live renderer.

Version 1 assigns kinds 1 through 5 and reserves slots through 8. A frame may contain up to 256 controls. Launcher, app and system roles paint shaped captions with hover and active visuals. The external-icon flag on an app cell leaves its artwork area available for the host to composite. Labels use 14px foreground text with optional muted color. Headings paint plain left-aligned text and filter fields provide a rounded outline and a left-aligned value.

Run the host ABI and raster checks with the following command.

~~~powershell
cargo test --locked --manifest-path ports/remedyos-shell/Cargo.toml
~~~

## Pooled text, edit geometry and wrapping

Version 2 uses the same handle and bar dimensions. Set the bar version to RUI_SHELL_VERSION_V2, supply one RuiShellItemV2 per control and call rui_shell_render_v2. The renderer validates and owns the UTF-8 pool for that call. text_offset and text_len are byte ranges. Both the pool and the sum of referenced lengths may contain up to 65,536 bytes per snapshot. Invalid ranges, malformed UTF-8, and over-budget requests return 0 with the destination intact. No terminators are required.

RUI_SHELL_COLOR selects the record’s foreground color. RUI_SHELL_EDIT enables selection on a single-line filter or label. Set anchor and focus to UTF-8 byte boundaries in that item’s text. Selection uses selection_bg and selection_fg. RUI_SHELL_CARET draws the focus in caret_color. Complex graphemes snap to their first shaping stop. For edits, a nonnegative scroll_x specifies a horizontal pixel offset. Set it to -1 to reveal the focus automatically. A transcript label can request RUI_SHELL_WRAP for a top-aligned width-constrained layout with explicit breaks and soft wrapping.

Call rui_shell_stops_v2 with the same edit record and pool to obtain its painted caret positions, including the terminal position. The result is the required count, or -1 on invalid input. Query with zero capacity or provide a sufficiently large array. A short array is left untouched. Each 16-byte stop contains its logical byte offset and panel-local x, y and height. Stops are sorted by byte. Right-to-left runs can reverse their order on the screen. Positions outside the field are retained so the host can distinguish scrolling from text length. Associate the returned map with the frame sequence before using it for pointer input.

## Vector layers

The same handle accepts an ordered array of up to 256 RuiSceneOp records through rui_scene_render. The destination is a transparent premultiplied ARGB8888 layer with word-counted length and stride. All source colors are straight 0xAARRGGBB. The service can composite the returned layer over the current backing surface. Render rejects invalid descriptors before touching the output.

All shapes use local x, y, w and h. Rectangles use arg0 for corner radius. Rings use arg0 for inward stroke width. Lines start at x,y, use w,h as signed endpoint offsets and arg0 as stroke width. Ellipses fit their bounds. Vertical gradients and circular radial gradients use five equally spaced ARGB stops. Grid draws a w-by-h rectangle at each positive step from x,y to the viewport edge, with arg0 and arg1 specifying horizontal and vertical spacing. Text uses a byte range into the UTF-8 pool and arg0 as pixel size, and aligns left and vertically centered in the supplied bounds. Shadow (RUI_SCENE_SHADOW) fills a Gaussian-blurred rounded rectangle in its color, with arg0 as corner radius and arg1 as the blur's standard deviation from 1 to 256 pixels. The blur spreads about 2.5 standard deviations past the bounds, so leave that margin inside the layer.

The maximum area is 2,097,152 pixels. Width is limited to 8,192 and height to 4,096. Hosts can retain separate handles for repeatedly drawn sizes.

## Panel viewports and host fonts

Use `rui_shell_render_view_v2` to rasterize one tile of a panel up to 8192 × 4096 pixels. The view is a positive, fully contained rectangle. Each output tile retains the full-frame limits of 8192 × 1024 and 2,097,152 pixels. Pass the original records and logical panel dimensions for each tile. Glyph placement, wrapping, controls and panel borders stay in panel coordinates. The output buffer starts at the tile's upper-left pixel.

`rui_shell_create_with_font` copies the supplied TrueType or OpenType bytes (up to 8 MiB) into the shaping context. Its labels, vector text and caret measurements use the selected family. A null return indicates invalid input. The original constructor still selects the bundled Remedy Sans UI. Launchers and application items both accept `RUI_SHELL_EXTERNAL_ICON` for host-provided artwork.
