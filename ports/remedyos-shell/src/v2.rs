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
    let Some(needed) = bar.output_len(2, words, stride) else {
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
    i32::from(unsafe { &mut *ctx }.paint(bar, records.into_iter(), dest, stride))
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
    if !bar.valid(2) || item.flags & EDIT == 0 {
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
}
