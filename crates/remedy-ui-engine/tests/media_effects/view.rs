//! The effect element under the ambient policy, on both renderers.

use std::time::Duration;

use remedy_ui_core::Size;
use remedy_ui_engine::effects::{Effect, Instance, library};
use remedy_ui_engine::media_effects::{Backend, EffectView, effect_view};
use remedy_ui_engine::paint::Item;
use remedy_ui_engine::view::{AmbientMode, AmbientPolicy, Request, Ui};

fn ui() -> Ui {
    Ui::new(
        remedy_ui_core::style::Theme::dark_forest(),
        remedy_ui_core::style::StyleSheet::new(),
        remedy_ui_text::FontCollection::new(),
    )
}

thread_local! {
    static LAST: std::cell::RefCell<Option<remedy_ui_engine::compositor::LayerTree>> = const { std::cell::RefCell::new(None) };
    /// Timers asked for, with when they are due (virtual time).
    static TIMERS: std::cell::RefCell<Vec<(u64, Duration)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs `frames` frames 1/60 s apart, firing timers; returns the frames that drew anything.
fn run(ui: &Ui, from: &mut Duration, frames: u32) -> u32 {
    let mut drew = 0;
    for _ in 0..frames {
        *from += Duration::from_micros(16_667);
        ui.set_frame_time(*from);
        let now = *from;
        let due: Vec<u64> = TIMERS.with(|t| {
            let mut t = t.borrow_mut();
            let due = t.iter().filter(|(_, at)| *at <= now).map(|(id, _)| *id).collect();
            t.retain(|(_, at)| *at > now);
            due
        });
        for id in due {
            ui.fire_timer(id);
        }
        let f = ui.frame(Size::new(320.0, 200.0), 1.0);
        for r in ui.take_requests() {
            match r {
                Request::Timer { id, delay } => TIMERS.with(|t| t.borrow_mut().push((id, now + delay))),
                Request::CancelTimer(id) => TIMERS.with(|t| t.borrow_mut().retain(|(i, _)| *i != id)),
                _ => {}
            }
        }
        if let Some(l) = f.layers {
            drew += 1;
            LAST.with(|x| *x.borrow_mut() = Some(l));
        }
    }
    drew
}

fn items(_ui: &Ui) -> Vec<Item> {
    let mut out = Vec::new();
    LAST.with(|x| {
        if let Some(tree) = x.borrow().as_ref() {
            tree.for_each(|l| out.extend(l.content.items().iter().cloned()));
        }
    });
    out
}

/// Mounts library effect `name`. Its CPU budget is generous, so tests about frame rates hold
/// in unoptimized builds too (the ladder has its own test).
fn mount(ui: &Ui, name: &str) -> EffectView {
    let Some(e) = library(name) else { unreachable!("{name}") };
    let (el, view) = effect_view(ui, Instance::new(e));
    view.set_cpu_budget(Duration::from_secs(10));
    ui.root().child(el);
    view
}

#[test]
fn frames_follow_the_effects_rate_and_the_policy() {
    let ui = ui();
    // Starfield asks for 15 fps; the window allows 30.
    let view = mount(&ui, "starfield");
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 10);
    let before = view.stats().frames;
    run(&ui, &mut t, 60);
    let per_second = view.stats().frames - before;
    assert!((14..=16).contains(&per_second), "{per_second} frames in a second");
    assert_eq!(view.stats().backend, Backend::Cpu);

    // Off: one still frame, then nothing.
    ui.set_ambient_policy(AmbientPolicy::off());
    run(&ui, &mut t, 5);
    let stills = view.stats().stills;
    let frames = view.stats().frames;
    run(&ui, &mut t, 60);
    assert!(stills >= 1, "a still frame was drawn");
    assert_eq!(view.stats().frames, frames, "nothing more while still");

    // A parameter change draws the still frame again, once.
    assert!(view.set("twinkle", 0.2).is_ok());
    run(&ui, &mut t, 10);
    assert_eq!(view.stats().frames, frames + 1);
}

#[test]
fn reduced_motion_shows_the_still_frame() {
    let ui = ui();
    ui.set_reduced_motion(true);
    let view = mount(&ui, "fire");
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 90);
    assert_eq!(view.stats().frames, 1, "one still frame");
    assert_eq!(view.stats().stills, 1);
    assert!(items(&ui).iter().any(|i| matches!(i, Item::Image { .. })), "the picture is placed");
}

#[test]
fn light_mode_slows_down() {
    let ui = ui();
    let mut p = AmbientPolicy::default();
    p.mode = AmbientMode::Light;
    ui.set_ambient_policy(p);
    let view = mount(&ui, "embers");
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 10);
    let before = view.stats().frames;
    run(&ui, &mut t, 60);
    let n = view.stats().frames - before;
    assert!((14..=16).contains(&n), "{n} frames in a second in Light mode");
}

#[test]
fn a_slow_cpu_steps_down_to_a_still_frame() {
    let ui = ui();
    let view = mount(&ui, "volumetric_clouds");
    view.set_cpu_budget(Duration::from_micros(1));
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 120);
    assert_eq!(view.stats().level, 3, "{:?}", view.stats());
    let frames = view.stats().frames;
    run(&ui, &mut t, 60);
    assert!(view.stats().frames <= frames + 1, "held still");
    // A new size measures again from the top.
    view.set_cpu_budget(Duration::from_secs(10));
    t += Duration::from_micros(16_667);
    ui.set_frame_time(t);
    let _ = ui.frame(Size::new(400.0, 260.0), 1.0);
    assert_eq!(view.stats().level, 0, "{:?}", view.stats());
}

#[test]
fn hostile_parameter_values_are_clamped() {
    let ui = ui();
    let view = mount(&ui, "glow");
    assert!(view.set("radius", f32::INFINITY).is_ok());
    assert!(view.set("radius", -5.0).is_ok());
    assert!(view.set("intensity", 1.0e30).is_ok());
    assert!(view.set("nope", 1.0).is_err());
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 5);
    assert!(view.stats().frames >= 1);
}

#[test]
fn compiled_from_source_with_untrusted_limits() {
    let ui = ui();
    let src =
        "effect stripes(color c = #ff0080) { pass p { out = vec4(c.rgb, step(0.5, fract(px.x / 8.0))); } }";
    let made = remedy_ui_engine::media_effects::effect_from_source(
        &ui,
        src,
        &remedy_ui_engine::effects::Limits::untrusted(),
    );
    assert!(made.is_ok());
    let bad = remedy_ui_engine::media_effects::effect_from_source(
        &ui,
        "effect x { pass p { out = nope; } }",
        &remedy_ui_engine::effects::Limits::untrusted(),
    );
    assert!(bad.is_err_and(|e| e.to_string().contains("`nope` is not defined")));
    let _ = Effect::compile("effect y { pass p { out = 1.0; } }");
}

#[test]
fn the_gpu_path_places_a_texture() {
    let ui = ui();
    ui.set_gpu_rendering(true);
    let view = mount(&ui, "nebula");
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 5);
    let s = view.stats();
    // Every machine here has at least a software adapter; without one the CPU draws.
    if s.backend == Backend::Gpu {
        assert!(items(&ui).iter().any(|i| matches!(i, Item::Texture { .. })), "a texture is placed");
        assert!(s.frames >= 1);
    } else {
        assert_eq!(s.backend, Backend::Cpu);
    }
}

#[test]
fn a_slow_gpu_steps_down_resolution_but_keeps_moving() {
    let ui = ui();
    ui.set_gpu_rendering(true);
    let view = mount(&ui, "plasma");
    view.set_gpu_budget(Duration::from_nanos(1));
    let mut t = Duration::ZERO;
    let mut sizes = Vec::new();
    for _ in 0..40 {
        run(&ui, &mut t, 2);
        sizes.push(view.stats().pixels);
    }
    let s = view.stats();
    if s.backend != Backend::Gpu || s.gpu_time.is_none() {
        // No adapter, or one without timestamp queries (GL): nothing measured, nothing changes.
        eprintln!("not measured here: {s:?}");
        assert_eq!(s.level, 0);
        return;
    }
    eprintln!("measured: {s:?}");
    assert_eq!(s.level, 2, "over budget: a quarter of the resolution ({s:?})");
    let (first, last) = (sizes.first().copied().unwrap_or_default(), s.pixels);
    assert!(last.0 * 3 < first.0, "drawn smaller: {first:?} then {last:?}");
    let frames = s.frames;
    run(&ui, &mut t, 20);
    assert!(view.stats().frames > frames, "the GPU never holds an effect still");
    // A generous budget lets it climb back.
    view.set_gpu_budget(Duration::from_secs(10));
    run(&ui, &mut t, 400);
    assert!(view.stats().level < 2, "{:?}", view.stats());
}

#[test]
fn an_effect_that_does_not_move_draws_once() {
    let ui = ui();
    let view = mount(&ui, "paper");
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 60);
    assert_eq!(view.stats().frames, 1, "paper is drawn once: {:?}", view.stats());
    // A new parameter value draws it again, once.
    assert!(view.set("mottle", 0.9).is_ok());
    run(&ui, &mut t, 30);
    assert_eq!(view.stats().frames, 2, "{:?}", view.stats());
}

#[test]
fn the_app_sets_the_largest_side_of_a_frame() {
    let ui = ui();
    ui.set_reduced_motion(true);
    let view = mount(&ui, "fire");
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 2);
    let (w, h) = view.stats().pixels;
    assert!(w > 64 && h > 64, "fire draws at half resolution: {w} × {h}");
    view.set_max_side(64);
    run(&ui, &mut t, 2);
    let (w, h) = view.stats().pixels;
    assert!(w <= 64 && h <= 64 && w > 0, "{w} × {h}");
}

/// A still frame is drawn once and kept: what it cost is no frame rate, so it does not move
/// the quality ladder (which would draw it again, smaller).
#[test]
fn a_still_frame_keeps_its_resolution_whatever_it_cost() {
    let ui = ui();
    ui.set_reduced_motion(true);
    let view = mount(&ui, "fire");
    view.set_cpu_budget(Duration::from_nanos(1));
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 5);
    assert_eq!((view.stats().level, view.stats().frames), (0, 1), "{:?}", view.stats());
}

#[test]
fn a_backdrop_fills_its_parent_and_follows_its_quality() {
    use remedy_ui_engine::media_effects::{BackdropQuality, backdrop};
    let ui = ui();
    let Some(e) = library("aurora") else { unreachable!("aurora") };
    let (el, b) = backdrop(&ui, Instance::new(e), BackdropQuality::High);
    b.view().set_cpu_budget(Duration::from_secs(10));
    ui.root().child(el.clone());
    // It leaves the window's ambient policy alone: the rest of the app keeps its own rate.
    assert_eq!(ui.ambient_policy().unfocused_fps, AmbientPolicy::default().unfocused_fps);
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 10);
    let r = el.bounds().unwrap_or_default();
    assert_eq!((r.width(), r.height()), (320.0, 200.0), "fills the window");
    // High: the effect's own rate (aurora, 20).
    let before = b.view().stats().frames;
    run(&ui, &mut t, 60);
    let n = b.view().stats().frames - before;
    assert!((19..=21).contains(&n), "{n} frames a second at High");
    let high = b.view().stats().pixels;
    // Low: at most 12 a second, at 60 % resolution.
    b.set_quality(BackdropQuality::Low);
    run(&ui, &mut t, 10);
    let before = b.view().stats().frames;
    run(&ui, &mut t, 60);
    let n = b.view().stats().frames - before;
    assert!((11..=13).contains(&n), "{n} frames a second at Low");
    let low = b.view().stats().pixels;
    assert!(low.0 < high.0 && low.1 < high.1, "{low:?} < {high:?}");
    // Off: one still frame, then nothing.
    b.set_quality(BackdropQuality::Off);
    run(&ui, &mut t, 10);
    let frames = b.view().stats().frames;
    run(&ui, &mut t, 60);
    assert_eq!(b.view().stats().frames, frames, "still");
    assert!(b.view().stats().stills >= 1);
    // Auto on the CPU renderer: the still frame too.
    b.set_quality(BackdropQuality::Auto);
    run(&ui, &mut t, 10);
    let frames = b.view().stats().frames;
    run(&ui, &mut t, 60);
    assert_eq!(b.view().stats().frames, frames, "Auto holds still on the CPU renderer");
    assert_eq!(BackdropQuality::parse(" low "), Some(BackdropQuality::Low));
}

#[test]
fn a_paused_effect_holds_its_frame() {
    let ui = ui();
    let view = mount(&ui, "aurora");
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 30);
    let stills = view.stats().stills;
    // Power saving with a policy that stills motion then: paused, not chosen still.
    let mut p = AmbientPolicy::default();
    p.power_saving_fps = Some(0);
    ui.set_ambient_policy(p);
    ui.set_power_saving(true);
    run(&ui, &mut t, 60);
    assert_eq!(view.stats().stills, stills, "held the moving frame, drew no still one");
    assert!(items(&ui).iter().any(|i| matches!(i, Item::Image { .. })), "still placed");
}

#[test]
fn a_backdrop_slows_down_while_nobody_is_there_and_draws_its_low_variant_at_low() {
    use remedy_ui_engine::media_effects::{BackdropQuality, backdrop};
    let ui = ui();
    let Some(e) = library("fire") else { unreachable!("fire") };
    let (el, b) = backdrop(&ui, Instance::new(e.clone()), BackdropQuality::High);
    b.view().set_cpu_budget(Duration::from_secs(10));
    ui.root().child(el);
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 10);
    let before = b.view().stats().frames;
    run(&ui, &mut t, 60);
    let busy = b.view().stats().frames - before;
    assert!(busy >= 25, "{busy} frames a second while in use");
    // Two minutes with no pointer or key input: at most 10 a second.
    t += Duration::from_secs(120);
    run(&ui, &mut t, 10);
    let before = b.view().stats().frames;
    run(&ui, &mut t, 60);
    let idle = b.view().stats().frames - before;
    assert!((1..=11).contains(&idle), "{idle} frames a second while idle");
    // Low draws the Low variant (fewer noise octaves); High the effect as written.
    b.set_quality(BackdropQuality::Low);
    run(&ui, &mut t, 10);
    assert!(!std::sync::Arc::ptr_eq(&b.view().effect(), &e), "Low draws the variant");
    b.set_quality(BackdropQuality::High);
    run(&ui, &mut t, 10);
    assert!(std::sync::Arc::ptr_eq(&b.view().effect(), &e), "High draws the effect as written");
}

#[test]
fn a_backdrop_holds_its_frame_in_the_background_while_other_ambient_motion_goes_on() {
    use remedy_ui_engine::media_effects::{BackdropQuality, backdrop};
    let ui = ui();
    let Some(e) = library("aurora") else { unreachable!("aurora") };
    let (el, b) = backdrop(&ui, Instance::new(e.clone()), BackdropQuality::High);
    b.view().set_cpu_budget(Duration::from_secs(10));
    // An ordinary effect beside it, on the same window.
    let (other, other_view) = effect_view(&ui, Instance::new(e));
    other_view.set_cpu_budget(Duration::from_secs(10));
    ui.root().child(el);
    ui.root().child(other);
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 30);
    ui.set_window_focused(false);
    run(&ui, &mut t, 10);
    let (b0, o0, stills) = (b.view().stats().frames, other_view.stats().frames, b.view().stats().stills);
    run(&ui, &mut t, 60);
    assert_eq!(b.view().stats().frames, b0, "the backdrop is held in the background");
    assert_eq!(b.view().stats().stills, stills, "and holds its moving frame, not the still one");
    let others = other_view.stats().frames - o0;
    assert!((5..=11).contains(&others), "the other effect runs at the policy's {others} a second");
    ui.set_window_focused(true);
    run(&ui, &mut t, 60);
    assert!(b.view().stats().frames > b0 + 10, "and goes on when the window has focus again");
}

#[test]
fn an_apps_own_backdrop_effect_gets_a_low_variant_and_a_bad_one_is_an_error() {
    use remedy_ui_engine::effects::Limits;
    use remedy_ui_engine::media_effects::{BackdropQuality, backdrop_from_source};
    let ui = ui();
    let src = "effect mine { fps 20; scale 0.4; pass p { out = vec4(vec3(fbm(uv * 4.0, 5)), 1.0); } }";
    let Ok((el, b)) = backdrop_from_source(&ui, src, &Limits::untrusted(), BackdropQuality::High) else {
        unreachable!("compiles")
    };
    b.view().set_cpu_budget(Duration::from_secs(10));
    ui.root().child(el);
    let full = b.view().effect();
    let mut t = Duration::ZERO;
    run(&ui, &mut t, 10);
    assert!(std::sync::Arc::ptr_eq(&b.view().effect(), &full), "High draws it as written");
    b.set_quality(BackdropQuality::Low);
    run(&ui, &mut t, 10);
    assert!(!std::sync::Arc::ptr_eq(&b.view().effect(), &full), "Low draws the made variant");
    // Errors name where; nothing panics, whatever the file holds.
    for bad in
        ["", "effect", "effect x { pass p { out = nope(1.0); } }", "\u{0}\u{1}garbage", &"x".repeat(200_000)]
    {
        let r = backdrop_from_source(&ui, bad, &Limits::untrusted(), BackdropQuality::Auto);
        assert!(r.is_err(), "{:?}", bad.chars().take(20).collect::<String>());
    }
    if let Err(e) = backdrop_from_source(
        &ui,
        "effect x {\n pass p { out = nope(1.0); } }",
        &Limits::untrusted(),
        BackdropQuality::Auto,
    ) {
        assert!(e.to_string().contains("nope") || e.to_string().contains("line"), "{e}");
    }
}
