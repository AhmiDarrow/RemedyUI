//! What RemedyUI has learned about this machine's graphics backends: which passed the start-up
//! self-test, which drew wrong, and which hung presenting. Remembered per adapter, driver and
//! backend (and engine version), in memory and, once an app names a folder
//! ([`remember_in`]), on disk: the self-test runs once per driver, and a backend that hung is
//! skipped from then on, the next start included, until [`HUNG_RETRY`] has passed: then it is
//! tested and tried again, so one bad moment never keeps a machine off its graphics card.
//!
//! - **The self-test** ([`self_test`]) draws a small scene that exercises what interfaces use
//!   (fills, rounded edges, gradients, images, a blur, a colour matrix) on the device and on
//!   the CPU reference renderer and compares them. The backend ladder runs it on each rung
//!   that gives a device ([`LadderOptions::self_test`](crate::render_gpu::LadderOptions)) and moves down
//!   a rung when it fails: a driver that draws garbage is never shown to anyone.
//! - **The present watchdog** ([`PresentWatchdog`]) watches each present from a thread of its
//!   own. A present running past [`PRESENT_HANG`] is recorded as a hang at once (so a hang that
//!   never returns still demotes the backend at the next start). A present that does return is
//!   a slow frame (a big raster, pipelines built for a first effect, a long first layout), not
//!   a driver that stopped answering: the record is withdrawn and the device stays, and the
//!   frame is written to [`SLOW_FILE`] with how long it took. Dropping a working graphics
//!   card for a slow frame only made every later frame slower: the CPU draws far slower.
//!   Time the watchdog's own thread did not run (the computer slept, or every core was busy)
//!   is not counted against the present.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::render_gpu::{GpuContext, GpuError};

/// How long a present may run before the backend counts as hung, by default
/// ([`GpuLimits::present_hang`](crate::render_gpu::GpuLimits::present_hang)). Windows resets a GPU that
/// does not answer for two seconds; a present this long is not a slow frame.
pub const PRESENT_HANG: Duration = Duration::from_secs(3);

/// How long a backend that hung is passed over before it is tried again. A hang is sometimes
/// the moment and not the driver (another program holding the graphics card), and the rung
/// below costs far more to draw on.
pub const HUNG_RETRY: Duration = Duration::from_secs(24 * 60 * 60);

/// The watchdog's thread looks at least this often; a longer gap between two looks means the
/// thread itself did not run.
const WATCH_STALL: Duration = Duration::from_secs(1);

/// What a backend did here.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Verdict {
    /// It drew the self-test right.
    Passed,
    /// It drew the self-test wrong (what was wrong).
    Failed(String),
    /// A present hung.
    Hung,
}

impl Verdict {
    /// True when the ladder may use the backend.
    pub fn usable(&self) -> bool {
        matches!(self, Verdict::Passed)
    }

    /// Why the ladder passes over a backend with this verdict, in words.
    pub fn reason(&self) -> String {
        match self {
            Verdict::Passed => "it passed its self-test".into(),
            Verdict::Failed(why) => format!("it drew its self-test wrong here ({why})"),
            Verdict::Hung => "a present hung on it here".into(),
        }
    }

    fn word(&self) -> String {
        match self {
            Verdict::Passed => "passed".into(),
            Verdict::Failed(why) => format!("failed {}", why.replace(['\n', '\t'], " ")),
            Verdict::Hung => "hung".into(),
        }
    }

    fn parse(s: &str) -> Option<Verdict> {
        match s.split_once(' ').map_or((s, ""), |(a, b)| (a, b)) {
            ("passed", _) => Some(Verdict::Passed),
            ("hung", _) => Some(Verdict::Hung),
            ("failed", why) => Some(Verdict::Failed(why.into())),
            _ => None,
        }
    }
}

const FILE: &str = "gpu-health.txt";

/// The file in the health folder ([`remember_in`]) that lists the last slow presents: when
/// (seconds since 1970), on which backend, and how long, one a line.
pub const SLOW_FILE: &str = "gpu-slow.txt";

/// How many slow presents [`SLOW_FILE`] keeps (the newest).
const SLOW_KEPT: usize = 50;

/// Writes a slow present to [`SLOW_FILE`], when a folder is set.
fn note_slow(key: &str, ms: u64) {
    let Some(dir) = with(|h| h.dir.clone()) else { return };
    let path = dir.join(SLOW_FILE);
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = old.lines().map(str::to_string).collect();
    lines.push(format!("{}\t{key}\t{ms} ms", unix_now()));
    let skip = lines.len().saturating_sub(SLOW_KEPT);
    lines.drain(..skip);
    let _ = std::fs::write(&path, lines.join("\n") + "\n");
}

struct Health {
    verdicts: HashMap<String, Verdict>,
    /// When each hung backend hung (seconds since 1970), for [`HUNG_RETRY`].
    hung_at: HashMap<String, u64>,
    dir: Option<PathBuf>,
    tests_run: u64,
}

static HEALTH: Mutex<Option<Health>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Health) -> T) -> T {
    let mut slot = HEALTH.lock().unwrap_or_else(PoisonError::into_inner);
    let h = slot.get_or_insert_with(|| Health {
        verdicts: HashMap::new(),
        hung_at: HashMap::new(),
        dir: None,
        tests_run: 0,
    });
    f(h)
}

/// The key a backend is remembered by: the adapter, its driver and the backend, and this
/// engine's version (a new version tests again).
pub fn key(ctx: &GpuContext) -> String {
    let i = ctx.adapter.get_info();
    let raw = format!(
        "{} {:04x}:{:04x} {:?} {} {} {:?} v{}",
        i.name,
        i.vendor,
        i.device,
        i.backend,
        i.driver,
        i.driver_info,
        i.device_type,
        env!("CARGO_PKG_VERSION")
    );
    bounded_key(&raw, crate::render_gpu::gpu_limits().health_line / 2)
}

/// `raw` as one line of at most `most` bytes: the file's lines are bounded in bytes, and a
/// key cut by the line's bound instead would never be found again (an adapter's name may be
/// in any script).
fn bounded_key(raw: &str, most: usize) -> String {
    let mut key: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    while key.len() > most {
        key.pop();
    }
    key
}

/// Keeps verdicts in `dir` (an app's data or cache folder) from now on, reading what an
/// earlier run left there. Verdicts already known in this process are kept too.
pub fn remember_in(dir: impl Into<PathBuf>) {
    let dir = dir.into();
    let read = read_file(&dir);
    with(|h| {
        for (k, v, at) in read {
            if !h.verdicts.contains_key(&k) {
                if v == Verdict::Hung {
                    h.hung_at.insert(k.clone(), at);
                }
                h.verdicts.insert(k, v);
            }
        }
        h.dir = Some(dir);
        write_file(h);
    });
}

/// The backends the ladder passes over here, each with why ("NVIDIA … Dx12 …: a present
/// hung on it here"), for an app that says why it is not drawing on the GPU.
pub fn unusable() -> Vec<String> {
    with(|h| {
        let mut out: Vec<String> = h
            .verdicts
            .iter()
            .filter(|(_, v)| !v.usable())
            .map(|(k, v)| format!("{k}: {}", v.reason()))
            .collect();
        out.sort();
        out
    })
}

/// What is known of the backend `key`, if anything.
pub fn verdict(key: &str) -> Option<Verdict> {
    with(|h| h.verdicts.get(key).cloned())
}

/// Records `verdict` for the backend `key` (written through when a folder is set).
pub fn record(key: &str, verdict: Verdict) {
    with(|h| {
        if h.verdicts.len() >= crate::render_gpu::gpu_limits().health_entries && !h.verdicts.contains_key(key)
        {
            // Full. A verdict for another engine version is never asked for again (the version
            // is part of the key), so one of those makes room; without one, nothing is added.
            let version = concat!(" v", env!("CARGO_PKG_VERSION"));
            let Some(stale) = h.verdicts.keys().find(|k| !k.ends_with(version)).cloned() else { return };
            h.verdicts.remove(&stale);
            h.hung_at.remove(&stale);
        }
        if verdict == Verdict::Hung {
            h.hung_at.insert(key.to_string(), unix_now());
        } else {
            h.hung_at.remove(key);
        }
        h.verdicts.insert(key.to_string(), verdict);
        write_file(h);
    });
}

/// Forgets what is known of the backend `key` (after a driver update the person reports
/// fixed a hang; tools and tests).
pub fn forget(key: &str) {
    with(|h| {
        h.verdicts.remove(key);
        h.hung_at.remove(key);
        write_file(h);
    });
}

/// How many self-tests this process has run (each backend once).
pub fn self_tests_run() -> u64 {
    with(|h| h.tests_run)
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The file's verdicts, each with when it hung (0 unless hung). A hang older than
/// [`HUNG_RETRY`], or with no time (written before hangs were dated), is left out: the
/// backend is then unknown again, and tested and tried at this start.
fn read_file(dir: &std::path::Path) -> Vec<(String, Verdict, u64)> {
    let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else { return Vec::new() };
    let limits = crate::render_gpu::gpu_limits();
    text.lines()
        .filter(|l| l.len() <= limits.health_line)
        .filter_map(|l| {
            let (k, v) = l.split_once('\t')?;
            let verdict = Verdict::parse(v)?;
            let mut at = 0;
            if verdict == Verdict::Hung {
                at = v.strip_prefix("hung ")?.trim().parse().ok()?;
                if unix_now().saturating_sub(at) > HUNG_RETRY.as_secs() {
                    return None;
                }
            }
            Some((k.to_string(), verdict, at))
        })
        .take(limits.health_entries)
        .collect()
}

fn write_file(h: &Health) {
    let Some(dir) = &h.dir else { return };
    // A line longer than the reader takes would be skipped: a long reason is cut to fit.
    let most = crate::render_gpu::gpu_limits().health_line;
    let mut lines: Vec<String> = h
        .verdicts
        .iter()
        .map(|(k, v)| {
            let mut line = format!("{k}\t{}", v.word());
            if let Some(at) = h.hung_at.get(k) {
                line.push_str(&format!(" {at}"));
            }
            while line.len() > most {
                line.pop();
            }
            line
        })
        .collect();
    lines.sort();
    let body = lines.join("\n") + "\n";
    let path = dir.join(FILE);
    let tmp = path.with_extension("tmp");
    // Best effort: a read-only folder only costs testing again next start.
    let _ = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&tmp, body))
        .and_then(|()| std::fs::rename(&tmp, &path));
}

/// The self-test scene, 64 × 64 at scale 1: what interfaces draw most.
fn scene() -> crate::paint::DisplayList {
    use crate::paint::{Brush, DisplayList, Filter, Image, Item, Sampling, Stop};
    use remedy_ui_core::{Color, ColorMatrix, CornerRadii, Point, Rect};
    let mut l = DisplayList::new();
    l.fill_rect(Rect::new(0.0, 0.0, 32.0, 32.0), Brush::Solid(Color::rgb8(230, 40, 30)));
    l.fill_rect(Rect::new(32.0, 0.0, 64.0, 32.0), Brush::Solid(Color::rgb8(30, 180, 60)));
    l.fill_rounded(
        Rect::new(4.0, 36.0, 28.0, 60.0),
        CornerRadii::all(8.0),
        Brush::Solid(Color::rgb8(40, 90, 230)),
    );
    l.fill_rect(
        Rect::new(32.0, 32.0, 64.0, 48.0),
        Brush::Linear {
            start: Point::new(32.0, 0.0),
            end: Point::new(64.0, 0.0),
            stops: vec![Stop { offset: 0.0, color: Color::BLACK }, Stop { offset: 1.0, color: Color::WHITE }],
        },
    );
    let mut px = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16u8 {
        for x in 0..16u8 {
            px.extend([x * 16, y * 16, 128, 255]);
        }
    }
    l.push(Item::Image {
        image: Image::new(16, 16, std::sync::Arc::from(px)),
        rect: Rect::new(32.0, 48.0, 48.0, 64.0),
        radii: CornerRadii::ZERO,
        sampling: Sampling::Nearest,
    });
    l.push_filter(Filter::Blur { radius: 2.0 });
    l.fill_rect(Rect::new(50.0, 50.0, 60.0, 60.0), Brush::Solid(Color::BLACK));
    l.pop_filter();
    l.push_filter(Filter::ColorMatrix { matrix: ColorMatrix::grayscale(1.0) });
    l.fill_rect(Rect::new(12.0, 12.0, 20.0, 20.0), Brush::Solid(Color::rgb8(250, 200, 0)));
    l.pop_filter();
    l
}

/// Draws the self-test scene on `ctx` and on the CPU reference renderer and compares them:
/// `Err` with what was wrong when the device drew it wrong, failed, reported validation
/// errors or was lost. Records the verdict for the backend. Reading pixels back needs a
/// native device (a browser reads back only between frames): there it passes untested.
pub fn self_test(ctx: &GpuContext) -> Result<(), GpuError> {
    if cfg!(all(target_arch = "wasm32", target_os = "unknown")) {
        return Ok(());
    }
    let key = key(ctx);
    with(|h| h.tests_run += 1);
    let result = run_self_test(ctx);
    record(
        &key,
        match &result {
            Ok(()) => Verdict::Passed,
            Err(e) => Verdict::Failed(e.to_string()),
        },
    );
    result
}

fn run_self_test(ctx: &GpuContext) -> Result<(), GpuError> {
    use remedy_ui_core::Color;
    let list = scene();
    let want = crate::render_cpu::CpuRenderer::new()
        .render(&list, 64, 64, 1.0, Color::WHITE)
        .map_err(|e| GpuError::Render(format!("the CPU reference: {e}")))?;
    // Errors from before the test (opening the device) are not the test's: kept for the app.
    let earlier = ctx.take_errors();
    let mut gpu = crate::render_gpu::GpuRenderer::new(ctx.clone(), None);
    let got = gpu.render(&list, 64, 64, 1.0, Color::WHITE);
    let raised = ctx.take_errors();
    for e in earlier {
        ctx.record_error(e);
    }
    let got = got?;
    if ctx.is_lost() {
        return Err(GpuError::Lost);
    }
    if let Some(e) = raised.into_iter().next() {
        return Err(GpuError::Render(format!("the self-test raised a GPU error: {e}")));
    }
    let off = compare(&want.pixels, &got.pixels);
    // Both renderers agree within a few levels on all of it (the filter tests hold them to
    // that); a broken driver is off by far on much of it.
    if off.wrong * 100 > 64 * 64 || off.worst > 96 {
        return Err(GpuError::Render(format!(
            "the self-test frame came out wrong: {} of 4096 pixels off by more than 16, worst {}",
            off.wrong, off.worst
        )));
    }
    Ok(())
}

struct Off {
    wrong: usize,
    worst: u8,
}

fn compare(a: &[u8], b: &[u8]) -> Off {
    if a.len() != b.len() {
        return Off { wrong: a.len().max(b.len()) / 4, worst: 255 };
    }
    let mut off = Off { wrong: 0, worst: 0 };
    for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        let d = p.iter().zip(q).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        off.worst = off.worst.max(d);
        if d > 16 {
            off.wrong += 1;
        }
    }
    off
}

/// Watches presents from a thread of its own; see the [module](self). Clones share one watch.
#[derive(Clone)]
pub struct PresentWatchdog {
    inner: Arc<Watch>,
}

struct Watch {
    key: String,
    /// When the present running started (nanoseconds on the watchdog's clock), 0 when none.
    started: AtomicU64,
    /// The hang threshold, in nanoseconds.
    hang: AtomicU64,
    /// When the watchdog's thread last looked (nanoseconds on the watchdog's clock).
    looked: AtomicU64,
    hung: AtomicBool,
    /// True once a present has finished. Until then the limit is [`FIRST_PRESENT_FACTOR`]
    /// times longer: the first present builds the device's pipelines and shaders, which on a
    /// fresh install or a new driver takes seconds, and that is not a hang.
    presented: AtomicBool,
    epoch: remedy_ui_core::time::Instant,
}

/// The multiplier applied to the hang limit for a device's first present.
pub const FIRST_PRESENT_FACTOR: u64 = 10;

impl std::fmt::Debug for PresentWatchdog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PresentWatchdog({}, hung: {})", self.inner.key, self.hung())
    }
}

impl Watch {
    fn now(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_nanos()).unwrap_or(u64::MAX).max(1)
    }

    /// True (and recorded) when a present has run past the threshold.
    fn check(&self) -> bool {
        let started = self.started.load(Ordering::Acquire);
        if started == 0 || self.hung.load(Ordering::Acquire) {
            return false;
        }
        let now = self.now();
        if self.forgive_stall(started, now) {
            return false;
        }
        if now.saturating_sub(started) > self.limit() {
            self.hung.store(true, Ordering::Release);
            record(&self.key, Verdict::Hung);
            return true;
        }
        false
    }

    /// How long the present running may take: the hang limit, or [`FIRST_PRESENT_FACTOR`]
    /// times it until a present has finished.
    fn limit(&self) -> u64 {
        let hang = self.hang.load(Ordering::Relaxed);
        if self.presented.load(Ordering::Acquire) { hang } else { hang.saturating_mul(FIRST_PRESENT_FACTOR) }
    }

    /// True when the watchdog's thread has not looked for [`WATCH_STALL`]: the computer slept
    /// or had no core free, and that time is not the present's. The present running (the one
    /// that began at `started`) is then timed from now.
    fn forgive_stall(&self, started: u64, now: u64) -> bool {
        let stall = u64::try_from(WATCH_STALL.as_nanos()).unwrap_or(u64::MAX);
        if now.saturating_sub(self.looked.load(Ordering::Acquire)) <= stall {
            return false;
        }
        let _ = self.started.compare_exchange(started, now, Ordering::AcqRel, Ordering::Acquire);
        true
    }

    /// One look from the watchdog's thread.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    fn look(&self) {
        self.check();
        self.looked.store(self.now(), Ordering::Release);
    }
}

impl PresentWatchdog {
    /// A watchdog for presents on `ctx`, with the thread that watches them (native only; a
    /// browser has no thread to watch from, and its presents never block).
    pub fn new(ctx: &GpuContext) -> Self {
        // GPU-based validation (`REMEDY_D3D_DEBUG`) makes a first present take seconds.
        let hang = crate::render_gpu::gpu_limits().present_hang;
        #[cfg(windows)]
        let hang = if crate::render_gpu::ffi::d3d_debug::enabled() { hang.saturating_mul(20) } else { hang };
        let inner = Arc::new(Watch {
            key: key(ctx),
            started: AtomicU64::new(0),
            hang: AtomicU64::new(u64::try_from(hang.as_nanos()).unwrap_or(u64::MAX)),
            looked: AtomicU64::new(1),
            hung: AtomicBool::new(false),
            presented: AtomicBool::new(false),
            epoch: remedy_ui_core::time::Instant::now(),
        });
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        {
            let weak = Arc::downgrade(&inner);
            // A thread that sleeps and looks: gone with the watchdog.
            let _ = std::thread::Builder::new().name("remedy-present-watchdog".into()).spawn(move || {
                while let Some(w) = weak.upgrade() {
                    let step = Duration::from_nanos(w.hang.load(Ordering::Relaxed) / 4)
                        .clamp(Duration::from_millis(1), Duration::from_millis(250));
                    w.look();
                    drop(w);
                    std::thread::sleep(step);
                }
            });
        }
        PresentWatchdog { inner }
    }

    /// Runs `present`, watched.
    pub fn watch<T>(&self, present: impl FnOnce() -> T) -> T {
        self.inner.started.store(self.inner.now(), Ordering::Release);
        let started = self.inner.started.load(Ordering::Acquire);
        let out = present();
        // A present that ran past the threshold but returned before the thread looked.
        self.inner.check();
        self.inner.started.store(0, Ordering::Release);
        if self.inner.hung.swap(false, Ordering::AcqRel) {
            // It returned: a slow frame, not a hang. The record goes; the device stays.
            let ms = self.inner.now().saturating_sub(started) / 1_000_000;
            remedy_ui_core::trace::tracing::warn!(
                "a present took {ms} ms on {}: a slow frame",
                self.inner.key
            );
            forget(&self.inner.key);
            note_slow(&self.inner.key, ms);
        }
        self.inner.presented.store(true, Ordering::Release);
        out
    }

    /// True while a present is stuck past the limit (recorded as hung): it never is once the
    /// present has returned.
    pub fn hung(&self) -> bool {
        self.inner.hung.load(Ordering::Acquire)
    }

    /// Sets how long a present may run, for this watchdog only (tests;
    /// [`GpuLimits::present_hang`](crate::render_gpu::GpuLimits::present_hang) by default).
    #[doc(hidden)]
    pub fn set_threshold(&self, d: Duration) {
        self.inner.hang.store(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held by the tests that record verdicts: one fills the table, which would turn away or
    /// let go of another test's verdict running at the same time.
    static TABLE: Mutex<()> = Mutex::new(());

    fn table() -> std::sync::MutexGuard<'static, ()> {
        TABLE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn watch(hang: Duration) -> Watch {
        Watch {
            key: "first present test".into(),
            started: AtomicU64::new(0),
            hang: AtomicU64::new(u64::try_from(hang.as_nanos()).unwrap_or(u64::MAX)),
            looked: AtomicU64::new(u64::MAX / 2),
            hung: AtomicBool::new(false),
            presented: AtomicBool::new(false),
            // A clock that has run a second, so "300 ms ago" is a time on it.
            epoch: remedy_ui_core::time::Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(remedy_ui_core::time::Instant::now),
        }
    }

    /// A present that runs past the limit and returns is a slow frame, however often: the
    /// record is withdrawn and the device kept.
    #[test]
    fn a_slow_present_that_returns_is_never_a_hang() {
        let _table = table();
        let key = "slow present test";
        let w = PresentWatchdog {
            inner: Arc::new(Watch { key: key.into(), ..watch(Duration::from_millis(100)) }),
        };
        w.inner.presented.store(true, Ordering::Release);
        let slow = || {
            w.inner.looked.store(w.inner.now(), Ordering::Release);
            let at = w.inner.now().saturating_sub(300_000_000).max(1);
            w.inner.started.store(at, Ordering::Release);
        };
        for _ in 0..3 {
            w.watch(slow);
            assert!(!w.hung(), "a slow present that returned is kept");
            assert_eq!(verdict(key), None, "and its record withdrawn");
        }
    }

    /// A first present that builds pipelines for a while is not a hang; the same time on a
    /// later present is.
    #[test]
    fn the_first_present_gets_longer_than_the_rest() {
        let w = watch(Duration::from_millis(100));
        assert_eq!(w.limit(), 100_000_000 * FIRST_PRESENT_FACTOR);
        w.presented.store(true, Ordering::Release);
        assert_eq!(w.limit(), 100_000_000);
        // Started 300 ms ago: past the limit only once a present has finished.
        let fresh = watch(Duration::from_millis(100));
        let past = |w: &Watch| w.now().saturating_sub(300_000_000).max(1);
        fresh.looked.store(fresh.now(), Ordering::Release);
        fresh.started.store(past(&fresh), Ordering::Release);
        assert!(!fresh.check(), "a first present is given its longer limit");
        fresh.presented.store(true, Ordering::Release);
        fresh.looked.store(fresh.now(), Ordering::Release);
        assert!(fresh.check(), "a later present that long is a hang");
        forget("first present test");
    }

    /// The backends the ladder passes over are listed with why; a passed one is not.
    #[test]
    fn unusable_backends_are_named_with_why() {
        let _table = table();
        record("unusable test hung", Verdict::Hung);
        record("unusable test wrong", Verdict::Failed("blur off".into()));
        record("unusable test fine", Verdict::Passed);
        let list = unusable();
        assert!(list.iter().any(|l| l == "unusable test hung: a present hung on it here"), "{list:?}");
        assert!(list.iter().any(|l| l.starts_with("unusable test wrong: it drew its self-test wrong")));
        assert!(!list.iter().any(|l| l.starts_with("unusable test fine")));
        for k in ["unusable test hung", "unusable test wrong", "unusable test fine"] {
            forget(k);
        }
    }

    #[test]
    fn verdicts_round_trip_through_the_file_and_bad_lines_are_ignored() {
        let _table = table();
        for v in [Verdict::Passed, Verdict::Hung, Verdict::Failed("off by 200".into())] {
            assert_eq!(Verdict::parse(&v.word()), Some(v));
        }
        assert_eq!(Verdict::parse("maybe"), None);
        // A key fits its half of a line in bytes, whatever script the adapter's name is in.
        assert_eq!(bounded_key("GPU\t1\n", 64), "GPU 1 ");
        let named = bounded_key(&"\u{6e32}".repeat(400), 256);
        assert!(named.len() <= 256 && named.chars().count() == 85, "{}", named.len());
        // A full list lets go of another engine version's verdict for a new one, and a reason
        // too long for a line is cut to one the reader takes.
        let most = crate::render_gpu::gpu_limits().health_entries;
        let here = |i: usize| format!("test adapter {i} v{}", env!("CARGO_PKG_VERSION"));
        record("test adapter of an older engine v0.0.0", Verdict::Passed);
        for i in 0..most {
            record(&here(i), Verdict::Failed("y".repeat(crate::render_gpu::MAX_HEALTH_LINE * 2)));
        }
        assert_eq!(verdict("test adapter of an older engine v0.0.0"), None);
        assert!(verdict(&here(0)).is_some());
        let dir = std::env::temp_dir().join(format!("remedy-health-full-{}", std::process::id()));
        with(|h| {
            let was = h.dir.replace(dir.clone());
            write_file(h);
            h.dir = was;
        });
        let read = read_file(&dir);
        assert!(read.iter().any(|(k, v, _)| *k == here(0) && matches!(v, Verdict::Failed(_))), "{read:?}");
        let _ = std::fs::remove_dir_all(&dir);
        for i in 0..most {
            forget(&here(i));
        }
        let dir = std::env::temp_dir().join(format!("remedy-health-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let long = "x".repeat(crate::render_gpu::MAX_HEALTH_LINE * 2);
        let _ = std::fs::write(
            dir.join(FILE),
            format!(
                "good\tpassed\nbad\tnonsense\nnotab\n{long}\thung\nslow\thung {now}\nundated\thung\nlong ago\thung {old}\nwrong\tfailed garbage\n",
                now = unix_now(),
                old = unix_now() - HUNG_RETRY.as_secs() - 60,
            ),
        );
        // A hang is kept only while it is recent: an old or undated one is tried again.
        let read = read_file(&dir);
        assert_eq!(read.len(), 3, "{read:?}");
        assert!(read.iter().any(|(k, v, at)| k == "slow" && *v == Verdict::Hung && *at > 0), "{read:?}");
        assert!(read.iter().any(|(k, v, _)| k == "wrong" && *v == Verdict::Failed("garbage".into())));
        let _ = std::fs::remove_dir_all(&dir);
        // A hang is written with its time, and time the watchdog's thread did not run (sleep,
        // every core busy) is not the present's: the present is timed from the next look.
        record("dated", Verdict::Hung);
        assert!(with(|h| h.hung_at.get("dated").is_some_and(|at| *at > 0)));
        forget("dated");
        let watch = Watch {
            key: "stalled".into(),
            started: AtomicU64::new(1),
            hang: AtomicU64::new(1),
            looked: AtomicU64::new(1),
            hung: AtomicBool::new(false),
            presented: AtomicBool::new(false),
            epoch: remedy_ui_core::time::Instant::now(),
        };
        std::thread::sleep(WATCH_STALL + Duration::from_millis(50));
        assert!(!watch.check(), "the watchdog itself did not run: no hang");
        assert!(watch.started.load(Ordering::Acquire) > 1, "the present is timed from now");
        watch.looked.store(watch.now(), Ordering::Release);
        assert!(watch.check(), "watched, and past the threshold: a hang");
        forget("stalled");
        assert!(compare(&[0; 8], &[0; 4]).worst == 255, "a frame of the wrong size is wrong");
        // The reference scene against a black frame (what a broken driver often gives).
        let Ok(want) =
            crate::render_cpu::CpuRenderer::new().render(&scene(), 64, 64, 1.0, remedy_ui_core::Color::WHITE)
        else {
            unreachable!("renders")
        };
        let off = compare(&want.pixels, &vec![0; want.pixels.len()]);
        assert!(off.wrong * 100 > 64 * 64 && off.worst > 96, "garbage is caught");
        assert_eq!(compare(&want.pixels, &want.pixels).wrong, 0);
    }
}
