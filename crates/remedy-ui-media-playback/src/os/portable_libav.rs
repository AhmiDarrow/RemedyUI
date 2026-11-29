//! Native access to the independently built decoder-only shim.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::time::Duration;

use crate::hls::{AudioCodec, AudioConfig, Elementary, Unit, VideoConfig};
use crate::{AudioFormat, MediaError, Picture, PixelFormat, Sample, YuvMatrix};

const OK: i32 = 0;
const AGAIN: i32 = 1;
const END: i32 = 2;
const H264: u32 = 1;
const AAC: u32 = 2;
const MP3: u32 = 3;

#[repr(C)]
#[derive(Default)]
struct VideoInfo {
    width: u32,
    height: u32,
    format: u32,
    full_range: u32,
    matrix: u32,
}

#[repr(C)]
#[derive(Default)]
struct AudioInfo {
    sample_rate: u32,
    channels: u32,
    frames: u32,
}

type Handle = *mut c_void;
type Status = unsafe extern "C" fn(Handle) -> i32;

pub(crate) struct Library {
    _library: libloading::Library,
    open: unsafe extern "C" fn(u32, *const u8, u32, *mut Handle) -> i32,
    close: unsafe extern "C" fn(Handle),
    submit: unsafe extern "C" fn(Handle, *const u8, u32, i64, i64) -> i32,
    drain: Status,
    flush: unsafe extern "C" fn(Handle),
    receive: Status,
    timestamp: unsafe extern "C" fn(Handle) -> i64,
    get_video: unsafe extern "C" fn(Handle, *mut VideoInfo) -> i32,
    get_audio: unsafe extern "C" fn(Handle, *mut AudioInfo) -> i32,
    copy_plane: unsafe extern "C" fn(Handle, u32, *mut u8, u32) -> i32,
    copy_audio: unsafe extern "C" fn(Handle, *mut f32, u32) -> i32,
}

impl Library {
    pub(crate) unsafe fn load(path: &Path) -> Result<Arc<Self>, MediaError> {
        if !path.is_absolute() {
            return Err(MediaError::Unsupported("the portable codec library path must be absolute".into()));
        }
        let failed =
            |error| MediaError::Unsupported(format!("could not load the portable codec shim: {error}"));
        // SAFETY: our public boundary requires a trusted library implementing this ABI.
        #[cfg(windows)]
        let library = unsafe {
            use windows::Win32::System::LibraryLoader::{
                LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            };
            libloading::os::windows::Library::load_with_flags(
                path,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR.0 | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS.0,
            )
            .map(libloading::Library::from)
            .map_err(failed)?
        };
        #[cfg(not(windows))]
        let library = unsafe { libloading::Library::new(path).map_err(failed)? };
        unsafe fn symbol<T: Copy>(library: &libloading::Library, name: &[u8]) -> Result<T, MediaError> {
            // SAFETY: the caller chooses the signature matching the installed shim's ABI.
            unsafe { library.get::<T>(name) }.map(|function| *function).map_err(|error| {
                let name = String::from_utf8_lossy(name);
                MediaError::Unsupported(format!("portable codec shim is missing {name}: {error}"))
            })
        }
        // SAFETY: these signatures follow remedy_avcodec.h and _library keeps them loaded.
        Ok(Arc::new(unsafe {
            Self {
                open: symbol(&library, b"ru_av_open")?,
                close: symbol(&library, b"ru_av_close")?,
                submit: symbol(&library, b"ru_av_submit")?,
                drain: symbol(&library, b"ru_av_drain")?,
                flush: symbol(&library, b"ru_av_flush")?,
                receive: symbol(&library, b"ru_av_receive")?,
                timestamp: symbol(&library, b"ru_av_timestamp")?,
                get_video: symbol(&library, b"ru_av_get_video")?,
                get_audio: symbol(&library, b"ru_av_get_audio")?,
                copy_plane: symbol(&library, b"ru_av_copy_plane")?,
                copy_audio: symbol(&library, b"ru_av_copy_audio")?,
                _library: library,
            }
        }))
    }
}

fn codec_error(operation: &str, status: i32) -> MediaError {
    let message = format!("portable codec {operation} returned {status}");
    match status {
        -1 => MediaError::Format(message),
        -2 => MediaError::Unsupported(message),
        _ => MediaError::Decode(message),
    }
}

fn checked(operation: &str, status: i32) -> Result<(), MediaError> {
    if status == OK { Ok(()) } else { Err(codec_error(operation, status)) }
}

/// Owns one decoder. Only the decoding thread drives its packet/frame API.
struct Stream {
    library: Arc<Library>,
    handle: NonNull<c_void>,
    video: bool,
}

// SAFETY: a decoder is exclusively owned and all calls require mutable access. The shim
// permits transfer between threads, as with an AVCodecContext owned by one caller at a time.
unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: this handle was opened once, belongs to us and has not been closed.
        unsafe { (self.library.close)(self.handle.as_ptr()) }
    }
}

impl Stream {
    fn open(library: Arc<Library>, codec: u32, extra: &[u8]) -> Result<Self, MediaError> {
        let mut handle = std::ptr::null_mut();
        let size = u32::try_from(extra.len()).map_err(|_| codec_error("header", -1))?;
        // SAFETY: extra's length fits the ABI. The shim copies it and writes the result.
        checked("open", unsafe { (library.open)(codec, extra.as_ptr(), size, &mut handle) })?;
        let handle = NonNull::new(handle).ok_or_else(|| codec_error("open returned a null handle", -4))?;
        Ok(Self { library, handle, video: codec == H264 })
    }

    fn submit(&mut self, data: &[u8], pts: Duration, dts: Duration) -> Result<i32, MediaError> {
        let size = u32::try_from(data.len()).map_err(|_| codec_error("packet", -1))?;
        let micros =
            |time: Duration| i64::try_from(time.as_micros()).map_err(|_| codec_error("timestamp", -1));
        let (pts, dts) = (micros(pts)?, micros(dts)?);
        // SAFETY: this is our live handle and data's length was checked. The shim copies it.
        Ok(unsafe { (self.library.submit)(self.handle.as_ptr(), data.as_ptr(), size, pts, dts) })
    }

    fn drain(&mut self) -> i32 {
        // SAFETY: the live decoder belongs to us.
        unsafe { (self.library.drain)(self.handle.as_ptr()) }
    }

    fn flush(&mut self) {
        // SAFETY: the live decoder belongs to us.
        unsafe { (self.library.flush)(self.handle.as_ptr()) }
    }

    fn sample(&mut self, audio_format: &mut Option<AudioFormat>) -> Result<Option<Sample>, MediaError> {
        let handle = self.handle.as_ptr();
        // SAFETY: our decoder is live. Its frame remains available until the next receive/flush.
        match unsafe { (self.library.receive)(handle) } {
            AGAIN | END => return Ok(None),
            status => checked("receive", status)?,
        }
        // SAFETY: the successful receive above exposed this frame's timestamp.
        let timestamp = unsafe { (self.library.timestamp)(handle) };
        if timestamp == i64::MIN {
            return Err(codec_error("output is missing its timestamp", -4));
        }
        let at = Duration::from_micros(timestamp.max(0) as u64);
        if self.video {
            let picture = self.picture()?;
            Ok(Some(Sample::Video { at, duration: None, picture }))
        } else {
            Ok(Some(Sample::Audio { at, samples: self.audio(audio_format)? }))
        }
    }

    fn picture(&mut self) -> Result<Picture, MediaError> {
        let mut info = VideoInfo::default();
        // SAFETY: a successful receive made the frame available and info is writable.
        checked("video metadata", unsafe { (self.library.get_video)(self.handle.as_ptr(), &mut info) })?;
        let format = match info.format {
            1 => PixelFormat::I420,
            2 => PixelFormat::Nv12,
            _ => return Err(codec_error("video pixel format", -2)),
        };
        if !(1..=4096).contains(&info.width) || !(1..=4096).contains(&info.height) {
            return Err(codec_error("video dimensions", -2));
        }
        let sizes = format.plane_sizes(info.width, info.height);
        let mut bytes = vec![0; sizes.iter().map(|&(w, h, b)| (w * h * b) as usize).sum()];
        let mut tail = bytes.as_mut_slice();
        for (plane, (w, h, stride)) in sizes.into_iter().enumerate() {
            let len = w * h * stride;
            let (target, rest) = tail.split_at_mut(len as usize);
            // SAFETY: target is sized for the complete plane and the frame remains live.
            checked("copy video", unsafe {
                (self.library.copy_plane)(self.handle.as_ptr(), plane as u32, target.as_mut_ptr(), len)
            })?;
            tail = rest;
        }
        let mut picture = Picture::packed(info.width, info.height, format, bytes);
        picture.full_range = info.full_range != 0;
        picture.matrix = if info.matrix == 601 { YuvMatrix::Bt601 } else { YuvMatrix::Bt709 };
        Ok(picture)
    }

    fn audio(&mut self, format: &mut Option<AudioFormat>) -> Result<Vec<f32>, MediaError> {
        let mut info = AudioInfo::default();
        // SAFETY: a successful receive made the frame available and info is writable.
        checked("audio metadata", unsafe { (self.library.get_audio)(self.handle.as_ptr(), &mut info) })?;
        if info.sample_rate == 0 || !(1..=32).contains(&info.channels) || !(1..=65_536).contains(&info.frames)
        {
            return Err(codec_error("audio format", -2));
        }
        let actual = AudioFormat::new(info.sample_rate, info.channels as u16);
        if format.is_some_and(|known| known != actual) {
            return Err(MediaError::Unsupported(
                "portable codec audio format changed during the stream".into(),
            ));
        }
        let len = info.frames * info.channels;
        let mut samples = vec![0.0; len as usize];
        // SAFETY: samples has room for every interleaved float and the frame remains live.
        checked("copy audio", unsafe {
            (self.library.copy_audio)(self.handle.as_ptr(), samples.as_mut_ptr(), len)
        })?;
        *format = Some(actual);
        Ok(samples)
    }
}

pub(crate) struct PortableElementary {
    library: Arc<Library>,
    video: Option<Stream>,
    audio: Option<Stream>,
    format: Option<AudioFormat>,
    queued: VecDeque<Sample>,
}

impl PortableElementary {
    pub(crate) fn new(library: Arc<Library>) -> Self {
        Self { library, video: None, audio: None, format: None, queued: VecDeque::new() }
    }
}

impl Elementary for PortableElementary {
    fn configure(
        &mut self,
        video: Option<&VideoConfig>,
        audio: Option<&AudioConfig>,
    ) -> Result<(), MediaError> {
        self.video = video.map(|_| Stream::open(self.library.clone(), H264, &[])).transpose()?;
        self.audio = audio
            .map(|config| {
                let (codec, extra) = match &config.codec {
                    AudioCodec::Aac { asc } => (AAC, asc.as_slice()),
                    AudioCodec::Mp3 => (MP3, &[][..]),
                };
                Stream::open(self.library.clone(), codec, extra)
            })
            .transpose()?;
        self.format = None;
        self.queued.clear();
        Ok(())
    }

    fn push(&mut self, unit: Unit) -> Result<(), MediaError> {
        let (stream, data, pts, dts) = match unit {
            Unit::Video { pts, dts, data, .. } => (self.video.as_mut(), data, pts, dts),
            Unit::Audio { pts, data } => (self.audio.as_mut(), data, pts, pts),
        };
        let stream = stream.ok_or_else(|| codec_error("packet has no configured stream", -1))?;
        loop {
            let status = stream.submit(&data, pts, dts)?;
            if status != AGAIN {
                return checked("submit", status);
            }
            let sample = stream
                .sample(&mut self.format)?
                .ok_or_else(|| codec_error("decoder made no progress", -4))?;
            self.queued.push_back(sample);
        }
    }

    fn pull(&mut self) -> Result<Option<Sample>, MediaError> {
        if let Some(sample) = self.queued.pop_front() {
            return Ok(Some(sample));
        }
        for stream in [self.video.as_mut(), self.audio.as_mut()].into_iter().flatten() {
            if let Some(sample) = stream.sample(&mut self.format)? {
                return Ok(Some(sample));
            }
        }
        Ok(None)
    }

    fn end(&mut self) -> Result<(), MediaError> {
        for stream in [self.video.as_mut(), self.audio.as_mut()].into_iter().flatten() {
            loop {
                match stream.drain() {
                    OK | END => break,
                    AGAIN => {
                        let sample = stream
                            .sample(&mut self.format)?
                            .ok_or_else(|| codec_error("draining decoder made no progress", -4))?;
                        self.queued.push_back(sample);
                    }
                    status => return Err(codec_error("drain", status)),
                }
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), MediaError> {
        self.queued.clear();
        for stream in [self.video.as_mut(), self.audio.as_mut()].into_iter().flatten() {
            stream.flush();
        }
        Ok(())
    }

    fn audio_format(&self) -> Option<AudioFormat> {
        self.format
    }

    fn probe_audio(&self) -> bool {
        self.audio.is_some()
    }
}
