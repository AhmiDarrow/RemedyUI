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
//! - **Quality tiers** ([`BackdropQuality`]): High (the effect as written), Low (60 %
//!   resolution, at most 12 frames a second, drawn light: half the particles, no secondary
//!   effects), Off (the effect's still frame, drawn once) and Auto: High on a hardware GPU, Low
//!   on a software GPU adapter or while the system saves power, Off on the CPU renderer.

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
    /// High on a hardware GPU, Low on a software GPU adapter or while the system saves
    /// power, Off on the CPU renderer.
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
pub(crate) const LOW: Tier = Tier { resolution: 0.6, max_fps: 12, light: true, still: false };
pub(crate) const OFF: Tier = Tier { resolution: 1.0, max_fps: 30, light: false, still: true };

/// The tier Auto picks: on the GPU renderer, High unless the adapter is a software one or the
/// system saves power (Low); on the CPU renderer, Off.
pub(crate) fn auto_tier(gpu_path: bool, software: bool, power_saving: bool) -> Tier {
    if !gpu_path {
        OFF
    } else if software || power_saving {
        LOW
    } else {
        HIGH
    }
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
    let (el, view) = effect_view(ui, instance);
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
