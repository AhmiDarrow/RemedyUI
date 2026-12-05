//! What a sandboxed script widget hands the host: any JSON, described into elements.
#![no_main]
use libfuzzer_sys::fuzz_target;
use remedy_ui_engine::script::{Limits, describe, manifest};

fuzz_target!(|data: &[u8]| {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(data) else { return };
    let _ = describe(&v, &Limits::default());
    let _ = manifest(&v);
});
