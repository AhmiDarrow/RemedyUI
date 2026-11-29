//! The example's JNI entry point: all of its unsafe code.

use std::ffi::c_void;
use std::time::Duration;

use remedy_ui_media_playback::{MediaSource, Sample, platform_host};

#[cfg(feature = "portable-libav")]
fn check_portable_decode(
    host: &dyn remedy_ui_media_playback::MediaHost,
    source: &MediaSource,
    sample_rate: u32,
    expected: (usize, usize),
) -> Result<remedy_ui_media_playback::AudioFormat, String> {
    use remedy_ui_media_playback::PixelFormat;

    let mut decoder = host.open(source).map_err(|error| error.to_string())?;
    let format = decoder.info().audio.ok_or("portable decoder did not report audio")?;
    if (format.sample_rate, format.channels) != (sample_rate, 2) {
        return Err(format!("unexpected portable audio format: {format:?}"));
    }
    let (mut pictures, mut audio) = (0, 0);
    while let Some(sample) = decoder.read().map_err(|error| error.to_string())? {
        match sample {
            Sample::Video { picture, .. } => {
                if picture.format != PixelFormat::I420
                    || (picture.width, picture.height) != (176, 100)
                    || picture.data.is_empty()
                {
                    return Err("the portable decoder returned an invalid I420 picture".into());
                }
                pictures += 1;
            }
            Sample::Audio { samples, .. } => {
                if samples.is_empty() || samples.len() % usize::from(format.channels) != 0 {
                    return Err("the portable decoder returned invalid PCM".into());
                }
                audio += 1;
            }
            _ => {}
        }
    }
    if (pictures, audio) != expected {
        return Err(format!("expected {expected:?} pictures and audio blocks, got ({pictures}, {audio})"));
    }
    decoder.seek(Duration::ZERO).map_err(|error| error.to_string())?;
    if !decoder
        .read()
        .map_err(|error| error.to_string())?
        .is_some_and(|sample| sample.at() < Duration::from_millis(100))
    {
        return Err("the portable decoder did not restart after seeking".into());
    }
    Ok(format)
}

#[cfg(feature = "portable-libav")]
fn check_portable(port: i32, library: &std::path::Path) -> Result<(), String> {
    use remedy_ui_media_playback::{PlaybackState, Player, PlayerOptions, portable_native_host};

    // This diagnostic loads the tested, matching shim supplied to the script.
    let host = unsafe { portable_native_host(library) }.map_err(|error| error.to_string())?;
    let source = |fixture| MediaSource::url(format!("https://127.0.0.1:{port}/plain/{fixture}/index.m3u8"));
    let aac = source("aac");
    let format = check_portable_decode(host.as_ref(), &aac, 48_000, (75, 142))
        .map_err(|error| format!("AAC: {error}"))?;
    check_portable_decode(host.as_ref(), &source("mp3"), 44_100, (50, 78))
        .map_err(|error| format!("MP3: {error}"))?;

    let theme = remedy_ui_widgets::themes::ThemeChoice::default().resolve(None, false);
    let ui = remedy_ui_engine::view::Ui::new(
        theme.clone(),
        remedy_ui_widgets::themes::sheet(&theme),
        remedy_ui_text::FontCollection::new(),
    );
    let player = Player::open(&ui, host, aac, PlayerOptions::default());
    player.set_volume(0.0);
    let wait_for = |state| {
        let start = std::time::Instant::now();
        while player.state() != state {
            let _ = remedy_ui_core::reactive::run_posted();
            if let Some(error) = player.error() {
                return Err(format!("portable player failed: {error}"));
            }
            if start.elapsed() >= Duration::from_secs(20) {
                return Err(format!("portable player did not reach {state:?}: {:?}", player.state()));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    };
    wait_for(PlaybackState::Paused)?;
    if player.info().and_then(|info| info.audio) != Some(format) {
        return Err("portable player reported a different PCM format".into());
    }
    player.play();
    wait_for(PlaybackState::Ended)?;
    player.seek(Duration::ZERO);
    wait_for(PlaybackState::Paused)?;
    player.play();
    wait_for(PlaybackState::Ended)
}

/// Plays `url` to the end: the pictures and the sound's length, or what went wrong.
fn play(url: &str) -> Result<(usize, Duration), String> {
    let host = platform_host().map_err(|e| format!("no platform host: {e}"))?;
    let mut d = host.open(&MediaSource::Url(url.into())).map_err(|e| format!("opening: {e}"))?;
    let format = d.info().audio.ok_or("no sound in the info")?;
    let (mut pictures, mut frames) = (0, 0u64);
    while let Some(s) = d.read().map_err(|e| format!("reading: {e}"))? {
        match s {
            Sample::Video { picture, .. } => {
                if (picture.width, picture.height) != (176, 100) {
                    return Err(format!("a {}x{} picture", picture.width, picture.height));
                }
                pictures += 1;
            }
            Sample::Audio { samples, .. } => frames += samples.len() as u64 / u64::from(format.channels),
            _ => {}
        }
    }
    Ok((pictures, format.duration_of(frames)))
}

/// Each check by name: the clip over https, from a server 5 s slow to answer each request
/// (within the 12 s allowed for a first byte), and from one whose segment stalls half way
/// for 4 s (past the 2.5 s allowed, so it is fetched again). How many failed.
#[unsafe(no_mangle)]
pub extern "C" fn Java_HlsCheck_run(_env: *mut c_void, _class: *mut c_void, port: i32) -> i32 {
    #[cfg(feature = "portable-libav")]
    if let Some(library) = std::env::var_os("REMEDY_TEST_PORTABLE_LIBAV") {
        return match check_portable(port, std::path::Path::new(&library)) {
            Ok(()) => {
                eprintln!(
                    "hls-https-check: portable: H.264 with AAC (75/142) and MP3 (50/78), player replay after seek ok"
                );
                0
            }
            Err(error) => {
                eprintln!("hls-https-check: portable: FAILED {error}");
                1
            }
        };
    }
    let mut failed = 0;
    for name in ["plain", "slow", "stall"] {
        let url = format!("https://127.0.0.1:{port}/{name}/aac/index.m3u8");
        let started = std::time::Instant::now();
        let got = play(&url);
        let ok = matches!(got, Ok((75, sound)) if sound > Duration::from_millis(2900));
        eprintln!(
            "hls-https-check: {name}: {} {got:?} in {:?}",
            if ok { "ok" } else { "FAILED" },
            started.elapsed()
        );
        failed += i32::from(!ok);
    }
    let got = drop_mid_fetch(&format!("https://127.0.0.1:{port}/drop/aac/index.m3u8"));
    eprintln!("hls-https-check: drop: {} {got:?}", if got.is_ok() { "ok" } else { "FAILED" });
    failed + i32::from(got.is_err())
}

/// The ids of the threads this process runs (Rust's go unnamed here, so ids it is).
fn threads() -> std::collections::HashSet<String> {
    std::fs::read_dir("/proc/self/task")
        .map(|d| d.flatten().map(|t| t.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default()
}

/// Opens `url` (a server 5 s slow to answer), drops the decoder and host while the next
/// segment is being fetched, and waits for the threads that came with it to go: all but
/// the server's, asleep on that request. How long that took, or what stayed.
fn drop_mid_fetch(url: &str) -> Result<Duration, String> {
    let host = platform_host().map_err(|e| format!("no platform host: {e}"))?;
    let before = threads();
    let mut d = host.open(&MediaSource::Url(url.into())).map_err(|e| format!("opening: {e}"))?;
    // Starts the next segment's fetch.
    let _ = d.buffered();
    std::thread::sleep(Duration::from_millis(500));
    let new: Vec<String> = threads().difference(&before).cloned().collect();
    let left = || {
        let now = threads();
        new.iter().filter(|t| now.contains(*t)).count()
    };
    let dropped = std::time::Instant::now();
    drop(d);
    // The host keeps one set of elementary decoders for reuse. Release it before counting.
    drop(host);
    while left() > 1 {
        if dropped.elapsed() > Duration::from_secs(2) {
            return Err(format!("{} of its {} threads still running 2 s after the drop", left(), new.len()));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(dropped.elapsed())
}
