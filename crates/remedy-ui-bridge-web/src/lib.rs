//! RemedyUI's web bridge: apps in a browser page, such as PWAs.
//!
//! An app built for `wasm32-unknown-unknown` runs in a page with the same engine as on the
//! desktop. `run` (in a page) starts it and returns; the browser drives it from then on.
//!
//! - **Windows.** The first window fills the page (or the element the page names, see
//!   [`Mount`]) and follows its size with a `ResizeObserver`, in device pixels at the
//!   page's device pixel ratio; zooming the page or moving to another screen resizes it.
//!   Later windows float over the page as panels the user can move, resize, raise and close,
//!   framed by the bridge when decorated; frameless ones move and resize from the app's own
//!   chrome. Frames run on `requestAnimationFrame`; a hidden tab occludes every window, and a
//!   page the browser freezes or puts in its back-forward cache suspends the app.
//!   A browser can drop what a canvas showed without the page changing (a window moved to
//!   another monitor, a tab dragged into another window, a lost 2D context); the bridge notices
//!   the move, a change of size or pixel ratio, focus, a page restored from the cache and a
//!   canvas context lost or restored, and once things settle presents every window whole again.
//! - **Rendering.** Each window holds two canvases: the GPU renderer draws on one through
//!   wgpu (WebGPU, or WebGL2 where the browser has no WebGPU; a WebGL2 device belongs to one
//!   canvas, so other windows then use the CPU), the CPU renderer on the other with
//!   `putImageData`, damage only. The runner's renderer choice holds as on the desktop: an
//!   `Auto` window starts on the CPU and moves to the GPU when its frames are slow, without a
//!   new surface. Browsers make GPU devices asynchronously; windows draw on the CPU until it
//!   is ready.
//! - **Input.** Pointer events (mouse, touch and pen, captured while pressed, with coalesced
//!   moves), wheels in pixels, lines or pages, touchpad pinches (Ctrl+wheel, Safari's gesture
//!   events), keys by meaning and position with modifiers and repeat, and focus. The
//!   browser's own context menu opens where the app did not take the press, and stays away
//!   where it did (its own context menu, a handler using the secondary button).
//! - **Text input.** A hidden text field (a password field for secrets; carrying the field's purpose
//!   as `type`, `inputmode`, `autocomplete` and `enterkeyhint`) sits at the caret
//!   while a field edits: input methods compose in it (composition events become the
//!   engine's preedit and commit), soft keyboards open for it, and what they type, delete and
//!   autocorrect reaches the field.
//! - **Clipboard.** Copy, cut and paste go through the browser's clipboard events, the only
//!   time a page may use the clipboard without asking; the async Clipboard API writes
//!   otherwise, and reads where the user granted it. A sensitive copy is never kept past the
//!   page losing focus.
//! - **Files.** Open dialogs are `<input type=file>` pickers whose files are read into the
//!   page's [`files`] store and answered later with their paths; save dialogs answer at once
//!   and [`files::save`] downloads the bytes. Files dropped on a window arrive the same way.
//!   Links open in a new tab without access to the app's page.
//! - **Sharing.** `navigator.share` with the files as `File` objects where `navigator.canShare`
//!   takes them, else the title and text alone (unless the app requires the files); a page
//!   shares only in answer to a click or key press. The promise settling reports the outcome:
//!   shared, cancelled (`AbortError`), or refused with the browser's reason.
//! - **Accessibility.** The engine's AccessKit tree is mirrored into ARIA elements laid over
//!   the canvas (roles, names, values, states, live regions, focus), so screen readers read
//!   and operate the app; their clicks and focus moves come back as actions. AccessKit has no
//!   web adapter; this mirror is the bridge's own.
//! - **Settings**, followed live: dark or light, reduced motion and transparency, more
//!   contrast or forced colors, the user's text size, the language, the accent color where
//!   the browser reveals it, Apple's shortcut conventions on Apple devices, and the device's
//!   memory where the browser says.
//!
//! What a browser cannot do reports [`remedy_ui_core::host::Unsupported`] with the reason: tray
//! icons, keeping windows out of screen capture, dragging out of the page, moving or sizing
//! the page itself, reading the clipboard outside a paste without permission, and opening a
//! file picker or share sheet except in answer to a click or key, and sharing where the
//! browser has no `navigator.share` (desktop Firefox, Chrome on Linux) or the page is not
//! secure.
//!
//! On other platforms this crate holds its platform-neutral parts ([`convert`], the
//! [`files`] store, [`WebConfig`] and [`Mount`], so app code can set where it mounts on every
//! target); the functions that start an app ([`run`], [`run_with`], [`run_single_instance`])
//! exist only in a page, and are documented for every target.

pub mod convert;
pub mod files;
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), allow(dead_code))]
mod repaint;
#[cfg_attr(not(all(target_arch = "wasm32", target_os = "unknown")), allow(dead_code))]
mod share;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
#[allow(unsafe_code)]
mod os;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub mod render_worker;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod web;

/// Where the app's first window shows in the page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mount {
    /// The element with id `remedy` when the page has one, else the whole page.
    #[default]
    Auto,
    /// The whole page: the window fills the viewport.
    Body,
    /// Inside the element with this id, filling it (the page sizes it with CSS).
    Element(String),
}

/// How the bridge sits in the page.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WebConfig {
    /// Where the first window shows.
    pub mount: Mount,
    /// The first window's title is also the page's (`document.title`).
    pub title_is_page_title: bool,
    /// Where the files the app fetches as it needs them are (the fallback fonts
    /// `cargo remedy package --target web` writes under `fonts/`): empty for the page's own
    /// folder, or another folder's address.
    pub assets: String,
}

impl WebConfig {
    /// Shows the first window at `mount`.
    pub fn mount(mut self, mount: Mount) -> Self {
        self.mount = mount;
        self
    }

    /// Whether the first window's title is also the page's.
    pub fn title_is_page_title(mut self, on: bool) -> Self {
        self.title_is_page_title = on;
        self
    }

    /// Fetches the files the app needs later (fallback fonts) from `base`, a folder's
    /// address (absolute, or relative to the page), instead of the page's own folder: where a
    /// site serves them from elsewhere (a CDN).
    pub fn assets(mut self, base: impl Into<String>) -> Self {
        self.assets = base.into();
        self
    }
}

impl Default for WebConfig {
    fn default() -> Self {
        WebConfig { mount: Mount::Auto, title_is_page_title: true, assets: String::new() }
    }
}

/// Why the app could not start in the page.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunError {
    reason: String,
}

impl RunError {
    /// The app could not start because of `reason`.
    pub fn new(reason: impl Into<String>) -> Self {
        RunError { reason: reason.into() }
    }

    /// Why, in the browser's words.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the app could not start in this page: {}", self.reason)
    }
}

impl std::error::Error for RunError {}

/// Starts `app` in the page with the default [`WebConfig`] and returns at once; the browser
/// runs the app from then on. One app runs per page.
///
/// Only in a browser page (`wasm32-unknown-unknown`); apps start through `remedy_ui::run`,
/// which calls this with `AppConfig::web`'s settings.
#[cfg(any(all(target_arch = "wasm32", target_os = "unknown"), doc))]
pub fn run(app: impl remedy_ui_core::host::App + 'static) -> Result<(), RunError> {
    run_with(WebConfig::default(), app)
}

/// Starts `app` in the page as `config` says (where the first window mounts, whether its
/// title is the page's), and returns at once.
///
/// Only in a browser page (`wasm32-unknown-unknown`).
#[cfg(any(all(target_arch = "wasm32", target_os = "unknown"), doc))]
pub fn run_with(config: WebConfig, app: impl remedy_ui_core::host::App + 'static) -> Result<(), RunError> {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        web::fonts::set_asset_base(&config.assets);
        web::start(config, Box::new(app))
    }
    // Documentation built for another target shows this function; it runs only in a page.
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        drop((config, app));
        Err(RunError::new(NOT_A_PAGE))
    }
}

/// Runs `app` as the only instance of `name` across the browser's tabs: the first tab starts
/// it (as [`run_with`] with `config`); a later tab hands `args` to that one, where `deliver`
/// receives them, and does not start. Returns at once; the browser settles which tab is
/// first afterwards.
///
/// Only in a browser page (`wasm32-unknown-unknown`).
#[cfg(any(all(target_arch = "wasm32", target_os = "unknown"), doc))]
pub fn run_single_instance(
    name: &str,
    args: Vec<String>,
    config: WebConfig,
    app: impl remedy_ui_core::host::App + 'static,
    deliver: impl Fn(Vec<String>) + 'static,
) -> Result<(), RunError> {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        let start = Box::new(move || {
            if let Err(e) = run_with(config, app) {
                web_sys::console::error_1(&e.to_string().into());
            }
        });
        web::instance::claim(name, args, start, Box::new(deliver))
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        drop((name, args, config, app, deliver));
        Err(RunError::new(NOT_A_PAGE))
    }
}

/// A page's launch arguments: its address.
///
/// Only in a browser page (`wasm32-unknown-unknown`).
#[cfg(any(all(target_arch = "wasm32", target_os = "unknown"), doc))]
pub fn launch_args() -> Vec<String> {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        web::instance::launch_args()
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        Vec::new()
    }
}

/// True while an app runs in this page.
///
/// Only in a browser page (`wasm32-unknown-unknown`).
#[cfg(any(all(target_arch = "wasm32", target_os = "unknown"), doc))]
pub fn is_running() -> bool {
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    {
        web::driver().is_some()
    }
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    {
        false
    }
}

/// What the page-only functions answer in documentation built for another target.
#[cfg(all(doc, not(all(target_arch = "wasm32", target_os = "unknown"))))]
const NOT_A_PAGE: &str = "this runs only in a browser page (wasm32-unknown-unknown)";

/// The page's session history, for an app's routes: the address's fragment (`#/settings/2`)
/// names the page, and the browser's back and forward move between them.
///
/// Only in a browser page (`wasm32-unknown-unknown`).
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub mod history {
    use crate::web::history as h;

    /// The route in the address: its fragment without the `#`, or after [`use_paths`] its
    /// path under the base, with the query.
    pub fn fragment() -> String {
        h::fragment()
    }

    /// Keeps routes in the address's path under `base` (`Some("/app")` makes
    /// `/app/settings/2`), not in its fragment; `None` goes back to the fragment. The server
    /// must answer every such path with the page.
    pub fn use_paths(base: Option<&str>) {
        h::use_paths(base);
    }

    /// The index [`write`] gave the current entry, if it gave one.
    pub fn index() -> Option<u32> {
        h::index()
    }

    /// The app's entries (route, horizontal and vertical scroll, and the app's own state for
    /// the entry) that [`write`] stored in the current entry, if it stored them: after a
    /// reload, the list as it was.
    pub fn entries() -> Option<Vec<(String, f32, f32, String)>> {
        h::entries()
    }

    /// Adds a history entry at `#fragment` (after [`use_paths`], at that path), numbered
    /// `index`, carrying the app's `entries`; with `replace`, rewrites the current one
    /// instead.
    pub fn write(fragment: &str, index: u32, entries: &[(String, f32, f32, String)], replace: bool) {
        h::write(fragment, index, entries, replace);
    }

    /// Moves `delta` entries back (negative) or forward.
    pub fn go(delta: i32) {
        h::go(delta);
    }

    /// Calls `moved(fragment, index)` when the person goes back or forward or edits the
    /// fragment, and `hiding()` when the page is put away or reloaded (the last moment to
    /// [`write`] the current entry). A second call replaces both.
    pub fn listen(moved: impl Fn(String, Option<u32>) + 'static, hiding: impl Fn() + 'static) {
        h::listen(moved, hiding);
    }

    /// Opens `#fragment` of this page in a new tab.
    pub fn open_in_new_tab(fragment: &str) {
        h::open_in_new_tab(fragment);
    }

    /// Reloads the page.
    pub fn reload() {
        h::reload();
    }
}

/// Files the page fetches as the app needs them, and the device's own interface font.
///
/// Only in a browser page (`wasm32-unknown-unknown`).
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub mod fonts {
    use crate::web::fonts as f;

    /// The address of `path` (`fonts/NotoSansSC-Regular.woff2`), one of the files
    /// `cargo remedy package --target web` writes beside the page: under
    /// [`WebConfig::assets`](crate::WebConfig::assets), the page's own folder by default.
    pub fn asset_url(path: &str) -> String {
        f::asset_url(path)
    }

    /// Fetches `url` and calls `done` with its bytes, or why not (offline and not cached, an
    /// HTTP error), back on the page's thread.
    pub fn fetch_bytes(url: &str, done: impl FnOnce(Result<Vec<u8>, String>) + 'static) {
        let url = url.to_owned();
        wasm_bindgen_futures::spawn_local(async move { done(f::fetch_bytes(&url).await) });
    }

    /// Reads the faces of the font this browser draws `system-ui` text in (Segoe UI on
    /// Windows, Roboto on ChromeOS, the desktop's font on Linux), with the Local Font Access
    /// API, and calls `done` with the family's name and its font files. The face is told by
    /// measuring text in `system-ui` against each installed family, so it is the browser's
    /// own choice, not a guess by platform.
    ///
    /// The browser asks the person once whether the page may use their fonts: call this in
    /// answer to a click or key press (a font choice being made) the first time. Once allowed
    /// it works at any time, such as when the page loads with that choice saved. Where the
    /// browser has no such API (Firefox, Safari, Chrome on phones), or the person declines,
    /// `done` gets the reason and the app keeps its own faces.
    pub fn system_ui_faces(done: impl FnOnce(Result<(String, Vec<Vec<u8>>), String>) + 'static) {
        wasm_bindgen_futures::spawn_local(async move { done(f::system_ui_faces().await) });
    }

    /// The installed family among `families` that this browser draws `system-ui` text in,
    /// told by measuring text; else the platform's usual interface family among them.
    pub fn system_ui_family(families: &[String]) -> Result<Option<String>, String> {
        f::system_ui_family(families)
    }
}
