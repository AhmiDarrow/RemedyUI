//! Prism effects as elements: an `.rfx` effect (fire, water, a starfield, a raymarched orb)
//! drawn in an element, by the GPU kernel in windows the GPU renderer draws and by the CPU
//! renderer elsewhere, with nothing for the app to decide.
//!
//! ```no_run
//! use remedy_ui_engine::effects::{Instance, library};
//! use remedy_ui_engine::media_effects::effect_view;
//! # fn build(ui: &remedy_ui_engine::view::Ui) -> Result<(), Box<dyn std::error::Error>> {
//! let fire = library("fire").ok_or("no fire")?;
//! let (el, view) = effect_view(ui, Instance::new(fire));
//! ui.root().child(el);
//! view.set("intensity", 1.4)?; // from the app, a theme, or a script, at event rate
//! # Ok(()) }
//! ```
//!
//! - **Motion under the window's ambient policy.** The element draws a new frame at the
//!   effect's own rate (`fps` in the effect), never faster than the window's ambient rate,
//!   only while it is seen; it gets a compositor layer of its own, so a frame costs only the
//!   effect. In Light mode and while saving power, effects draw light (`light` reads 1, half
//!   the particles). Paused, Still, reduced motion, hidden: the effect's still frame (`still`
//!   in the effect), drawn once and kept.
//! - **Both renderers.** On the GPU the effect runs on Prism's fixed kernel into textures the
//!   element owns; on the CPU, on the interpreter, at the effect's resolution scale.
//! - **A quality ladder on both renderers.** If frames take longer than the budget
//!   ([`EffectView::set_cpu_budget`], 4 ms by default), the element steps down: half
//!   resolution, a quarter at no more than 15 frames a second, then the still frame. It steps
//!   back up when frames are cheap again. Heavy effects also ask for the GPU renderer. On the
//!   GPU the effect's GPU time is sampled every few frames with timestamp queries (where the
//!   device has them) and held to [`EffectView::set_gpu_budget`] (2 ms by default): half
//!   resolution, then a quarter at no more than 30 frames a second; it never stops moving.
//! - **Static effects cost nothing after their first frame.** An effect whose picture does not
//!   change with time ([`Effect::animated`] false: paper, a texture) is drawn once per size and
//!   parameter change, like a still frame, and asks for no frames.
//! - **Parameters** are set by name ([`EffectView::set`]), typed and clamped; each change
//!   draws a new frame. Pictures bind to texture parameters ([`EffectView::set_texture`]).
//!
//! Layer 5: built from public engine APIs.

mod backdrop;
#[cfg(feature = "media-effects-gpu")]
mod present;

pub use backdrop::{Backdrop, BackdropChoice, BackdropQuality, backdrop, backdrop_from_source, choose};

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use crate::effects::{CompileError, CpuEffect, Effect, FrameInput, Instance, Limits, ParamError, Value};
use crate::paint::{Blend, Image, Item, Sampling};
use crate::view::{El, ElementId, PaintCx, Ui, WeakUi};
use remedy_ui_core::time::Instant;
use remedy_ui_core::{CornerRadii, Rect};

/// Where the element's frames are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Backend {
    /// Nothing drawn yet.
    #[default]
    None,
    /// The GPU kernel.
    Gpu,
    /// The CPU interpreter.
    Cpu,
}

/// How the element is doing ([`EffectView::stats`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct EffectStats {
    /// Frames rendered (still frames included).
    pub frames: u64,
    /// Still frames rendered.
    pub stills: u64,
    /// Where the latest frame was drawn.
    pub backend: Backend,
    /// The quality step: 0 full, 1 half resolution, 2 a quarter (at most 15 fps on the CPU,
    /// 30 on the GPU), 3 still (the CPU only).
    pub level: u8,
    /// The latest sampled GPU time of a frame, where the device measures it.
    pub gpu_time: Option<Duration>,
    /// The latest frame's render time on the CPU (zero on the GPU, whose work is queued).
    pub last: Duration,
    /// Size of the latest picture, in pixels.
    pub pixels: (u32, u32),
}

/// The CPU quality ladder: resolution multiplier and frame-rate cap for each step.
const LADDER: [(f32, u32); 3] = [(1.0, u32::MAX), (0.5, u32::MAX), (0.25, 15)];
/// The GPU quality ladder: the same steps, a gentler rate cap, and no still frame.
const GPU_LADDER: [(f32, u32); 3] = [(1.0, u32::MAX), (0.5, u32::MAX), (0.25, 30)];
/// Steps that are cheap for this long climb back up.
const CLIMB_AFTER: u32 = 90;

#[cfg(feature = "media-effects-gpu")]
struct GpuSide {
    ctx: crate::render_gpu::GpuContext,
    fx: crate::render_gpu::effects::GpuEffect,
    /// Two registered textures: drawn into in turn.
    buffers: Vec<(crate::render_gpu::wgpu::Texture, u64)>,
    front: usize,
    frame: u64,
    /// A backdrop's present pass ([`present`]), once it draws one.
    present: Option<present::Present>,
    /// A backdrop's blended frames: `Some(k)` while `buffers[front]` holds effect frame `k`
    /// and the other buffer frame `k + 1`.
    pair: Option<i64>,
}

#[cfg(feature = "media-effects-gpu")]
impl GpuSide {
    fn release(&mut self) {
        for (_, id) in self.buffers.drain(..) {
            self.ctx.unregister_texture(id);
        }
        if let Some(p) = self.present.as_mut() {
            p.release(&self.ctx);
        }
        self.pair = None;
    }
}

struct State {
    instance: Instance,
    cpu: CpuEffect,
    #[cfg(feature = "media-effects-gpu")]
    gpu: Option<GpuSide>,
    /// The still frame drawn, with what it was drawn for.
    still: Option<((u32, u32, u64, bool), Item)>,
    stats: EffectStats,
    /// Recent CPU frame cost (moving average, seconds) and frames below the budget.
    cost: f64,
    cheap: u32,
    budget: Duration,
    gpu_budget: Duration,
    /// The most a frame's buffers may be on a side, in device pixels.
    max_side: u32,
    /// The renderer the ladder measured last: a change starts it again from the top.
    measured_on: Backend,
    /// The element's size in device pixels when last painted: a new size measures again.
    size: (u32, u32),
    /// A multiplier on the effect's own resolution scale (quality tiers; default 1).
    res_mul: f32,
    /// The most frames a second the element draws, on top of the effect's own rate.
    fps_cap: u32,
    /// Always show the still frame (motion off), whatever the ambient policy says.
    still_only: bool,
    /// Draw light (half the particles, no secondary passes) whatever the policy says.
    force_light: bool,
    /// The latest moving frame, with what it was drawn for: shown again while motion is
    /// paused (a background window, a minimized one) instead of jumping to the still frame.
    held: Option<((u32, u32, u64, bool), Item)>,
    /// A backdrop's quality tier: `Some` fixed, `None` (with `auto`) picked each frame.
    tier: Option<backdrop::Tier>,
    /// Picks the tier each frame ([`BackdropQuality::Auto`]).
    auto: bool,
    /// What kind of GPU draws the effect (for Auto), once asked.
    class: Option<backdrop::GpuClass>,
    /// A backdrop's effect as written and its Low variant (fewer noise octaves), drawn by
    /// the tiers that draw light.
    variants: Option<(std::sync::Arc<Effect>, std::sync::Arc<Effect>)>,
}

struct Shared {
    state: RefCell<State>,
    ui: WeakUi,
    id: Cell<Option<ElementId>>,
    closed: Cell<bool>,
}

/// The app's handle to an effect element. Cheap to clone; UI thread only.
#[derive(Clone)]
pub struct EffectView(Rc<Shared>);

impl std::fmt::Debug for EffectView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.0.state.borrow();
        write!(f, "EffectView({}, {:?})", s.instance.effect().name, s.stats)
    }
}

impl EffectView {
    fn changed(&self) {
        {
            let mut s = self.0.state.borrow_mut();
            s.still = None;
        }
        if let (Some(ui), Some(id)) = (self.0.ui.upgrade(), self.0.id.get())
            && !self.0.closed.get()
        {
            ui.element(id).repaint();
        }
    }

    /// Sets parameter `name` (clamped to its range) and draws a new frame.
    pub fn set(&self, name: &str, value: impl Into<Value>) -> Result<(), ParamError> {
        let changed = {
            let mut s = self.0.state.borrow_mut();
            let before = s.instance.version();
            s.instance.set(name, value)?;
            s.instance.version() != before
        };
        if changed {
            self.changed();
        }
        Ok(())
    }

    /// The value of parameter `name`.
    pub fn get(&self, name: &str) -> Option<Value> {
        self.0.state.borrow().instance.get(name)
    }

    /// Binds a picture to texture parameter `name` and draws a new frame.
    pub fn set_texture(&self, name: &str, image: Option<Image>) -> Result<(), ParamError> {
        self.0.state.borrow_mut().instance.set_texture(name, image)?;
        self.changed();
        Ok(())
    }

    /// The effect.
    pub fn effect(&self) -> std::sync::Arc<Effect> {
        self.0.state.borrow().instance.effect().clone()
    }

    /// How the element is doing.
    pub fn stats(&self) -> EffectStats {
        self.0.state.borrow().stats
    }

    /// The most a CPU frame may take before the element lowers its quality (default 4 ms).
    pub fn set_cpu_budget(&self, budget: Duration) {
        self.0.state.borrow_mut().budget = budget;
    }

    /// The most a frame's GPU time may be before the element lowers its quality on the GPU
    /// (default 2 ms). Measured where the device has timestamp queries.
    pub fn set_gpu_budget(&self, budget: Duration) {
        self.0.state.borrow_mut().gpu_budget = budget;
    }

    /// A multiplier on the effect's own resolution scale, 0.05 to 1 (default 1): lower is
    /// cheaper and softer. Quality tiers use it ([`Backdrop`]).
    pub fn set_resolution(&self, multiplier: f32) {
        let m = if multiplier.is_finite() { multiplier.clamp(0.05, 1.0) } else { 1.0 };
        self.0.state.borrow_mut().res_mul = m;
        self.changed();
    }

    /// The most frames a second the element draws (it never draws faster than the effect's
    /// own rate or the window's ambient rate either). 0 means no extra cap.
    pub fn set_max_fps(&self, fps: u32) {
        self.0.state.borrow_mut().fps_cap = if fps == 0 { u32::MAX } else { fps };
        self.changed();
    }

    /// A backdrop's tier: `Some` fixed, `None` Auto.
    pub(crate) fn set_tier(&self, tier: Option<backdrop::Tier>) {
        {
            let mut s = self.0.state.borrow_mut();
            s.auto = tier.is_none();
            s.tier = tier;
        }
        self.changed();
    }

    /// Sets a backdrop's effect as written and its Low variant.
    pub(crate) fn set_variants(&self, full: std::sync::Arc<Effect>, low: std::sync::Arc<Effect>) {
        self.0.state.borrow_mut().variants = Some((full, low));
        self.changed();
    }

    /// Holds the element on its still frame (motion off) while `on`, drawn once and kept.
    pub fn set_still(&self, on: bool) {
        self.0.state.borrow_mut().still_only = on;
        self.changed();
    }

    /// Draws light (half the particles, no secondary effects) while `on`, as in the ambient
    /// policy's Light mode.
    pub fn set_light(&self, on: bool) {
        self.0.state.borrow_mut().force_light = on;
        self.changed();
    }

    /// The most the effect's frames may be on a side, in device pixels (default
    /// [`FrameInput::DEFAULT_MAX_SIDE`], 4096): a larger element draws its effect at this size
    /// and is stretched to fill. The GPU renderer also holds it to its device's texture limit.
    /// A frame's buffers cost 4 bytes a pixel each, so a raised side costs memory with its
    /// square (bounded too by `effects::set_max_effect_pixels`).
    pub fn set_max_side(&self, side: u32) {
        self.0.state.borrow_mut().max_side = side;
        self.changed();
    }

    /// False once the element is gone.
    pub fn is_open(&self) -> bool {
        !self.0.closed.get()
    }
}

/// An element drawing `instance`, and the handle to change it. The element grows to fill
/// its parent's free space by default; size it like any element.
#[track_caller]
pub fn effect_view(ui: &Ui, instance: Instance) -> (El, EffectView) {
    let heavy = instance.effect().cost > 400;
    let shared = Rc::new(Shared {
        state: RefCell::new(State {
            instance,
            cpu: CpuEffect::new(),
            #[cfg(feature = "media-effects-gpu")]
            gpu: None,
            still: None,
            stats: EffectStats::default(),
            cost: 0.0,
            cheap: 0,
            budget: Duration::from_millis(4),
            gpu_budget: Duration::from_millis(2),
            max_side: FrameInput::DEFAULT_MAX_SIDE,
            measured_on: Backend::None,
            size: (0, 0),
            res_mul: 1.0,
            fps_cap: u32::MAX,
            still_only: false,
            force_light: false,
            held: None,
            tier: None,
            auto: false,
            class: None,
            variants: None,
        }),
        ui: ui.downgrade(),
        id: Cell::new(None),
        closed: Cell::new(false),
    });
    // Heavy effects ask for the GPU renderer, where the app lets the runner choose.
    if heavy {
        ui.prefer_gpu();
    }
    let gpu_window = ui.gpu_rendering();
    let painting = shared.clone();
    let el = ui.el("effect").grow(1.0).paint(move |cx| {
        let on_gpu = gpu_window.get();
        paint(&painting, cx, on_gpu);
    });
    shared.id.set(Some(el.id()));
    let closing = shared.clone();
    let el = el.on_removed(move || {
        closing.closed.set(true);
        #[cfg(feature = "media-effects-gpu")]
        if let Ok(mut s) = closing.state.try_borrow_mut()
            && let Some(mut g) = s.gpu.take()
        {
            g.release();
        }
    });
    (el, EffectView(shared))
}

/// Compiles `source` with `limits` ([`Limits::untrusted`] for themes and scripts) and makes
/// an element of it.
#[track_caller]
pub fn effect_from_source(ui: &Ui, source: &str, limits: &Limits) -> Result<(El, EffectView), CompileError> {
    let effect = Effect::compile_with(source, limits)?;
    Ok(effect_view(ui, Instance::new(effect.shared())))
}

fn paint(shared: &Shared, cx: &mut PaintCx<'_>, on_gpu: bool) {
    if shared.closed.get() {
        return;
    }
    let Ok(mut s) = shared.state.try_borrow_mut() else { return };
    // A new size is a new situation: the ladder measures again from the top.
    let size = ((cx.size.width * cx.scale).round() as u32, (cx.size.height * cx.scale).round() as u32);
    if s.size != size {
        s.size = size;
        s.stats.level = 0;
        s.cost = 0.0;
        s.cheap = 0;
    }
    let gpu_path = on_gpu && cfg!(feature = "media-effects-gpu");
    // Each renderer has its own ladder: moving to the other starts from the top.
    let side = if gpu_path { Backend::Gpu } else { Backend::Cpu };
    if s.measured_on != side {
        s.measured_on = side;
        s.stats.level = 0;
        s.cost = 0.0;
        s.cheap = 0;
    }
    let level = usize::from(s.stats.level);
    // On the CPU the ladder may hold the effect still; on the GPU it keeps moving.
    let (res, fps_cap) = if gpu_path {
        GPU_LADDER.get(level).copied().unwrap_or((0.25, 30))
    } else {
        LADDER.get(level).copied().unwrap_or((1.0, 0))
    };
    let tier = if s.auto {
        let class =
            if gpu_path { *s.class.get_or_insert_with(gpu_class) } else { backdrop::GpuClass::Software };
        let saving = cx.power_saving();
        Some(backdrop::auto_tier(gpu_path, class, saving))
    } else {
        s.tier
    };
    let (res_mul, fps_mul, still_only, force_light) = match tier {
        Some(t) => (
            s.res_mul * t.resolution,
            s.fps_cap.min(t.max_fps),
            s.still_only || t.still,
            s.force_light || t.light,
        ),
        None => (s.res_mul, s.fps_cap, s.still_only, s.force_light),
    };
    // Tiers that draw light draw a backdrop's Low variant, when it has one.
    if let (Some(t), Some((full, low))) = (tier, s.variants.clone()) {
        let want = if t.light { low } else { full };
        if !std::sync::Arc::ptr_eq(s.instance.effect(), &want) {
            s.instance = s.instance.with_effect(want);
            s.still = None;
            s.held = None;
            #[cfg(feature = "media-effects-gpu")]
            if let Some(g) = s.gpu.as_mut() {
                g.pair = None;
            }
        }
    }
    let effect = s.instance.effect().clone();
    let res = res * res_mul;
    // A backdrop (an element with a tier) slows down while nobody points or types.
    let idle_cap = if tier.is_some() { backdrop::idle_fps(cx.input_idle()) } else { u32::MAX };
    let fps_cap = fps_cap.min(fps_mul).min(idle_cap);
    // An element with no area draws nothing, so it asks for no frames either.
    let rect = Rect::new(0.0, 0.0, cx.size.width, cx.size.height);
    if rect.is_empty() {
        return;
    }
    // A picture that does not change with time is drawn once, like a still frame: it asks for
    // no frames at all.
    // A backdrop on the GPU presents at its tier's rate and blends between effect frames
    // drawn at the effect's own (lower) rate; anything else draws at the effect's rate.
    let effect_fps = effect.fps.min(fps_cap).max(1);
    let presents = gpu_path && tier.is_some();
    let present_fps = if presents { fps_cap.clamp(effect_fps, 60) } else { effect_fps };
    let live = if !effect.animated || still_only || (!gpu_path && level >= LADDER.len()) {
        None
    } else if tier.is_some() {
        // A backdrop holds its frame while the window is in the background (the rest of the
        // app's ambient motion follows the policy's own unfocused rate).
        cx.ambient_while_focused(present_fps)
    } else {
        cx.ambient_at(present_fps)
    };
    let (time, light) = match live {
        Some(tick) => (tick.t.as_secs_f32(), tick.light),
        None => (effect.still, false),
    };
    let mut input = FrameInput::new(cx.size.width, cx.size.height, cx.scale * res, time);
    input.light = light || force_light;
    input.max_side = s.max_side;
    let blend = effect.blend;
    let push = |cx: &mut PaintCx<'_>, item: Item| {
        if blend != Blend::Normal {
            cx.list.push(Item::PushLayer { opacity: 1.0, blend });
            cx.list.push(item);
            cx.list.push(Item::PopLayer);
        } else {
            cx.list.push(item);
        }
    };
    // A still frame is drawn once for its size, parameters and renderer, then kept.
    let key = {
        let w = (cx.size.width * cx.scale * res).round() as u32;
        let h = (cx.size.height * cx.scale * res).round() as u32;
        (w, h, s.instance.version(), gpu_path)
    };
    if live.is_none()
        && let Some((k, item)) = &s.still
        && *k == key
    {
        let item = item.clone();
        push(cx, item);
        return;
    }
    // Motion paused (a background or hidden window, power saving): hold the latest moving
    // frame rather than jump to the still one. Turning motion off on purpose (`set_still`,
    // the Still policy, reduced motion, a picture that does not move) shows the still frame.
    // Motion chosen off (the Still policy, reduced motion) shows the still frame too.
    let chosen_still = cx.reduced_motion || cx.motion_off();
    let paused = live.is_none()
        && effect.animated
        && !still_only
        && !chosen_still
        && (gpu_path || level < LADDER.len());
    if paused
        && let Some((k, item)) = &s.held
        && *k == key
    {
        let item = item.clone();
        push(cx, item);
        return;
    }
    #[cfg(feature = "media-effects-gpu")]
    let presented = if presents {
        // The window's pixels, held to a sane size: the present pass stretches to them.
        let (w, h) = (cx.size.width * cx.scale, cx.size.height * cx.scale);
        let fit = (2560.0 / w.max(h)).min(1.0);
        let full = (((w * fit).round() as u32).max(1), ((h * fit).round() as u32).max(1));
        let at = live.map(|_| (time, effect_fps));
        draw_backdrop(&mut s, &input, rect, at, full).map(|(item, sampled)| {
            // Moving frames hold the effect to the GPU budget, as any effect's do.
            if let (Some(t), Some(_)) = (sampled, live) {
                let budget = s.gpu_budget.as_secs_f64();
                ladder(&mut s, t.as_secs_f64(), budget, GPU_LADDER.len() - 1);
            }
            item
        })
    } else {
        None
    };
    #[cfg(not(feature = "media-effects-gpu"))]
    let presented: Option<Item> = None;
    let item = match presented {
        Some(i) => i,
        None => match draw(&mut s, &input, rect, gpu_path, live.is_some()) {
            Some(i) => i,
            None => return,
        },
    };
    s.stats.frames += 1;
    if live.is_none() {
        s.stats.stills += 1;
        s.still = Some((key, item.clone()));
    } else {
        // The compositor samples a GPU picture when it composites, so a kept still frame
        // naming a buffer this frame may draw into again is not kept.
        if gpu_path {
            s.still = None;
        }
        s.held = Some((key, item.clone()));
    }
    push(cx, item);
}

/// What kind of GPU the process's device is (for a backdrop's Auto quality).
fn gpu_class() -> backdrop::GpuClass {
    #[cfg(feature = "media-effects-gpu")]
    {
        use crate::render_gpu::{GpuContext, LadderOptions, Rung, wgpu};
        let Ok(c) = GpuContext::shared(&LadderOptions::default()) else {
            return backdrop::GpuClass::Software;
        };
        if c.rung == Rung::Software {
            return backdrop::GpuClass::Software;
        }
        match c.adapter.get_info().device_type {
            wgpu::DeviceType::Cpu => backdrop::GpuClass::Software,
            wgpu::DeviceType::DiscreteGpu => backdrop::GpuClass::Discrete,
            _ => backdrop::GpuClass::Integrated,
        }
    }
    #[cfg(not(feature = "media-effects-gpu"))]
    backdrop::GpuClass::Software
}

/// Renders one frame on the chosen side, falling back to the CPU when the GPU cannot. Only a
/// `live` frame is measured for the quality ladder: a still frame is drawn once and kept, so
/// its cost says nothing about a frame rate and must not lower its own resolution.
fn draw(s: &mut State, input: &FrameInput, rect: Rect, gpu_path: bool, live: bool) -> Option<Item> {
    #[cfg(feature = "media-effects-gpu")]
    if gpu_path && let Some(item) = draw_gpu(s, input, rect) {
        s.stats.backend = Backend::Gpu;
        s.stats.last = Duration::ZERO;
        if let Some(t) = s.gpu.as_mut().and_then(|g| g.fx.take_gpu_time()) {
            s.stats.gpu_time = Some(t);
            if live {
                let budget = s.gpu_budget.as_secs_f64();
                ladder(s, t.as_secs_f64(), budget, GPU_LADDER.len() - 1);
            }
        }
        return Some(item);
    }
    let _ = gpu_path;
    let started = Instant::now();
    let pic = s.cpu.render(&s.instance, input);
    let took = started.elapsed();
    s.stats.backend = Backend::Cpu;
    s.stats.last = took;
    s.stats.pixels = (pic.width, pic.height);
    if live {
        let budget = s.budget.as_secs_f64();
        ladder(s, took.as_secs_f64(), budget, LADDER.len());
    }
    let image = Image::new(pic.width, pic.height, pic.pixels.into());
    Some(Item::Image { image, rect, radii: CornerRadii::ZERO, sampling: Sampling::Linear })
}

/// The quality ladder: a moving average of frame cost `secs` against `budget`, stepping down
/// (to at most `lowest`) when over and back up after a run of cheap measures.
fn ladder(s: &mut State, secs: f64, budget: f64, lowest: usize) {
    s.cost = if s.cost == 0.0 { secs } else { s.cost * 0.8 + secs * 0.2 };
    if s.cost > budget && usize::from(s.stats.level) < lowest {
        s.stats.level += 1;
        s.cost = 0.0;
        s.cheap = 0;
    } else if s.cost < budget / 4.0 && s.stats.level > 0 {
        s.cheap += 1;
        // GPU measures come every few frames, so they climb after fewer of them.
        let after = if s.measured_on == Backend::Gpu { CLIMB_AFTER / 8 } else { CLIMB_AFTER };
        if s.cheap > after {
            s.stats.level -= 1;
            s.cheap = 0;
            s.cost = 0.0;
        }
    } else {
        s.cheap = 0;
    }
}

/// A backdrop frame on the GPU: the effect frames around `at` (time, effect frames a second;
/// `None` for the still frame) drawn as needed, blended and stretched to `full` pixels by
/// the present pass.
#[cfg(feature = "media-effects-gpu")]
fn draw_backdrop(
    s: &mut State,
    input: &FrameInput,
    rect: Rect,
    at: Option<(f32, u32)>,
    full: (u32, u32),
) -> Option<(Item, Option<Duration>)> {
    let ready = gpu_buffers(s, input)?;
    let State { gpu, instance, stats, .. } = s;
    let g = gpu.as_mut()?;
    if ready {
        g.pair = None;
    }
    let render = |g: &mut GpuSide, slot: usize, time: f32| -> bool {
        let mut i = *input;
        i.time = time;
        let Some((texture, _)) = g.buffers.get(slot) else { return false };
        let (rendered, error) = g.ctx.catch_errors(|| g.fx.render(&g.ctx, instance, &i, texture));
        rendered.is_ok() && error.is_none()
    };
    let towards = match at {
        None => {
            g.pair = None;
            if !render(g, g.front, input.time) {
                return None;
            }
            0.0
        }
        Some((t, fps)) => {
            let period = 1.0 / f64::from(fps.max(1));
            let k = (f64::from(t) / period).floor() as i64;
            let ok = match g.pair {
                Some(p) if p == k => true,
                Some(p) if p + 1 == k => {
                    g.front = 1 - g.front;
                    render(g, 1 - g.front, ((k + 1) as f64 * period) as f32)
                }
                _ => {
                    render(g, g.front, (k as f64 * period) as f32)
                        && render(g, 1 - g.front, ((k + 1) as f64 * period) as f32)
                }
            };
            if !ok {
                g.pair = None;
                return None;
            }
            g.pair = Some(k);
            (f64::from(t) / period - k as f64) as f32
        }
    };
    let ctx = g.ctx.clone();
    let present = g.present.get_or_insert_with(|| present::Present::new(&ctx));
    let a = &g.buffers.get(g.front)?.0;
    let b = &g.buffers.get(1 - g.front)?.0;
    let texture = present.draw(&ctx, a, b, towards, full)?;
    if let Some((t, _)) = g.buffers.get(g.front) {
        stats.pixels = (t.width(), t.height());
    }
    stats.backend = Backend::Gpu;
    stats.last = Duration::ZERO;
    let sampled = g.fx.take_gpu_time();
    if let Some(t) = sampled {
        stats.gpu_time = Some(t);
    }
    Some((Item::Texture { texture, rect, radii: CornerRadii::ZERO }, sampled))
}

/// Makes sure the GPU side exists on the current device with two effect buffers of the
/// size `input` draws: `Some(true)` when they were made just now (holding nothing yet).
#[cfg(feature = "media-effects-gpu")]
fn gpu_buffers(s: &mut State, input: &FrameInput) -> Option<bool> {
    use crate::render_gpu::effects::GpuEffect;
    use crate::render_gpu::{FORMAT, GpuContext, LadderOptions, wgpu};
    let ctx = GpuContext::shared(&LadderOptions::default()).ok()?;
    if s.gpu.as_ref().is_none_or(|g| g.ctx.is_lost() || g.ctx.device_serial() != ctx.device_serial()) {
        if let Some(mut old) = s.gpu.take() {
            old.release();
        }
        s.gpu = Some(GpuSide {
            fx: GpuEffect::new(&ctx),
            ctx: ctx.clone(),
            buffers: Vec::new(),
            front: 0,
            frame: 0,
            present: None,
            pair: None,
        });
    }
    let g = s.gpu.as_mut()?;
    let (w, h) = GpuEffect::output_size(s.instance.effect(), input);
    if g.buffers.len() >= 2 && g.buffers.iter().all(|(t, _)| (t.width(), t.height()) == (w, h)) {
        return Some(false);
    }
    for (_, id) in g.buffers.drain(..) {
        g.ctx.unregister_texture(id);
    }
    for _ in 0..2 {
        let t = g.ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("RemedyUI effect"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let id = g.ctx.register_texture(&t).ok()?;
        g.buffers.push((t, id));
    }
    g.pair = None;
    Some(true)
}

#[cfg(feature = "media-effects-gpu")]
fn draw_gpu(s: &mut State, input: &FrameInput, rect: Rect) -> Option<Item> {
    use crate::render_gpu::effects::GpuEffect;
    use crate::render_gpu::{FORMAT, GpuContext, LadderOptions, wgpu};
    let ctx = GpuContext::shared(&LadderOptions::default()).ok()?;
    if s.gpu.as_ref().is_none_or(|g| g.ctx.is_lost() || g.ctx.device_serial() != ctx.device_serial()) {
        if let Some(mut old) = s.gpu.take() {
            old.release();
        }
        s.gpu = Some(GpuSide {
            fx: GpuEffect::new(&ctx),
            ctx: ctx.clone(),
            buffers: Vec::new(),
            front: 0,
            frame: 0,
            present: None,
            pair: None,
        });
    }
    let g = s.gpu.as_mut()?;
    let (w, h) = GpuEffect::output_size(s.instance.effect(), input);
    // Fewer than two: an earlier registration failed part way, so both are made again.
    if g.buffers.len() < 2 || g.buffers.iter().any(|(t, _)| (t.width(), t.height()) != (w, h)) {
        g.release();
        for _ in 0..2 {
            let t = g.ctx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("RemedyUI effect"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let id = g.ctx.register_texture(&t).ok()?;
            g.buffers.push((t, id));
        }
    }
    let back = 1 - g.front;
    let (texture, id) = g.buffers.get(back)?;
    let (rendered, error) = g.ctx.catch_errors(|| g.fx.render(&g.ctx, &s.instance, input, texture));
    // A failed frame shows nothing new: the caller draws this one on the CPU.
    if rendered.is_err() || error.is_some() {
        return None;
    }
    g.front = back;
    g.frame += 1;
    s.stats.pixels = (w, h);
    let texture = crate::paint::ExternalTexture { id: *id, frame: g.frame, width: w, height: h };
    Some(Item::Texture { texture, rect, radii: CornerRadii::ZERO })
}
