# Native RemedyOS canvas example

This freestanding x86-64 app draws a 192 × 96 window using RemedyUI's framebuffer presenter. Press A to swap the blue and orange halves and B to close the window. The app fills a fresh, padded shared mapping for each frame and releases its mapping once the compositor holds the frame. It uses the native RemedyOS canvas, shared-memory, log and system wires.

The example exercises presentation and keyboard delivery. It supplies its own RGBA test pattern. Running RemedyUI widgets and the full CPU renderer requires additional runtime support.

## Build the ELF

Use Rust with the `x86_64-unknown-none` target, LLVM's `ld.lld` and a RemedyOS build that implements the `canvas` wire. Set `$crt` to the `remedy/native/metal/uefi/out/user_kern_libc.o` file from that build. This object supplies the native entry point, process exit and wire call.

Run these PowerShell commands from the RemedyUI source root:

```powershell
rustup target add x86_64-unknown-none
$dir = 'target/x86_64-unknown-none/release'
cargo rustc --locked -p remedy-ui-platform --lib --release --no-default-features --target-dir target --target x86_64-unknown-none -- -C code-model=large -C relocation-model=pic
rustc --edition 2024 --target x86_64-unknown-none --crate-type staticlib -C panic=abort -C opt-level=s -C code-model=large -C relocation-model=pic --extern "remedy_ui_platform=$dir/libremedy_ui_platform.rlib" examples/remedyos-canvas/main.rs -o "$dir/libremedy_canvas.a"
ld.lld -static -nostdlib --no-dynamic-linker -e _start --image-base=0x8000000000 -z max-page-size=0x1000 -z norelro --gc-sections --build-id=none -s -o "$dir/remedy-canvas.elf" $crt "$dir/libremedy_canvas.a"
```

## Run in QEMU

From the RemedyOS checkout, set `$elf` to the absolute path of the built `remedy-canvas.elf`. The boot lab stages it as a native app with the `sys,log,canvas,shm` capabilities.

```powershell
remedy lab run rustcanvas462 raw -- -CanvasElf $elf
remedy lab show rustcanvas462 -Grep 'client=remedyui-rust'
```

The lab samples two pixels on each half of each frame and sends A and B only after the expected colors appear. A successful run reports `canvas_frames=2` and `canvas_ok=1`. The Rust client identifies both frames and its final `result=ok` record with `client=remedyui-rust`.
