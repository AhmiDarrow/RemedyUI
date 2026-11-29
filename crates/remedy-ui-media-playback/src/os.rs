//! The platform's decoders and sound outputs: the only code here that calls the operating
//! system, and the only place unsafe code is allowed.

use std::sync::Arc;

use crate::host::{MediaError, MediaHost};

#[cfg(target_os = "android")]
mod android;
#[cfg(windows)]
mod d3d11;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod gst_dmabuf;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod gst_leaks;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod gstreamer;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod gstreamer_hls;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod gstreamer_stream;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod pulse_capture;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) mod web;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub(crate) use web::decode_audio;
#[cfg(windows)]
mod windows;

/// Platform objects alive (Media Foundation starts, D3D11 devices, pictures on the GPU): debug
/// builds count them, so tests can tell a drop or an error path left none behind.
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// One counted platform object, held as a field of what it counts.
#[cfg_attr(not(any(windows, feature = "keep-awake")), allow(dead_code))]
pub(crate) struct Live;

#[cfg_attr(not(any(windows, feature = "keep-awake")), allow(dead_code))]
impl Live {
    pub(crate) fn new() -> Live {
        if cfg!(debug_assertions) {
            LIVE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        Live
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        if cfg!(debug_assertions) {
            LIVE.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// This program's name where the system lists who holds the screen on or records sound: the
/// executable's, since nothing else names the app here.
#[cfg(any(
    feature = "keep-awake",
    all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))
))]
pub(crate) fn app_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "RemedyUI".to_owned())
}

pub(crate) fn live_objects() -> usize {
    let live = LIVE.load(std::sync::atomic::Ordering::SeqCst);
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    let live = live + gst_leaks::traced_elements();
    live
}

/// Decoder D3D11 devices made from now on are kept for [`live_d3d_objects`] (Windows).
pub(crate) fn watch_d3d_devices() {
    #[cfg(windows)]
    d3d11::watch();
}

/// The D3D11 debug layer's lines for objects alive on decoder devices beyond the devices
/// themselves (Windows, `REMEDY_D3D_DEBUG=1`); empty elsewhere.
pub(crate) fn live_d3d_objects() -> (usize, Vec<String>) {
    #[cfg(windows)]
    {
        d3d11::live_objects_report()
    }
    #[cfg(not(windows))]
    {
        (0, Vec::new())
    }
}

/// The threads this process runs: each one's name, and where the platform says, the module
/// it started in.
pub(crate) fn process_threads() -> Vec<(String, String)> {
    #[cfg(windows)]
    {
        windows::process_threads()
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let name = |t: std::fs::DirEntry| std::fs::read_to_string(t.path().join("comm")).unwrap_or_default();
        std::fs::read_dir("/proc/self/task")
            .map(|d| d.flatten().map(|t| (name(t).trim_end().to_owned(), String::new())).collect())
            .unwrap_or_default()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
    {
        Vec::new()
    }
}

#[cfg(all(feature = "portable-libav", any(windows, all(unix, not(target_os = "ios")))))]
mod portable_libav;

/// Creates a platform media host that uses the RemedyUI portable codec library for HLS.
/// Other media sources, networking, and audio output still use the platform host.
/// Pass this host to [`crate::Player::open`] or [`crate::Player::empty`].
///
/// # Safety
///
/// `library` must be the absolute path to a trusted native build of the matching
/// `portable-libav` shim. Loading a native library can run arbitrary code.
#[cfg(all(feature = "portable-libav", any(windows, all(unix, not(target_os = "ios")))))]
pub unsafe fn portable_native_host(library: &std::path::Path) -> Result<Arc<dyn MediaHost>, MediaError> {
    // SAFETY: the caller promises a trusted shim with our ABI.
    let lib = unsafe { portable_libav::Library::load(library)? };
    native_host(NativeHlsCodec::Portable(lib))
}

#[cfg(any(windows, all(unix, not(target_os = "ios"))))]
#[derive(Default)]
pub(crate) enum NativeHlsCodec {
    #[default]
    Platform,
    #[cfg(feature = "portable-libav")]
    Portable(Arc<portable_libav::Library>),
}

#[cfg(any(windows, all(unix, not(target_os = "ios"))))]
impl NativeHlsCodec {
    fn open(
        &self,
        url: &str,
        fetch: Box<dyn crate::hls::Fetch>,
        spare: &crate::hls::Spare,
        platform: impl FnOnce() -> Result<Box<dyn crate::hls::Elementary>, MediaError>,
    ) -> Result<Box<dyn crate::Decoder>, MediaError> {
        crate::hls::open(url, fetch, spare, || match self {
            Self::Platform => platform(),
            #[cfg(feature = "portable-libav")]
            Self::Portable(library) => Ok(Box::new(portable_libav::PortableElementary::new(library.clone()))),
        })
    }
}

#[cfg(any(windows, all(unix, not(target_os = "ios"))))]
pub(crate) fn native_host(codec: NativeHlsCodec) -> Result<Arc<dyn MediaHost>, MediaError> {
    #[cfg(windows)]
    {
        windows::host(codec)
    }
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    {
        gstreamer::host(codec)
    }
    #[cfg(target_os = "macos")]
    {
        macos::host(codec)
    }
    #[cfg(target_os = "android")]
    {
        android::host(codec)
    }
}

pub(crate) fn platform_host(backend: crate::WebBackend) -> Result<Arc<dyn MediaHost>, MediaError> {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    let _ = backend;
    #[cfg(any(windows, all(unix, not(target_os = "ios"))))]
    {
        native_host(NativeHlsCodec::default())
    }
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        web::host(backend)
    }
    #[cfg(any(
        target_os = "ios",
        not(any(windows, unix, all(target_arch = "wasm32", target_os = "unknown")))
    ))]
    {
        Err(MediaError::Unsupported(
            "this platform has no media backend yet (iOS arrives with its bridge)".into(),
        ))
    }
}
