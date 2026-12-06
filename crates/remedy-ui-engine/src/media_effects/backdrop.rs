//! Backdrops: a Prism effect drawn behind a whole window's interface (an aurora, a fire, a
//! nebula), cheap enough to leave on.
//!
//! ```no_run
//! use remedy_ui_engine::effects::{Instance, library};
//! use remedy_ui_engine::media_effects::{BackdropQuality, backdrop};
//! # fn build(ui: &remedy_ui_engine::view::Ui) -> Option<()> {
//! let (el, view) = backdrop(ui, Instance::new(library("aurora")?), BackdropQuality::Auto);
//! // First child of the window's root: everything after it draws over it.
//! ui.root().child(el);
//! view.set_quality(BackdropQuality::Low); // from a setting, any time
//! # Some(()) }
//! ```
//!
//! - **Under everything, at low resolution.** The element fills its parent (absolute, so it
//!   takes no room from the layout) and draws the effect at the effect's own fraction of the
//!   window's pixels (a quarter to a half), stretched to fill; soft effects look the same. It
//!   has a compositor layer of its own: an effect frame never repaints the interface over it.
//! - **Its own frame rate**, at most the effect's (15 to 30 a second) and the window's ambient
//!   rate, never every vsync.
//! - **Pauses for free.** Minimized, covered and reduced motion draw nothing new (the window's
//!   ambient policy); a backdrop also holds its frame while its window is in the background
//!   ([`backdrop`] sets the window's ambient policy to pause there). A paused backdrop holds
//!   the frame it showed, it does not jump.
//! - **Straight into the composite.** On the GPU renderer the backdrop's picture is the
//!   whole of its layer, so the compositor samples it straight into the frame: a new effect
//!   frame rasters no tiles, it only composites (the CPU renderer, which has no textures,
//!   rasters the effect's picture as before).
//! - **Smooth at any frame rate, with no bands.** The effect draws at its own rate (15 to 30
//!   a second) at a fraction of the window's pixels; a present pass (one triangle) stretches
//!   it to the window with a cubic filter, blends between the two effect frames around the
//!   moment shown so it moves at the tier's rate, and dithers so slow gradients show no 8-bit
//!   bands.
//! - **Quality tiers** ([`BackdropQuality`]): High (the effect as written, presented at up
//!   to 30 frames a second), Low (60 % resolution, at most 12 frames a second, drawn light:
//!   half the particles, no secondary effects, and the effect's Low variant: its noise with
//!   about 60 % of the octaves), Off (the effect's still frame, drawn once) and Auto: High on a discrete GPU,
//!   80 % resolution at 20 frames a second on an integrated one, Low while the system saves
//!   power, and the still frame on a software GPU adapter or the CPU renderer.
//! - **Slows down when nobody is there.** After a minute without pointer or key input a
//!   backdrop draws at most 10 frames a second, after five minutes 5; input brings it back.

use std::cell::Cell;
use std::rc::Rc;

use remedy_ui_core::Insets;
use remedy_ui_core::layout::{Length, Position};

use crate::effects::Instance;
use crate::media_effects::{EffectView, effect_view};
use crate::view::{El, Ui};

/// How much a backdrop may cost: a user setting, Auto by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BackdropQuality {
    /// High on a discrete GPU, a little lower on an integrated one, Low while the system
    /// saves power, and Off (the still frame) on a software GPU adapter or the CPU renderer.
    #[default]
    Auto,
    /// The effect as written: its resolution scale and frame rate (capped at 30).
    High,
    /// 60 % of the effect's resolution, at most 12 frames a second, drawn light.
    Low,
    /// No motion: the effect's still frame, drawn once and kept.
    Off,
}

impl BackdropQuality {
    /// Every quality, in settings order.
    pub const ALL: [BackdropQuality; 4] =
        [BackdropQuality::Auto, BackdropQuality::High, BackdropQuality::Low, BackdropQuality::Off];

    /// Its name in English settings ("Auto", "High", "Low", "Off").
    pub fn label(self) -> &'static str {
        match self {
            BackdropQuality::Auto => "Auto",
            BackdropQuality::High => "High",
            BackdropQuality::Low => "Low",
            BackdropQuality::Off => "Off",
        }
    }

    /// Parses a [`label`](Self::label), ignoring case.
    pub fn parse(s: &str) -> Option<BackdropQuality> {
        BackdropQuality::ALL.into_iter().find(|q| q.label().eq_ignore_ascii_case(s.trim()))
    }
}

/// What a fixed tier sets on the effect element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tier {
    pub(crate) resolution: f32,
    pub(crate) max_fps: u32,
    pub(crate) light: bool,
    pub(crate) still: bool,
}

pub(crate) const HIGH: Tier = Tier { resolution: 1.0, max_fps: 30, light: false, still: false };
/// What Auto picks on an integrated GPU: a little less resolution and frame rate than High,
/// the same picture.
pub(crate) const MEDIUM: Tier = Tier { resolution: 0.8, max_fps: 20, light: false, still: false };
pub(crate) const LOW: Tier = Tier { resolution: 0.6, max_fps: 12, light: true, still: false };
pub(crate) const OFF: Tier = Tier { resolution: 1.0, max_fps: 30, light: false, still: true };

/// What kind of GPU draws the effect, for Auto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GpuClass {
    /// A discrete GPU.
    Discrete,
    /// An integrated or virtual GPU, or one that does not say.
    Integrated,
    /// A software adapter (WARP, lavapipe, llvmpipe): the CPU in disguise.
    Software,
}

/// The tier Auto picks: the effect's still frame on the CPU renderer and on a software GPU
/// adapter; Low while the system saves power; High on a discrete GPU and Medium on any other.
pub(crate) fn auto_tier(gpu_path: bool, class: GpuClass, power_saving: bool) -> Tier {
    match (gpu_path, class) {
        (false, _) | (true, GpuClass::Software) => OFF,
        _ if power_saving => LOW,
        (true, GpuClass::Discrete) => HIGH,
        (true, GpuClass::Integrated) => MEDIUM,
    }
}

/// The most frames a second a backdrop draws after `idle` without pointer or key input:
/// as written for the first minute, then 10, then 5 after five minutes. Input brings it back
/// on the next frame.
pub(crate) fn idle_fps(idle: std::time::Duration) -> u32 {
    match idle.as_secs() {
        0..60 => u32::MAX,
        60..300 => 10,
        _ => 5,
    }
}

/// The Low variant of an effect's source: every noise sum (`fbm`, `ridged`, `turbulence`)
/// with about 60 % of its octaves (at least 2), the same picture with less fine detail and
/// about half the work. `None` when nothing changes.
pub(crate) fn lite_source(src: &str) -> Option<String> {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    let mut changed = false;
    while let Some(at) = ["fbm(", "ridged(", "turbulence("]
        .iter()
        .filter_map(|f| rest.find(f).map(|i| (i, f.len())))
        .min_by_key(|(i, _)| *i)
    {
        let (i, len) = at;
        // A name that only ends in one (`myfbm(`) is not one.
        let word = rest[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
        let open = i + len;
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        if word {
            continue;
        }
        // The call's last top-level argument, up to its closing parenthesis.
        let mut depth = 0usize;
        let mut last_comma = None;
        let mut close = None;
        for (k, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => {
                    close = Some(k);
                    break;
                }
                ')' => depth -= 1,
                ',' if depth == 0 => last_comma = Some(k),
                _ => {}
            }
        }
        let (Some(comma), Some(close)) = (last_comma, close) else { continue };
        let arg = rest[comma + 1..close].trim();
        if let Ok(n) = arg.parse::<u32>()
            && n >= 3
        {
            let lite = ((n * 3).div_ceil(5)).max(2);
            // Calls nested in the other arguments take theirs away too.
            let inner = &rest[..comma];
            match lite_source(inner) {
                Some(inner) => out.push_str(&inner),
                None => out.push_str(inner),
            }
            out.push(',');
            out.push(' ');
            out.push_str(&lite.to_string());
            rest = &rest[close..];
            changed = true;
        }
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// The app's handle to a backdrop. Cheap to clone; UI thread only.
#[derive(Clone)]
pub struct Backdrop {
    view: EffectView,
    quality: Rc<Cell<BackdropQuality>>,
}

impl Backdrop {
    /// Changes the quality (a user setting); takes effect on the next frame.
    pub fn set_quality(&self, quality: BackdropQuality) {
        self.quality.set(quality);
        let fixed = match quality {
            BackdropQuality::Auto => None,
            BackdropQuality::High => Some(HIGH),
            BackdropQuality::Low => Some(LOW),
            BackdropQuality::Off => Some(OFF),
        };
        self.view.set_tier(fixed);
    }

    /// The quality set.
    pub fn quality(&self) -> BackdropQuality {
        self.quality.get()
    }

    /// The effect element's handle: parameters, stats.
    pub fn view(&self) -> &EffectView {
        &self.view
    }
}

/// A backdrop drawing `instance` at `quality`: an element that fills its parent (absolute),
/// for the first child of the window's root (or of any container whose other children should
/// draw over it). Also sets the window's ambient policy to pause ambient motion while the
/// window is in the background (the backdrop holds its frame).
#[track_caller]
pub fn backdrop(ui: &Ui, instance: Instance, quality: BackdropQuality) -> (El, Backdrop) {
    // The Low variant of a built-in effect, compiled once here.
    let full = instance.effect().clone();
    let low = crate::effects::library_source(&full.name)
        .and_then(lite_source)
        .and_then(|src| crate::effects::Effect::compile(&src).ok())
        .map(std::sync::Arc::new);
    let (el, view) = effect_view(ui, instance);
    if let Some(low) = low {
        view.set_variants(full, low);
    }
    let el = el.grow(0.0).layout(|l| {
        l.position = Position::Absolute;
        l.inset = Insets::ZERO;
        l.width = Length::Percent(1.0);
        l.height = Length::Percent(1.0);
    });
    let mut policy = ui.ambient_policy();
    policy.unfocused_fps = 0;
    ui.set_ambient_policy(policy);
    let b = Backdrop { view, quality: Rc::new(Cell::new(quality)) };
    b.set_quality(quality);
    (el, b)
}

#[cfg(test)]
mod tests {
    use super::lite_source;

    #[test]
    fn the_low_variant_sums_fewer_octaves() {
        let src = "let a = fbm(p * 2.0, 5); let b = ridged(vec2(fbm(q, 4), 1.0), 3); let c = myfbm(p, 6);";
        assert_eq!(
            lite_source(src).as_deref(),
            Some("let a = fbm(p * 2.0, 3); let b = ridged(vec2(fbm(q, 3), 1.0), 2); let c = myfbm(p, 6);")
        );
        assert_eq!(lite_source("let a = fbm(p, 2);"), None, "nothing to take away");
        // Every built-in backdrop's variant compiles.
        for name in ["aurora", "fire", "nebula", "mesh_gradient", "clouds"] {
            let Some(src) = crate::effects::library_source(name) else { continue };
            if let Some(lite) = lite_source(src) {
                assert!(crate::effects::Effect::compile(&lite).is_ok(), "{name}'s Low variant compiles");
            }
        }
    }
}
