//! A Matroska or WebM file, read for its text subtitle tracks.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = remedy_ui_media_playback::fuzzing::matroska(data);
});
