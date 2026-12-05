//! A subtitle file beside a video, in each format.
#![no_main]
use libfuzzer_sys::fuzz_target;
use remedy_ui_media_playback::{SubtitleFormat, parse_subtitles};

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    for f in [SubtitleFormat::WebVtt, SubtitleFormat::Srt, SubtitleFormat::Ass] {
        for cue in parse_subtitles(&text, f) {
            assert!(cue.end >= cue.start || cue.end == std::time::Duration::ZERO, "{cue:?}");
        }
    }
});
