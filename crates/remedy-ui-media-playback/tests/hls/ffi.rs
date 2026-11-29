use std::path::Path;
use std::sync::Arc;

use remedy_ui_media_playback::{MediaHost, portable_native_host};

pub(super) fn portable_test_host() -> Arc<dyn MediaHost> {
    let library = std::env::var_os("REMEDY_TEST_PORTABLE_LIBAV")
        .unwrap_or_else(|| unreachable!("point REMEDY_TEST_PORTABLE_LIBAV at the trusted decoder shim"));
    // SAFETY: this opt-in test uses a shim built expressly for the test from the matching source.
    unsafe { portable_native_host(Path::new(&library)) }
        .unwrap_or_else(|error| unreachable!("load the portable HLS host: {error}"))
}
