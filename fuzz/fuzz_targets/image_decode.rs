//! Image bytes from other people (messages, avatars, documents), decoded at a small shown size
//! and at full size within the default pixel cap.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = remedy_ui_media::media_image::dimensions(data);
    let _ = remedy_ui_media::media_image::decode(data, Some((64, 64)));
    let _ = remedy_ui_media::media_image::decode(data, None);
});
