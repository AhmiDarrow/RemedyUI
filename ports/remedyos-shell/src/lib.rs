#![cfg_attr(target_os = "none", no_std)]
extern crate alloc;
#[cfg(target_os = "none")]
extern crate remedyos_runtime;

mod paint;
mod v2;

use alloc::boxed::Box;
use core::{mem, ptr, slice};
use paint::Renderer;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct RuiShellBar {
    version: u32,
    kind: u32,
    width: u32,
    height: u32,
    count: u32,
    panel: u32,
    foreground: u32,
    accent: u32,
    border: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct RuiShellItem {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    role: u32,
    flags: u32,
    label: [u8; 72],
}

const _: () = assert!(mem::size_of::<RuiShellBar>() == 36 && mem::size_of::<RuiShellItem>() == 96);

impl RuiShellBar {
    fn logical_valid(&self, version: u32) -> bool {
        self.version == version
            && (1..=5).contains(&self.kind)
            && (1..=8192).contains(&self.width)
            && (1..=4096).contains(&self.height)
            && self.count <= 256
    }
    fn valid(&self, version: u32) -> bool {
        self.logical_valid(version) && self.height <= 1024 && self.width * self.height <= 2_097_152
    }
    fn output_len(&self, version: u32, words: usize, stride: usize) -> Option<usize> {
        if !self.valid(version) || stride < self.width as usize {
            return None;
        }
        let needed = stride.checked_mul(self.height as usize - 1)?.checked_add(self.width as usize)?;
        (needed <= words && needed <= isize::MAX as usize / mem::size_of::<u32>()).then_some(needed)
    }
}

/// Returns a renderer for one shell service. The caller owns the returned handle.
#[unsafe(no_mangle)]
pub extern "C" fn rui_shell_create() -> *mut Renderer {
    Renderer::new().map_or(ptr::null_mut(), |r| Box::into_raw(Box::new(r)))
}

/// Copies a TrueType or OpenType font for use by every label and edit measurement.
/// Returns null for invalid input.
///
/// # Safety
/// The input must be initialized and readable for its declared length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rui_shell_create_with_font(data: *const u8, len: usize) -> *mut Renderer {
    if data.is_null() || len == 0 || len > 8 * 1024 * 1024 {
        return ptr::null_mut();
    }
    let bytes = unsafe { slice::from_raw_parts(data, len) }.to_vec();
    remedy_ui_text::label::LabelFont::from_owned(bytes)
        .map_or(ptr::null_mut(), |font| Box::into_raw(Box::new(Renderer::with_font(font))))
}

/// Renders an opaque XRGB8888 frame, leaving row padding intact.
///
/// # Safety
/// The renderer must be live and exclusively accessible. Inputs must be valid and
/// initialized for their declared lengths. The writable output must not alias them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rui_shell_render(
    ctx: *mut Renderer,
    bar: *const RuiShellBar,
    items: *const RuiShellItem,
    pixels: *mut u32,
    words: usize,
    stride: usize,
) -> i32 {
    if ctx.is_null()
        || !ctx.is_aligned()
        || bar.is_null()
        || !bar.is_aligned()
        || pixels.is_null()
        || !pixels.is_aligned()
    {
        return 0;
    }
    let bar = unsafe { *bar };
    let Some(needed) = bar.output_len(1, words, stride) else {
        return 0;
    };
    let entries = if bar.count == 0 {
        &[]
    } else {
        if items.is_null() || !items.is_aligned() {
            return 0;
        }
        unsafe { slice::from_raw_parts(items, bar.count as usize) }
    };
    if entries.iter().any(|i| !(1..=6).contains(&i.role) || i.flags & !15 != 0 || i.w < 0 || i.h < 0) {
        return 0;
    }
    let dest = unsafe { slice::from_raw_parts_mut(pixels, needed) };
    let records = entries.iter().map(|i| {
        let end = i.label.iter().position(|&b| b == 0).unwrap_or(i.label.len());
        (
            v2::RuiShellItemV2 {
                x: i.x,
                y: i.y,
                w: i.w,
                h: i.h,
                role: i.role,
                flags: i.flags,
                ..Default::default()
            },
            alloc::string::String::from_utf8_lossy(&i.label[..end]),
        )
    });
    i32::from(unsafe { &mut *ctx }.paint(bar, records, dest, stride))
}

/// # Safety
/// Pass a handle returned by `rui_shell_create` once, after all draws have returned.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rui_shell_destroy(ctx: *mut Renderer) {
    if !ctx.is_null() {
        drop(unsafe { Box::from_raw(ctx) });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const PANEL: u32 = 0x112233;
    const BORDER: u32 = 0x435e7a;
    const STRIDE: usize = 245;
    const PAD: u32 = 0xfedcba98;
    fn bar(kind: u32) -> RuiShellBar {
        RuiShellBar {
            version: 1,
            kind,
            width: 240,
            height: 80,
            count: 1,
            panel: PANEL,
            foreground: 0xf0efe0,
            accent: 0xe67321,
            border: BORDER,
        }
    }
    fn item(role: u32, flags: u32, text: &[u8]) -> RuiShellItem {
        let mut label = [0; 72];
        label[..text.len()].copy_from_slice(text);
        RuiShellItem { x: 12, y: 8, w: 90, h: 60, role, flags, label }
    }
    struct Handle(*mut Renderer);
    impl Handle {
        fn new() -> Self {
            let r = rui_shell_create();
            assert!(!r.is_null());
            Self(r)
        }
        fn draw(&self, bar: RuiShellBar, entries: &[RuiShellItem], pixels: &mut [u32], stride: usize) -> i32 {
            assert_eq!(bar.count as usize, entries.len());
            unsafe {
                rui_shell_render(self.0, &bar, entries.as_ptr(), pixels.as_mut_ptr(), pixels.len(), stride)
            }
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { rui_shell_destroy(self.0) };
        }
    }
    #[test]
    fn draws_pitched_frames_with_label_ink_and_state() {
        let renderer = Handle::new();
        for kind in 1..=5 {
            let bar = bar(kind);
            let mut rest = vec![PAD; STRIDE * 80];
            assert_eq!(renderer.draw(bar, &[item(1, 0, b"Open")], &mut rest, STRIDE), 1);
            assert_eq!(rest[0], BORDER);
            assert_eq!(rest[STRIDE + 1], PANEL);
            assert_eq!(rest[11 * STRIDE + 57], 0x242931);
            assert!(rest.as_chunks::<STRIDE>().0.iter().all(|row| row[240..].iter().all(|p| *p == PAD)));
            let mut empty = rest.clone();
            assert_eq!(renderer.draw(bar, &[item(1, 0, b"")], &mut empty, STRIDE), 1);
            assert!(rest.iter().zip(&empty).filter(|(a, b)| a != b).count() > 40);
            for (flag, expected) in [(1, 0x312e30), (2, 0x4a382e)] {
                assert_eq!(renderer.draw(bar, &[item(1, flag, b"Open")], &mut empty, STRIDE), 1);
                assert_eq!(empty[11 * STRIDE + 57], expected);
            }
            assert_eq!(renderer.draw(bar, &[item(1, 0, b"Open")], &mut empty, STRIDE), 1);
            assert_eq!(rest, empty);
        }
    }
    #[test]
    fn external_launcher_art_leaves_icon_area_clear() {
        let ctx = Handle::new();
        let mut frame = vec![0; STRIDE * 80];
        let bar = bar(1);
        assert_eq!(ctx.draw(bar, &[item(1, 0, b"")], &mut frame, STRIDE), 1);
        assert_eq!(frame[26 * STRIDE + 53], bar.accent);
        assert_eq!(ctx.draw(bar, &[item(1, 4, b"")], &mut frame, STRIDE), 1);
        assert_eq!(frame[26 * STRIDE + 53], frame[11 * STRIDE + 57]);
    }

    #[test]
    fn drawer_clips_and_accepts_external_artwork_and_34_records() {
        let renderer = Handle::new();
        let mut bar = bar(3);
        bar.count = 34;
        let mut entries = vec![item(2, 4, b"Apps"); 34];
        for (i, e) in entries.iter_mut().enumerate() {
            e.x = 110 + (i as i32) * 100;
        }
        entries[0] = item(4, 0, b"All apps");
        entries[1] = RuiShellItem { x: -50, y: 43, w: 100, h: 32, ..item(5, 0, b"Filter") };
        entries[2] = RuiShellItem { x: 118, ..item(2, 4, b"Files") };
        let mut pixels = vec![PAD; STRIDE * 80];
        assert_eq!(renderer.draw(bar, &entries, &mut pixels, STRIDE), 1);
        assert_eq!(pixels[62 * STRIDE + 3], 0x0e1c29);
        let external = pixels.clone();
        entries[2].flags = 0;
        assert_eq!(renderer.draw(bar, &entries, &mut pixels, STRIDE), 1);
        assert!(external.iter().zip(&pixels).filter(|(a, b)| a != b).count() > 100);
        assert_eq!(&external[51 * STRIDE..], &pixels[51 * STRIDE..]);
    }
    #[test]
    fn rejects_unknown_kinds_or_records_before_writing() {
        let renderer = Handle::new();
        let mut pixels = vec![PAD; 240 * 80];
        for bad in [
            RuiShellBar { kind: 6, ..bar(1) },
            RuiShellBar { version: 2, ..bar(1) },
            RuiShellBar { width: 8193, ..bar(1) },
        ] {
            assert_eq!(renderer.draw(bad, &[item(2, 0, b"")], &mut pixels, 240), 0);
        }
        assert_eq!(renderer.draw(bar(1), &[item(2, 16, b"")], &mut pixels, 240), 0);
        assert_eq!(renderer.draw(bar(1), &[item(9, 0, b"")], &mut pixels, 240), 0);
        assert_eq!(renderer.draw(bar(1), &[item(1, 0, b"")], &mut pixels, 239), 0);
        assert_eq!(renderer.draw(bar(1), &[item(1, 0, b"")], &mut pixels[..20], 240), 0);
        assert!(pixels.iter().all(|p| *p == PAD));
    }
}
