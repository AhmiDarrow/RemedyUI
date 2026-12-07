//! Prototype measurement (not a budget test yet): a Prism effect as an animated background
//! behind a whole app UI (a FreeSpeak-like layout: sidebar list, header, message cards, an
//! input bar), on the CPU and GPU renderers, against the same UI on a static background.
//!
//! `cargo test --release -p remedy-ui --features effects --test prism_backdrop -- --ignored --nocapture --test-threads 1`

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "a measurement harness over effects and targets it just built"
)]

use std::time::{Duration, Instant};

use remedy_ui::core::{Color, Insets, Rect, Size};
use remedy_ui::effects::{Instance, effect_view, library};
use remedy_ui::input::ScrollPhysics;
use remedy_ui::layout::{Length, Position};
use remedy_ui::paint::Brush;
use remedy_ui::style::Style;
use remedy_ui::view::{El, Request, Ui};
use remedy_ui::widgets as w;
use remedy_ui_engine::compositor::{Compositor, FramePlan};
use remedy_ui_engine::media_effects::{BackdropQuality, backdrop};
use remedy_ui_engine::render_cpu::CpuCompositor;

fn fill(el: El) -> El {
    el.layout(|l| {
        l.position = Position::Absolute;
        l.inset = Insets::ZERO;
        l.width = Length::Percent(1.0);
        l.height = Length::Percent(1.0);
    })
}

fn panel() -> Style {
    Style::new().background(Color::rgba8(16, 24, 20, 200)).radius(10.0)
}

/// The app UI: a sidebar of 30 channels, a header, 14 message cards, an input bar.
fn app_ui(ui: &Ui) -> El {
    let mut side =
        w::column(ui).gap(4.0).padding(12.0).style(panel()).layout(|l| l.width = Length::Px(240.0));
    side = side.child(w::heading(ui, 3, "Channels"));
    for i in 0..30 {
        side = side.child(w::text(ui, format!("# channel-{i}  ·  {} online", (i * 7) % 23)));
    }
    let mut feed = w::column(ui).gap(8.0).grow(1.0);
    for i in 0..14 {
        feed = feed.child(
            w::card(ui)
                .padding(12.0)
                .style(panel())
                .child(w::heading(ui, 4, format!("user{i} — 12:{:02} PM", i * 3)))
                .child(w::text(ui, "Voice and screen share are end-to-end encrypted; the hub runs on your own PC, no account, no telemetry.")),
        );
    }
    let main = w::column(ui)
        .gap(8.0)
        .grow(1.0)
        .child(
            w::row(ui).padding(12.0).style(panel()).child(w::heading(ui, 2, "# general")).child(w::button(
                ui,
                "Call",
                || {},
            )),
        )
        .child(w::scroll(ui).grow(1.0).child(feed))
        .child(
            w::row(ui).padding(12.0).style(panel()).child(w::text(ui, "Message #general")).child(w::button(
                ui,
                "Send",
                || {},
            )),
        );
    fill(w::row(ui).gap(12.0).padding(12.0).child(side).child(main))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Back {
    Static,
    /// A window-sized painter that changes colour at 30 fps: the floor any full-window
    /// animated background pays today (raster + composite), with no shader work.
    Pulse,
    Effect(&'static str),
    /// The effect as a window backdrop at a fixed quality.
    Backdrop(&'static str, BackdropQuality),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    /// The effect is a sibling under the UI (absolute fill).
    Sibling,
    /// The effect element holds the UI as children (like the markup `effect` element).
    Parent,
}

struct Result {
    frames: Vec<Duration>, // ui+plan+render (+gpu wait) per repaint frame
    ui: Vec<Duration>,
    render: Vec<Duration>,
    cpu_per_sec: f64, // process CPU seconds per virtual second (all threads)
    wall_per_sec: f64,
    fps: f64,
    rastered: u64,
    composited: u64,
    repainted: usize,
    level: u8,
    pixels: (u32, u32),
    gpu_time: Option<Duration>,
    backend: String,
}

fn cpu_time() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let rest = stat.get(stat.rfind(')').map_or(0, |i| i + 2)..).unwrap_or("");
    let f: Vec<&str> = rest.split_whitespace().collect();
    let t = f.get(11).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0)
        + f.get(12).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    Duration::from_millis(t * 10)
}

fn pct(v: &mut [Duration], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort();
    let i = ((v.len() - 1) as f64 * q).round() as usize;
    v[i].as_secs_f64() * 1e3
}

fn run(
    size: (f32, f32),
    back: Back,
    shape: Shape,
    gpu: bool,
    full_quality: bool,
    mut render: impl FnMut(&FramePlan) -> u64,
) -> Result {
    let ui = Ui::new(
        remedy_ui::style::Theme::dark_forest(),
        remedy_ui::style::StyleSheet::new(),
        remedy_ui::bundled_fonts(),
    );
    ui.set_gpu_rendering(gpu);
    let root = fill(ui.el("app")).style(Style::new().background(Color::rgb8(10, 16, 13)));
    let mut view = None;
    let root = match back {
        Back::Static => root.child(app_ui(&ui)),
        Back::Pulse => root
            .child(fill(ui.el("pulse")).paint(|cx| {
                let t = cx.ambient_at(30).map_or(0.0, |a| a.t.as_secs_f32());
                let g = (40.0 + 30.0 * (t * 2.0).sin()) as u8;
                cx.list.fill_rect(
                    Rect::new(0.0, 0.0, cx.size.width, cx.size.height),
                    Brush::Solid(Color::rgb8(10, g, 30)),
                );
            }))
            .child(app_ui(&ui)),
        Back::Backdrop(name, q) => {
            let (el, b) = backdrop(&ui, Instance::new(library(name).expect("effect")), q);
            view = Some(b.view().clone());
            root.child(el).child(app_ui(&ui))
        }
        Back::Effect(name) => {
            let (el, v) = effect_view(&ui, Instance::new(library(name).expect("effect")));
            if full_quality {
                v.set_cpu_budget(Duration::from_secs(10));
                v.set_gpu_budget(Duration::from_secs(10));
            }
            view = Some(v);
            match shape {
                Shape::Sibling => root.child(fill(el)).child(app_ui(&ui)),
                Shape::Parent => root.child(fill(el).child(app_ui(&ui))),
            }
        }
    };
    ui.root().child(root);
    let (w, h) = size;
    let sz = Size::new(w, h);
    let mut comp = Compositor::new(w as u32, h as u32, 1.0, ScrollPhysics::CLAMPED);
    let step = Duration::from_secs(1) / 60; // a 60 Hz display; frames come only when asked
    let mut t = Duration::ZERO;
    let mut r = Result {
        frames: vec![],
        ui: vec![],
        render: vec![],
        cpu_per_sec: 0.0,
        wall_per_sec: 0.0,
        fps: 0.0,
        rastered: 0,
        composited: 0,
        repainted: 0,
        level: 0,
        pixels: (0, 0),
        gpu_time: None,
        backend: String::new(),
    };
    let warm = 90; // 1.5 s: first frames draw everything, the ladder settles
    let measured = 180; // 3 s
    let mut cpu0 = Duration::ZERO;
    let mut wall = Duration::ZERO;
    let mut presents = 0u64;
    let mut timers: Vec<(Duration, u64)> = Vec::new();
    for k in 0..(warm + measured) {
        if k == warm {
            cpu0 = cpu_time();
        }
        t += step;
        ui.set_frame_time(t);
        // Timers fire when due, as the runner would.
        for q in ui.take_requests() {
            if let Request::Timer { id, delay } = q {
                timers.push((t - step + delay, id));
            }
        }
        let (now, later): (Vec<_>, Vec<_>) =
            timers.drain(..).partition(|(at, _)| *at <= t + Duration::from_micros(500));
        timers = later;
        for (_, id) in now {
            ui.fire_timer(id);
        }
        // Repaint requests show up as dirt; ask the frame whether there is anything to do.
        let t0 = Instant::now();
        let f = ui.frame(sz, 1.0);
        let t1 = Instant::now();
        let changed = f.layers.is_some() || !ui.last_frame_stats().repainted.is_empty();
        if let Some(l) = f.layers {
            comp.commit(l);
        }
        let plan = comp.frame(t);
        let has_work = changed || !plan.raster.is_empty();
        let composited = if has_work { render(&plan) } else { 0 };
        let t2 = Instant::now();
        if k >= warm {
            wall += t2 - t0;
            if has_work {
                presents += 1;
                r.frames.push(t2 - t0);
                r.ui.push(t1 - t0);
                r.render.push(t2 - t1);
                r.rastered += plan.raster.iter().map(|x| x.pixels()).sum::<u64>();
                r.composited += composited;
                r.repainted = r.repainted.max(ui.last_frame_stats().repainted.len());
            }
        }
    }
    let secs = measured as f64 / 60.0;
    r.cpu_per_sec = (cpu_time() - cpu0).as_secs_f64() / secs;
    r.wall_per_sec = wall.as_secs_f64() / secs;
    r.fps = presents as f64 / secs;
    let n = presents.max(1);
    r.rastered /= n;
    r.composited /= n;
    if let Some(v) = view {
        let s = v.stats();
        r.level = s.level;
        r.pixels = s.pixels;
        r.gpu_time = s.gpu_time;
        r.backend = format!("{:?}", s.backend);
    }
    r
}

fn report(name: &str, r: &mut Result) {
    let (p50, p95) = (pct(&mut r.frames, 0.5), pct(&mut r.frames, 0.95));
    let (u50, r50) = (pct(&mut r.ui, 0.5), pct(&mut r.render, 0.5));
    println!(
        "{name:<46} {:>5.1} fps  frame p50 {p50:>7.2} p95 {p95:>7.2} ms (ui {u50:>5.2}, render {r50:>7.2})  CPU {:>6.1} % core (wall {:>5.1} %)  raster {:>8} px  comp {:>8} px  repaint {:>3}  fx {} lvl {} {}x{} gpu {:?}",
        r.fps,
        r.cpu_per_sec * 100.0,
        r.wall_per_sec * 100.0,
        r.rastered,
        r.composited,
        r.repainted,
        r.backend,
        r.level,
        r.pixels.0,
        r.pixels.1,
        r.gpu_time.map(|d| (d.as_secs_f64() * 1e3 * 100.0).round() / 100.0),
    );
}

const SIZES: [(f32, f32); 2] = [(1280.0, 800.0), (1920.0, 1080.0)];

fn cases() -> Vec<(Shape, bool)> {
    let spec =
        std::env::var("PRISM_CASES").unwrap_or_else(|_| "sibling-ladder,sibling-full,parent-full".into());
    spec.split(',')
        .filter_map(|c| match c {
            "sibling-ladder" => Some((Shape::Sibling, false)),
            "sibling-full" => Some((Shape::Sibling, true)),
            "parent-full" => Some((Shape::Parent, true)),
            _ => None,
        })
        .collect()
}

fn backdrop_qualities() -> Vec<BackdropQuality> {
    std::env::var("PRISM_BACKDROP")
        .unwrap_or_else(|_| "High,Low".into())
        .split(',')
        .filter_map(BackdropQuality::parse)
        .collect()
}

fn effects() -> Vec<&'static str> {
    std::env::var("PRISM_EFFECTS")
        .map(|s| s.split(',').map(|x| &*Box::leak(x.to_string().into_boxed_str())).collect())
        .unwrap_or_else(|_| vec!["aurora", "fire"])
}

#[test]
#[ignore = "measurement harness that asserts nothing; run it in release with --ignored"]
fn cpu_renderer() {
    for size in SIZES {
        let (w, h) = (size.0 as u32, size.1 as u32);
        println!("== CPU renderer, {w}x{h}");
        let mut cpu = CpuCompositor::new();
        let mut s = run(size, Back::Static, Shape::Sibling, false, false, |p| {
            let _ = cpu.present_frame(p, w, h, Color::BLACK);
            cpu.last_composited()
        });
        report("static background", &mut s);
        let mut cpu = CpuCompositor::new();
        let mut p = run(size, Back::Pulse, Shape::Sibling, false, false, |p| {
            let _ = cpu.present_frame(p, w, h, Color::BLACK);
            cpu.last_composited()
        });
        report("pulse (full-window repaint, no shader)", &mut p);
        for fx in effects() {
            for (shape, fq) in cases() {
                let mut cpu = CpuCompositor::new();
                let mut r = run(size, Back::Effect(fx), shape, false, fq, |p| {
                    let _ = cpu.present_frame(p, w, h, Color::BLACK);
                    cpu.last_composited()
                });
                report(&format!("{fx} {shape:?}{}", if fq { " full-quality" } else { " ladder" }), &mut r);
            }
            for q in backdrop_qualities() {
                let mut cpu = CpuCompositor::new();
                let mut r = run(size, Back::Backdrop(fx, q), Shape::Sibling, false, false, |p| {
                    let _ = cpu.present_frame(p, w, h, Color::BLACK);
                    cpu.last_composited()
                });
                report(&format!("{fx} backdrop {}", q.label()), &mut r);
            }
        }
    }
}

#[test]
#[ignore = "measurement harness that asserts nothing; run it in release with --ignored"]
fn gpu_renderer() {
    use remedy_ui_engine::render_gpu::{GpuCompositor, GpuContext, GpuRenderer, LadderOptions, wgpu};
    let Ok(ctx) = GpuContext::shared(&LadderOptions::default()) else {
        println!("no GPU adapter");
        return;
    };
    println!("GPU adapter: {}", ctx.describe());
    for size in SIZES {
        let (w, h) = (size.0 as u32, size.1 as u32);
        println!("== GPU renderer, {w}x{h}");
        let mk = || {
            let gpu = GpuCompositor::new(GpuRenderer::new(ctx.clone(), None), LadderOptions::default());
            let target = gpu.renderer().create_target(w, h).expect("target");
            (gpu, target)
        };
        let device = ctx.device.clone();
        let (mut gpu, _target) = mk();
        let mut s = run(size, Back::Static, Shape::Sibling, true, false, |p| {
            let _ = gpu.present_to_kept(p, w, h, Color::BLACK);
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            gpu.last_composited()
        });
        report("static background", &mut s);
        let (mut gpu, _t) = mk();
        let mut p = run(size, Back::Pulse, Shape::Sibling, true, false, |p| {
            let _ = gpu.present_to_kept(p, w, h, Color::BLACK);
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            gpu.last_composited()
        });
        report("pulse (full-window repaint, no shader)", &mut p);
        for fx in effects() {
            for (shape, fq) in cases() {
                let (mut gpu, _target) = mk();
                let mut r = run(size, Back::Effect(fx), shape, true, fq, |p| {
                    let _ = gpu.present_to_kept(p, w, h, Color::BLACK);
                    let _ = device.poll(wgpu::PollType::wait_indefinitely());
                    gpu.last_composited()
                });
                report(&format!("{fx} {shape:?}{}", if fq { " full-quality" } else { " ladder" }), &mut r);
            }
            for q in backdrop_qualities() {
                let (mut gpu, _target) = mk();
                let mut r = run(size, Back::Backdrop(fx, q), Shape::Sibling, true, false, |p| {
                    let _ = gpu.present_to_kept(p, w, h, Color::BLACK);
                    let _ = device.poll(wgpu::PollType::wait_indefinitely());
                    gpu.last_composited()
                });
                report(&format!("{fx} backdrop {}", q.label()), &mut r);
            }
        }
    }
}

#[test]
#[ignore = "measurement harness that asserts nothing; run it in release with --ignored"]
fn effect_costs() {
    use remedy_ui::effects::ir::StageKind;
    for name in [
        "aurora",
        "fire",
        "mesh_gradient",
        "nebula",
        "volumetric_clouds",
        "clouds",
        "plasma",
        "starfield",
        "galaxy",
    ] {
        let e = library(name).expect("effect");
        let stages: Vec<String> = e
            .stages
            .iter()
            .map(|s| match &s.kind {
                StageKind::Shade(p) => {
                    format!("{}:shade {} instr cost {} @{}", s.name, p.code.len(), p.cost(), s.scale)
                }
                StageKind::Blur { .. } => format!("{}:blur @{}", s.name, s.scale),
                StageKind::Particles { .. } => format!("{}:particles @{}", s.name, s.scale),
            })
            .collect();
        println!(
            "{name:<18} fps {:>2} scale {:.2} blend {:?} cost/px {:>6}  {}",
            e.fps,
            e.scale,
            e.blend,
            e.cost,
            stages.join(" | ")
        );
    }
}

/// `PRISM_SHOTS=<dir>`: a frame of each backdrop at High on the GPU renderer (present pass:
/// cubic stretch, blended frames, dither) and of the same effect placed plainly (bilinear
/// stretch, no dither), as raw PPM pictures, for looking at banding and softness.
#[test]
#[ignore = "measurement harness that asserts nothing; run it in release with --ignored"]
fn gpu_shots() {
    use remedy_ui_engine::render_gpu::{GpuCompositor, GpuContext, GpuRenderer, LadderOptions};
    let Some(dir) = std::env::var_os("PRISM_SHOTS").map(std::path::PathBuf::from) else { return };
    let Ok(ctx) = GpuContext::shared(&LadderOptions::default()) else { return };
    let _ = std::fs::create_dir_all(&dir);
    let (w, h) = (1280u32, 800u32);
    // PRISM_FX=a,b picks the effects; PRISM_ONLY_BACKDROP skips the plain copy; PRISM_BARE
    // leaves the app's UI out, to see the effect alone.
    let fxs: Vec<String> =
        std::env::var("PRISM_FX").map(|v| v.split(',').map(str::to_owned).collect()).unwrap_or_else(|_| {
            ["aurora", "fire", "nebula", "mesh_gradient", "clouds"].map(str::to_owned).to_vec()
        });
    let bare = std::env::var_os("PRISM_BARE").is_some();
    let plains: &[bool] =
        if std::env::var_os("PRISM_ONLY_BACKDROP").is_some() { &[false] } else { &[false, true] };
    for fx in fxs.iter().map(String::as_str) {
        for &plain in plains {
            let ui = Ui::new(
                remedy_ui::style::Theme::dark_forest(),
                remedy_ui::style::StyleSheet::new(),
                remedy_ui::bundled_fonts(),
            );
            ui.set_gpu_rendering(true);
            let root = fill(ui.el("app")).style(Style::new().background(Color::rgb8(10, 16, 13)));
            let Some(e) = library(fx) else { continue };
            let root = if plain {
                let (el, v) = effect_view(&ui, Instance::new(e));
                v.set_gpu_budget(Duration::from_secs(10));
                if bare { root.child(fill(el)) } else { root.child(fill(el)).child(app_ui(&ui)) }
            } else {
                let (el, b) = backdrop(&ui, Instance::new(e), BackdropQuality::High);
                b.view().set_gpu_budget(Duration::from_secs(10));
                if bare { root.child(el) } else { root.child(el).child(app_ui(&ui)) }
            };
            ui.root().child(root);
            let mut comp = Compositor::new(w, h, 1.0, ScrollPhysics::CLAMPED);
            let mut gpu = GpuCompositor::new(GpuRenderer::new(ctx.clone(), None), LadderOptions::default());
            let step = Duration::from_secs(1) / 60;
            let mut t = Duration::from_secs(3);
            let mut timers: Vec<(Duration, u64)> = Vec::new();
            let mut last = None;
            for _ in 0..50 {
                t += step;
                ui.set_frame_time(t);
                for q in ui.take_requests() {
                    if let Request::Timer { id, delay } = q {
                        timers.push((t - step + delay, id));
                    }
                }
                let (now, later): (Vec<_>, Vec<_>) =
                    timers.drain(..).partition(|(at, _)| *at <= t + Duration::from_micros(500));
                timers = later;
                for (_, id) in now {
                    ui.fire_timer(id);
                }
                let f = ui.frame(Size::new(w as f32, h as f32), 1.0);
                if let Some(l) = f.layers {
                    comp.commit(l);
                }
                let plan = comp.frame(t);
                last = gpu.present_to_frame(&plan, w, h, Color::BLACK).ok().or(last);
            }
            let Some(frame) = last else { continue };
            let mut ppm = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
            for [r, g, b, _] in frame.pixels.as_chunks::<4>().0 {
                ppm.extend_from_slice(&[*r, *g, *b]);
            }
            let name = format!("{fx}-{}.ppm", if plain { "plain" } else { "backdrop-high" });
            let _ = std::fs::write(dir.join(name), ppm);
        }
    }
}
