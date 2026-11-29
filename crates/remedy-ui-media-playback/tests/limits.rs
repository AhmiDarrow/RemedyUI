//! The app sets the bounds playback works within. Its own test binary: the bounds are the
//! process's, so no other test sees them changed.

#![cfg(not(target_arch = "wasm32"))]

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use remedy_ui_engine::view::Ui;
use remedy_ui_media_playback::*;
use remedy_ui_text::FontCollection;

static LIMITS_TEST: Mutex<()> = Mutex::new(());

struct Nothing;

impl MediaHost for Nothing {
    fn name(&self) -> &str {
        "nothing"
    }
    fn open(&self, _: &MediaSource) -> Result<Box<dyn Decoder>, MediaError> {
        Err(MediaError::NotFound("nothing to open".into()))
    }
    fn audio_output(&self, _: AudioFormat) -> Result<Box<dyn AudioOutput>, MediaError> {
        Err(MediaError::Device("no device".into()))
    }
}

#[test]
fn the_subtitle_file_limit_is_the_apps() {
    let _limits_test = LIMITS_TEST.lock().unwrap_or_else(PoisonError::into_inner);
    let theme = remedy_ui_widgets::themes::ThemeChoice::default().resolve(None, false);
    let ui = Ui::new(theme.clone(), remedy_ui_widgets::themes::sheet(&theme), FontCollection::new());
    let p = Player::empty(&ui, Arc::new(Nothing), PlayerOptions::default());
    let path = std::env::temp_dir().join(format!("remedy-limits-{}.srt", std::process::id()));
    let cue = "1\n00:00:01,000 --> 00:00:02,000\nhello\n\n";
    std::fs::write(&path, cue.repeat(100)).unwrap_or_else(|e| unreachable!("{e}"));

    assert_eq!(media_limits(), MediaLimits::default());
    assert!(p.load_subtitles(&path, "default").is_ok(), "well within 16 MB");

    set_media_limits(MediaLimits::default().max_subtitle_bytes(1024));
    assert_eq!(media_limits().max_subtitle_bytes, 1024);
    let got = p.load_subtitles(&path, "small");
    assert!(matches!(&got, Err(MediaError::Format(m)) if m.contains("over 1024 bytes")), "{got:?}");

    set_media_limits(MediaLimits::default().max_subtitle_bytes(1 << 30).hls_ahead(8));
    assert!(p.load_subtitles(&path, "raised").is_ok());
    let _ = std::fs::remove_file(&path);
    set_media_limits(MediaLimits::default());
}

#[cfg(target_os = "macos")]
#[test]
fn macos_hls_bounds_file_and_http_fetches() -> std::io::Result<()> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let _limits_test = LIMITS_TEST.lock().unwrap_or_else(PoisonError::into_inner);
    let host = platform_host().unwrap_or_else(|e| unreachable!("the macOS host: {e}"));
    let playlist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hls/aac/index.m3u8");
    let body = std::fs::read(&playlist)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/index.m3u8", listener.local_addr()?);
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut socket, _) = listener.accept()?;
        let mut reader = BufReader::new(&socket);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                break;
            }
        }
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n",
            body.len()
        )?;
        socket.write_all(&body)?;
        socket.write_all(b"\r\n0\r\n\r\n")
    });
    set_media_limits(MediaLimits::default().max_fetch(32).error_retries(0).recoveries(0));
    let file = host.open(&MediaSource::File(playlist));
    let http = host.open(&MediaSource::Url(url));
    set_media_limits(MediaLimits::default());
    assert!(matches!(file, Err(MediaError::Format(ref m)) if m.contains("over 32 bytes")));
    assert!(matches!(http, Err(MediaError::Format(ref m)) if m.contains("over 32 bytes")));
    server.join().unwrap_or_else(|_| unreachable!("the playlist server panicked"))?;
    Ok(())
}

#[test]
fn the_caption_step_is_the_apps() {
    let o = PlayerOptions::default();
    assert_eq!(
        (o.caption_step, o.caption_delay_limit),
        (Duration::from_millis(500), Duration::from_secs(600))
    );
    let o = o.caption_step(Duration::from_millis(100)).caption_delay_limit(Duration::from_secs(3600));
    assert_eq!(
        (o.caption_step, o.caption_delay_limit),
        (Duration::from_millis(100), Duration::from_secs(3600))
    );
}
