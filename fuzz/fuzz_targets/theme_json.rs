//! A shared theme file, inspected before it is applied.
#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(json) = std::str::from_utf8(data) else { return };
    let _ = remedy_ui_widgets::customize::inspect_theme(json);
});
