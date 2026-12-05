//! CSS gradients from theme files and markup.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(css) = std::str::from_utf8(data) else { return };
    let _ = remedy_ui_core::style::Gradient::parse(css);
});
