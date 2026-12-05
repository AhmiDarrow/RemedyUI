//! An MP4 file, whole and as a download under way.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = remedy_ui_media_playback::fuzzing::mp4(data);
});
