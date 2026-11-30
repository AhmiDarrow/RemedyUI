# Native RemedyOS canvas example

This freestanding x86-64 app rasterizes two rounded rectangles in a 192 × 96 window. Press A to swap the blue and orange fills and B to close the window. It uses the same Vello CPU backend and rounded path as RemedyUI's desktop renderer. Each frame is copied to a fresh, padded canvas buffer through the framebuffer presenter.

The `raster` feature needs an allocator. This example uses dlmalloc with private RemedyOS shared-memory mappings as backing. Both frames can reuse the same heap. The mappings are released by handle and generation when the app finishes. Rendering runs on the calling thread.

## Build the ELF

Use Rust nightly with the `rust-src` component, LLVM's `ld.lld` and a RemedyOS build that implements the `canvas` wire. The target description enables the x86-64 SysV SSE2 ABI for user code. Cargo builds `core` and `alloc` for this target. Set `$crt` to the `remedy/native/metal/uefi/out/user_kern_libc.o` file from the OS build, which supplies the native entry point, exit and wire call.

Run these PowerShell commands from the RemedyUI source root:

```powershell
rustup component add rust-src --toolchain nightly
$ex = 'examples/remedyos-canvas'
$dir = "$ex/target/x86_64-remedyos/release"
cargo +nightly build --locked --manifest-path "$ex/Cargo.toml" --target-dir "$ex/target" --release -Z build-std=core,alloc -Z json-target-spec --target "$ex/x86_64-remedyos.json"
ld.lld -static -nostdlib --no-dynamic-linker -e _start --image-base=0x8000000000 -z max-page-size=0x1000 -z norelro --gc-sections --build-id=none -s -o "$dir/remedy-canvas.elf" $crt "$dir/libremedyos_canvas.a"
```

## Run in QEMU

From the RemedyOS checkout, set `$elf` to the absolute path of the built `remedy-canvas.elf`. The boot lab stages it as a native app with the `sys,log,canvas,shm` capabilities.

```powershell
remedy lab run vello-shm463 raw -- -CanvasElf $elf
remedy lab show vello-shm463 -Grep 'client=remedyui-rust'
```

The lab samples two pixels on each half of each frame and sends A and B only after the expected colors appear. A successful run reports `canvas_frames=2` and `canvas_ok=1`. The Rust client identifies both frames and its final `result=ok` record with `client=remedyui-rust|raster=vello`. The saved scanouts can also distinguish rasterized edges: relative to the canvas origin, (1, 1) stays the backdrop `#071b29`, while (7, 6) blends to `#0b2438` on the first frame and `#4f3827` on the second.

## Run the slider

The optional `slider` feature uses the same range, keyboard and pointer behavior, and track, fill and thumb painting as `base::slider` on the desktop. The native example supplies colors, a canvas and input events. Right and Left adjust the value, clicking or dragging sets it directly, and Escape closes the window.

Run the build above with `--features slider` on the Cargo command, then link the resulting static library. Set `$elf` to the rebuilt ELF and `$case` to the absolute path of `examples/remedyos-canvas/slider-case.json` from this checkout. From the RemedyOS checkout:

```powershell
remedy lab run slider463 raw -- -CanvasElf $elf -CanvasCase $case
```

The fixture checks six pixels on each of three frames. Right advances the value from 25 to 50, then a pointer click sets it to 75. The samples verify each new thumb position, the exposed track, and the growing fill.

## Run the outline label

Build with `--features label` and link the ELF as above. The app shapes “office AV” at 28 pixels using the bundled Remedy Sans UI Regular font (SIL Open Font License 1.1). It draws grayscale glyph masks with the desktop text rasterizer. Press A to move “AV” to the start of the label and Escape to close.

Set `$elf` to the linked ELF and `$case` to the absolute path of `examples/remedyos-canvas/label-case.json`, then run from the RemedyOS checkout:

```powershell
remedy lab run native-label raw -- -CanvasElf $elf -CanvasCase $case
```

The fixture samples twelve pixels per frame. Ten positions exchange foreground and background when the words swap. The host oracle compares the layout dimensions, positioned mask origins and every grayscale coverage byte against a full desktop paragraph. Run it from the engine checkout with `cargo test -p remedy-ui-text --test label`.

## Run the retained tree

Build with `--features retained` and link with the RemedyOS native CRT. The example creates two slider nodes in a RemedyUI `Tree`. The painted controls subscribe to node-scoped signals. Arrow keys adjust the focused slider, Tab moves focus and a click hit-tests and focuses the targeted slider. Escape closes the window and disposes both node scopes.

The application supplies a reactive runtime for each thread through its own FS block. A worker evaluates a memo on a guarded alternate stack, checks its original TLS marker and joins before the main thread presents the controls. Guarded stack segments use private SHM mappings with an unmapped page below the stack. A thread can reuse its segments during the lifetime of its runtime.

Use a RemedyOS build that supports the native `tls`, `thread` and `tjoin` wires, including 0.1.466. Set `$elf` to the linked ELF and `$case` to the absolute path of `examples/remedyos-canvas/retained-case.json`, then run from the OS checkout:

```powershell
remedy lab run retained466 raw -- -CanvasElf $elf -CanvasCase $case
```

The fixture checks 60 pixels across five scanouts, including the focus indicator and each slider's thumb, track and fill. The final client record reports `retained=1|cleanup=2|tls=preserved|worker=joined` once both controls have released their signals and effects.

The retained app also describes each slider's current value, bounds and focus in its in-process accessibility tree. The frame record reads the two values and the focus from the tree's reading order. Before the first frame a synthetic password field checks that the reader view and AccessKit update both omit its value.

For a boot lab with `-CanvasFrameFields`, pass the semantic expectations alongside the pixel fixture. Each frame must match both before the lab sends the next input.

```powershell
$fields = Join-Path (Split-Path $case) 'retained-semantics.json'
remedy lab run retained-semantics raw -- -CanvasElf $elf -CanvasCase $case -CanvasFrameFields $fields
```
