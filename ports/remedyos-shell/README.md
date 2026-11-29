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
