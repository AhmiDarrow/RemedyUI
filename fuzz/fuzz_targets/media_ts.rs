//! An MPEG-TS segment from an HLS server, taken apart for the decoders.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = remedy_ui_media_playback::fuzzing::ts_segment(data);
});
