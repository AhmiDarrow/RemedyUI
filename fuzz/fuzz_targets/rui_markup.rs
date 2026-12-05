//! `.rui` markup from a person's layout or a shared file: parsed, then checked.
#![no_main]
use libfuzzer_sys::fuzz_target;
use remedy_ui_widgets::rui::{Markup, Scope, Widgets, check};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else { return };
    if let Ok(m) = Markup::parse("fuzz.rui", src) {
        let _ = check(&m, &Scope::new(), &Widgets::new());
    }
});
