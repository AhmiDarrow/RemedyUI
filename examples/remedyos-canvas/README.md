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
