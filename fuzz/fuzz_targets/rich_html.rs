//! HTML pasted from another program, turned into allowed spans, and written back out.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let html = String::from_utf8_lossy(data);
    let doc = remedy_ui_text::from_html(&html);
    let _ = remedy_ui_text::to_html(&doc);
});
