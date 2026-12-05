//! An HLS playlist from a server (master or media).
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = remedy_ui_media_playback::fuzzing::hls_playlist(&text);
});
