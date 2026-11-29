use crate::{Renderer, RuiShellBar};
use alloc::{borrow::Cow, vec::Vec};
use core::{mem, ptr, slice, str};

pub(super) const COLOR: u32 = 16;
pub(super) const EDIT: u32 = 32;
pub(super) const CARET: u32 = 64;
pub(super) const WRAP: u32 = 128;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RuiShellItemV2 {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) role: u32,
    pub(super) flags: u32,
    pub(super) text_offset: u32,
    pub(super) text_len: u32,
    pub(super) foreground: u32,
    pub(super) selection_bg: u32,
    pub(super) selection_fg: u32,
    pub(super) caret_color: u32,
    pub(super) anchor: u32,
    pub(super) focus: u32,
    pub(super) scroll_x: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RuiShellStop {
    pub(super) byte: u32,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) h: i32,
}

const _: () = assert!(mem::size_of::<RuiShellItemV2>() == 60 && mem::size_of::<RuiShellStop>() == 16);
const TEXT_CAPACITY: usize = 65536;

impl RuiShellItemV2 {
    fn text<'a>(&self, pool: &'a str) -> Option<&'a str> {
        if !(1..=6).contains(&self.role)
            || self.w < 0
            || self.h < 0
            || self.scroll_x < -1
            || self.flags & !255 != 0
        {
            return None;
        }
        let edit = self.flags & EDIT != 0;
        let wrap = self.flags & WRAP != 0;
        if (edit && (!matches!(self.role, 5 | 6) || wrap))
            || (wrap && self.role != 6)
            || (!edit
                && (self.scroll_x != 0 || self.flags & CARET != 0 || self.anchor != 0 || self.focus != 0))
        {
            return None;
        }
        let start = self.text_offset as usize;
        let text = pool.get(start..start.checked_add(self.text_len as usize)?)?;
        if edit
            && (!text.is_char_boundary(self.focus as usize)
                || !text.is_char_boundary(self.anchor as usize)
                || text.contains(['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}']))
        {
            return None;
        }
        Some(text)
    }
}

unsafe fn input<'a, T>(src: *const T, count: usize) -> Option<&'a [T]> {
    if count == 0 {
        Some(&[])
    } else if src.is_null() || !src.is_aligned() {
        None
    } else {
        Some(unsafe { slice::from_raw_parts(src, count) })
    }
}

unsafe fn text_pool(pool: *const u8, len: usize) -> Option<alloc::string::String> {
    if len > TEXT_CAPACITY {
        return None;
    }
    str::from_utf8(unsafe { input(pool, len) }?).ok().map(alloc::string::String::from)
}

/// Draws version 2 shell records with checked UTF-8 ranges into pitched XRGB memory.
///
/// # Safety
/// The caller exclusively owns the live renderer. Every declared input region must be
/// initialized and readable throughout the call and disjoint from the writable output.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rui_shell_render_v2(
    ctx: *mut Renderer,
    bar: *const RuiShellBar,
    items: *const RuiShellItemV2,
    pool: *const u8,
    pool_len: usize,
    pixels: *mut u32,
    words: usize,
    stride: usize,
) -> i32 {
    if bar.is_null() || !bar.is_aligned() {
        return 0;
    }
    let full = unsafe { *bar };
    if !full.valid(2) {
        return 0;
    }
    unsafe {
        rui_shell_render_view_v2(
            ctx,
            bar,
            items,
            pool,
            pool_len,
            RuiShellView { x: 0, y: 0, w: full.width, h: full.height },
            pixels,
            words,
            stride,
        )
    }
}

/// A bounded rectangle in the original panel's logical coordinates.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RuiShellView {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

const _: () = assert!(mem::size_of::<RuiShellView>() == 16);

/// Renders a viewport of a logical panel into a tile-sized XRGB surface.
/// Labels, wrapping, and borders use the full panel's coordinates.
///
/// # Safety
/// The caller must uphold the same memory and ownership requirements as for full-panel rendering.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rui_shell_render_view_v2(
    ctx: *mut Renderer,
    bar: *const RuiShellBar,
    items: *const RuiShellItemV2,
    pool: *const u8,
    pool_len: usize,
    view: RuiShellView,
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
    if !bar.logical_valid(2)
        || view.x.checked_add(view.w).is_none_or(|r| r > bar.width)
        || view.y.checked_add(view.h).is_none_or(|b| b > bar.height)
    {
        return 0;
    }
    let tile = RuiShellBar { width: view.w, height: view.h, ..bar };
    let Some(needed) = tile.output_len(2, words, stride) else {
        return 0;
    };
    let Some(pool) = (unsafe { text_pool(pool, pool_len) }) else {
        return 0;
    };
    let Some(entries) = (unsafe { input(items, bar.count as usize) }) else {
        return 0;
    };
    let mut total = 0usize;
    let mut records = Vec::with_capacity(entries.len());
    for item in entries {
        let Some(text) = item.text(&pool) else {
            return 0;
        };
        total += text.len();
        if total > TEXT_CAPACITY {
            return 0;
        }
        records.push((*item, Cow::Borrowed(text)));
    }
    let dest = unsafe { slice::from_raw_parts_mut(pixels, needed) };
    i32::from(unsafe { &mut *ctx }.paint_view(
        bar,
        [view.x, view.y, view.w, view.h],
        records.into_iter(),
        dest,
        stride,
    ))
}

/// Returns the required logical caret-stop count, or -1 for invalid input. If the supplied
/// capacity is too small, no stops are written. Pass a null pointer and zero to query.
///
/// # Safety
/// Inputs have the same lifetime and validity requirements as render. When the output is
/// large enough, it must be writable for the returned count and disjoint from all inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rui_shell_stops_v2(
    ctx: *mut Renderer,
    bar: *const RuiShellBar,
    item: *const RuiShellItemV2,
    pool: *const u8,
    pool_len: usize,
    out: *mut RuiShellStop,
    capacity: usize,
) -> i32 {
    if ctx.is_null()
        || !ctx.is_aligned()
        || bar.is_null()
        || !bar.is_aligned()
        || item.is_null()
        || !item.is_aligned()
    {
        return -1;
    }
    let bar = unsafe { *bar };
    let item = unsafe { *item };
    if !bar.logical_valid(2) || item.flags & EDIT == 0 {
        return -1;
    }
    let Some(pool) = (unsafe { text_pool(pool, pool_len) }) else { return -1 };
    let Some(text) = item.text(&pool) else { return -1 };
    let Some(stops) = unsafe { &mut *ctx }.stops(&item, text) else { return -1 };
    if capacity >= stops.len() {
        if out.is_null() || !out.is_aligned() {
            return -1;
        }
        unsafe { ptr::copy_nonoverlapping(stops.as_ptr(), out, stops.len()) };
    }
    stops.len() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rui_shell_create, rui_shell_destroy};

    struct Fixture(*mut Renderer);
    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe { rui_shell_destroy(self.0) }
        }
    }
    impl Fixture {
        fn new() -> Self {
            Self(rui_shell_create())
        }
        fn draw(&self, item: &RuiShellItemV2, text: &[u8], pixels: &mut [u32]) -> i32 {
            unsafe {
                rui_shell_render_v2(
                    self.0,
                    &bar(),
                    item,
                    text.as_ptr(),
                    text.len(),
                    pixels.as_mut_ptr(),
                    pixels.len(),
                    180,
                )
            }
        }
        fn stops(&self, item: &RuiShellItemV2, text: &[u8], out: &mut [RuiShellStop]) -> i32 {
            unsafe {
                rui_shell_stops_v2(
                    self.0,
                    &bar(),
                    item,
                    text.as_ptr(),
                    text.len(),
                    out.as_mut_ptr(),
                    out.len(),
                )
            }
        }
    }
    fn bar() -> RuiShellBar {
        RuiShellBar {
            version: 2,
            kind: 5,
            width: 180,
            height: 86,
            count: 1,
            panel: 0x223344,
            foreground: 0xffffff,
            accent: 0xaa2200,
            border: 0x123456,
        }
    }
    fn edit(len: usize) -> RuiShellItemV2 {
        RuiShellItemV2 {
            x: 6,
            y: 3,
            w: 155,
            h: 30,
            role: 5,
            flags: 16 | 32 | 64,
            text_len: len as u32,
            foreground: 0xff0000,
            selection_bg: 0x0088dd,
            selection_fg: 0x00ff00,
            caret_color: 0xffff00,
            ..Default::default()
        }
    }
    #[test]
    fn long_edit_autoscroll_matches_map_and_selection_ink() {
        let f = Fixture::new();
        let text = format!("{} é e\u{301} אב End", "narrow Wider ".repeat(8));
        let mut item = edit(text.len());
        item.focus = text.len() as u32;
        item.anchor = item.focus - 3;
        item.scroll_x = -1;
        let mut pixels = vec![0; 180 * 86];
        assert_eq!(f.draw(&item, text.as_bytes(), &mut pixels), 1);
        let mut stops = vec![RuiShellStop::default(); text.len() + 1];
        let count = f.stops(&item, text.as_bytes(), &mut stops);
        assert!(count > 72);
        stops.truncate(count as usize);
        assert_eq!(stops[0].byte, 0);
        assert!(stops[0].x < 0);
        assert!(stops.windows(2).all(|p| p[0].byte < p[1].byte));
        assert!(stops.iter().all(|s| text.is_char_boundary(s.byte as usize)));
        assert!(!stops.iter().any(|s| s.byte == text.find('\u{301}').unwrap() as u32));
        let last = stops.last().unwrap();
        assert_eq!(last.byte, item.focus);
        assert!((150..158).contains(&last.x));
        assert_eq!(pixels[(last.y + 2) as usize * 180 + last.x as usize], item.caret_color);
        assert!(pixels.contains(&item.selection_bg));
        assert!(pixels.iter().any(|&p| p >> 16 == 0 && ((p >> 8) & 255) > 230 && (p & 255) < 32));
        item.focus = 0;
        item.anchor = 0;
        assert_eq!(f.draw(&item, text.as_bytes(), &mut pixels), 1);
        assert_eq!(f.stops(&item, text.as_bytes(), &mut stops), count);
        assert_eq!(stops[0].x, 16);
        assert_eq!(pixels[(stops[0].y + 2) as usize * 180 + 16], item.caret_color);
    }
    #[test]
    fn transcript_wraps_and_paints_tail_after_byte_72() {
        let f = Fixture::new();
        let text = format!("{}Tail", " ".repeat(79));
        let item = RuiShellItemV2 {
            x: 1,
            y: 1,
            w: 158,
            h: 84,
            role: 6,
            flags: 128 | 16,
            text_len: text.len() as u32,
            foreground: 0xe83391,
            ..Default::default()
        };
        let mut pixels = vec![0; 180 * 86];
        let words = "a line that wraps across multiple rows ".repeat(3);
        assert_eq!(
            f.draw(&RuiShellItemV2 { text_len: words.len() as u32, ..item }, words.as_bytes(), &mut pixels),
            1
        );
        assert!(pixels[180 * 24..180 * 46].iter().any(|p| (p >> 16) > 160));
        assert_eq!(f.draw(&item, text.as_bytes(), &mut pixels), 1);
        let tail = pixels.clone();
        let spaces = " ".repeat(text.len());
        assert_eq!(f.draw(&item, spaces.as_bytes(), &mut pixels), 1);
        assert!(pixels.iter().zip(tail).filter(|(a, b)| **a != *b).count() > 10);
    }
    #[test]
    fn invalid_ranges_and_short_map_are_atomic() {
        let f = Fixture::new();
        let text = "aé";
        let base = edit(text.len());
        let mut pixels = vec![0xdeadbeef; 180 * 86];
        for entry in [
            RuiShellItemV2 { focus: 2, ..base },
            RuiShellItemV2 { text_offset: u32::MAX, ..base },
            RuiShellItemV2 { flags: 32 | 128, ..base },
        ] {
            assert_eq!(f.draw(&entry, text.as_bytes(), &mut pixels), 0);
        }
        assert_eq!(f.draw(&base, &[97, 255, 66], &mut pixels), 0);
        assert_eq!(f.draw(&base, b"a\nb", &mut pixels), 0);
        assert!(pixels.iter().all(|&p| p == 0xdeadbeef));
        let sentinel = RuiShellStop { byte: 99, x: 77, y: 88, h: 66 };
        let mut short = [sentinel];
        assert_eq!(f.stops(&base, text.as_bytes(), &mut short), 3);
        assert_eq!(short, [sentinel]);
        let empty = edit(0);
        assert_eq!(f.stops(&empty, b"", &mut short), 1);
        assert_eq!(short[0].byte, 0);
        assert!(short[0].h > 0);
    }
    #[test]
    fn cropped_view_preserves_glyphs_edges_and_stride() {
        let ctx = Fixture::new();
        let item = edit(5);
        let mut full = vec![0; 180 * 86];
        assert_eq!(ctx.draw(&item, b"Hello", &mut full), 1);
        for view in [RuiShellView { x: 0, y: 0, w: 31, h: 86 }, RuiShellView { x: 31, y: 11, w: 149, h: 75 }]
        {
            let stride = view.w as usize + 3;
            let mut tile = vec![0xabcdef01; stride * view.h as usize];
            assert_eq!(
                unsafe {
                    rui_shell_render_view_v2(
                        ctx.0,
                        &bar(),
                        &item,
                        b"Hello".as_ptr(),
                        5,
                        view,
                        tile.as_mut_ptr(),
                        tile.len(),
                        stride,
                    )
                },
                1
            );
            for (dy, row) in tile.chunks_exact(stride).enumerate() {
                let start = (dy + view.y as usize) * 180 + view.x as usize;
                for (&pixel, &reference) in row[..view.w as usize].iter().zip(&full[start..]) {
                    for shift in [0, 8, 16] {
                        assert!(((pixel >> shift) & 255u32).abs_diff((reference >> shift) & 255u32) <= 1);
                    }
                }
                assert_eq!(&row[view.w as usize..], &[0xabcdef01; 3]);
            }
        }
        let large = RuiShellBar { width: 3840, height: 2160, count: 0, ..bar() };
        let text = b"Hello";
        let logical = RuiShellBar { count: 1, ..large };
        let mut stops = [RuiShellStop::default(); 6];
        assert_eq!(
            unsafe { rui_shell_stops_v2(ctx.0, &logical, &item, text.as_ptr(), 5, stops.as_mut_ptr(), 6) },
            6
        );
        assert_eq!(stops.last().unwrap().byte, 5);
        let mut tiny = [0; 4];
        for (x, result) in [(3838, 1), (3839, 0), (u32::MAX, 0)] {
            let view = RuiShellView { x, y: 2158, w: 2, h: 2 };
            assert_eq!(
                unsafe {
                    rui_shell_render_view_v2(
                        ctx.0,
                        &large,
                        ptr::null(),
                        ptr::null(),
                        0,
                        view,
                        tiny.as_mut_ptr(),
                        4,
                        2,
                    )
                },
                result
            );
        }
        assert_eq!(tiny, [large.panel, large.border, large.border, large.border]);
    }

    #[test]
    fn supplied_font_owns_bytes_and_changes_glyphs_and_metrics() {
        let mut bytes =
            include_bytes!("../../../crates/remedy-ui-fonts/fonts/AhmiPixel-Regular.ttf").to_vec();
        let alt = Fixture(unsafe { crate::rui_shell_create_with_font(bytes.as_ptr(), bytes.len()) });
        assert!(!alt.0.is_null());
        bytes.fill(0);
        assert!(unsafe { crate::rui_shell_create_with_font(bytes.as_ptr(), bytes.len()) }.is_null());
        drop(bytes);
        let default = Fixture::new();
        let text = b"Wide!";
        let item = edit(text.len());
        let (mut pixels_a, mut pixels_b) = (vec![0; 180 * 86], vec![0; 180 * 86]);
        assert_eq!(alt.draw(&item, text, &mut pixels_a), 1);
        assert_eq!(default.draw(&item, text, &mut pixels_b), 1);
        assert_ne!(pixels_a, pixels_b);
        let (mut stops_a, mut stops_b) = ([RuiShellStop::default(); 6], [RuiShellStop::default(); 6]);
        assert_eq!(alt.stops(&item, text, &mut stops_a), 6);
        assert_eq!(default.stops(&item, text, &mut stops_b), 6);
        assert_ne!(stops_a[5].x, stops_b[5].x);
    }
}
