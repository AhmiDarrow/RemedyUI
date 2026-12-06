//! Reference scenes, timed in a release build: start-up, first frame, an idle frame,
//! scrolling a long list, and 3D (a card flip, a spinning preserve-3d cube, 100 turning
//! cards). Each runs a whole app on the in-memory host and the CPU renderer, so a number is
//! everything a frame costs: reactive updates, layout, paint, compositing and drawing pixels.
//!
//! `cargo xtask bench` runs it and compares against the saved baseline for this machine kind
//! (docs/benchmarks); run it directly with `cargo bench -p remedy-ui --bench scenes -- --json
//! <file>`.

use std::time::{Duration, Instant};

use remedy_ui::layout::Length;
use remedy_ui::paint::{Perspective, Transform3d};
use remedy_ui::reactive::Signal;
use remedy_ui::style::Style;
use remedy_ui::testing::TestApp;
use remedy_ui::view::{El, Ui};
use remedy_ui::widgets as w;
use remedy_ui::{App, AppConfig, WindowSpec};

/// The window the scenes draw in, logical pixels.
const W: f32 = 1280.0;
const H: f32 = 800.0;

struct Result {
    name: &'static str,
    /// What one sample is.
    unit: &'static str,
    samples: Vec<Duration>,
}

impl Result {
    fn sorted(&self) -> Vec<Duration> {
        let mut s = self.samples.clone();
        s.sort();
        s
    }
    fn at(&self, q: f64) -> Duration {
        let s = self.sorted();
        let i = ((s.len().saturating_sub(1)) as f64 * q).round() as usize;
        s.get(i).copied().unwrap_or_default()
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn app(build: impl FnOnce(&Ui) + 'static) -> TestApp {
    TestApp::new(AppConfig::new("Bench"), move |app: &App| {
        app.open(WindowSpec::new("Bench").size(W, H), move |ui, _| build(ui));
    })
}

/// A settings page: headings, fields, switches, checks, sliders and buttons in cards.
fn settings(ui: &Ui) {
    let mut page = w::column(ui).gap(12.0);
    for s in 0..6 {
        let mut card = w::card(ui).padding(16.0).child(w::heading(ui, 2, format!("Section {s}")));
        for i in 0..6 {
            let row = w::row(ui)
                .gap(8.0)
                .child(w::text_input(ui, format!("Field {s}.{i}")).el())
                .child(w::switch(ui, format!("Switch {s}.{i}"), Signal::new(i % 2 == 0)))
                .child(w::check(ui, format!("Check {s}.{i}"), Signal::new(i % 3 == 0)))
                .child(w::slider(ui, format!("Level {s}.{i}"), Signal::new(0.5), 0.0, 1.0, 0.1))
                .child(w::button(ui, format!("Apply {s}.{i}"), || {}));
            card = card.child(row);
        }
        page = page.child(card);
    }
    ui.root().child(w::scroll(ui).child(page));
}

fn sized(el: El, w: f32, h: f32) -> El {
    el.layout(|l| {
        l.width = Length::Px(w);
        l.height = Length::Px(h);
    })
}

fn card(ui: &Ui, w: f32, h: f32) -> El {
    sized(ui.el("card"), w, h)
        .padding(16.0)
        .style(Style::new().background(remedy_ui::core::Color::rgb8(200, 60, 60)).radius(12.0))
        .child(w::heading(ui, 3, "Card"))
        .child(w::text(ui, "Painted once, turned by the compositor."))
}

fn time_frames(app: &mut TestApp, n: usize, mut step: impl FnMut(&mut TestApp, usize)) -> Vec<Duration> {
    (0..n)
        .map(|i| {
            step(app, i);
            let t = Instant::now();
            app.frames(1);
            t.elapsed()
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--cold-start") {
        // One process: start an app and draw its first frame, then exit (timed by the parent).
        let _app = app(settings);
        return;
    }
    if args.iter().any(|a| a == "--first-frames") {
        // For profiling: first frames in one process.
        for _ in 0..5 {
            drop(app(settings));
        }
        return;
    }
    let json = args.iter().position(|a| a == "--json").and_then(|i| args.get(i + 1)).cloned();
    let mut results = Vec::new();

    // Start-up: a fresh process to the settings page's first frame, timed from outside.
    if let Ok(exe) = std::env::current_exe() {
        let samples = (0..7)
            .filter_map(|_| {
                let t = Instant::now();
                let ok = std::process::Command::new(&exe).arg("--cold-start").status().ok()?.success();
                ok.then(|| t.elapsed())
            })
            .collect();
        results.push(Result { name: "startup_process_to_first_frame", unit: "process", samples });
    }

    // First frame in a warm process: build the settings page and draw it.
    let mut samples = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        let a = app(settings);
        samples.push(t.elapsed());
        drop(a);
    }
    results.push(Result { name: "first_frame_settings", unit: "app", samples });

    // An idle frame: nothing changed.
    let mut a = app(settings);
    a.frames(3);
    let samples = time_frames(&mut a, 200, |_, _| {});
    results.push(Result { name: "idle_frame", unit: "frame", samples });
    drop(a);

    // Scrolling a 100,000-row list with the wheel, a frame per notch.
    let mut a = app(|ui| {
        let rows = Signal::new((0..100_000u32).collect::<Vec<_>>());
        let u = ui.clone();
        let list = w::virtual_list(ui, "Rows", rows, 28.0, move |_, i| {
            w::row(&u)
                .gap(8.0)
                .child(w::text(&u, format!("Row {i}")))
                .child(w::text(&u, "a second column"))
                .height(28.0)
        });
        ui.root().child(list.height(H));
    });
    a.frames(3);
    let win = a.host().window_ids().first().copied();
    let samples = time_frames(&mut a, 240, |a, i| {
        if let Some(win) = win {
            let dy = if (i / 120) % 2 == 0 { -60.0 } else { 60.0 };
            a.host().wheel(
                win,
                remedy_ui::core::Point::new(400.0, 400.0),
                remedy_ui::core::Vec2::new(0.0, dy),
            );
        }
    });
    results.push(Result { name: "scroll_virtual_list_100k", unit: "frame", samples });
    drop(a);

    // 3D: a card flipping, a frame per 3°.
    let flip = Signal::new(None::<El>);
    let f = flip;
    let mut a = app(move |ui| {
        let c = card(ui, 320.0, 200.0);
        ui.root().child(w::column(ui).child(sized(ui.el("gap"), 1.0, 200.0)).child(c.clone()));
        f.set(Some(c));
    });
    a.frames(2);
    let c = flip.get_untracked().ok().flatten();
    let samples = time_frames(&mut a, 120, |_, i| {
        if let Some(c) = &c {
            c.set_transform_3d(
                Transform3d::new().rotate_y(3.0 * i as f32).perspective(Perspective::Distance(800.0)),
            );
        }
    });
    results.push(Result { name: "flip_card_3d", unit: "frame", samples });
    drop(a);

    // 3D: a preserve-3d cube of six faces spinning.
    let cube = Signal::new(None::<El>);
    let k = cube;
    let mut a = app(move |ui| {
        let face = |f: fn(Transform3d) -> Transform3d| {
            let el = card(ui, 200.0, 200.0).layout(|l| l.position = remedy_ui::layout::Position::Absolute);
            el.set_transform_3d(f(Transform3d::new()));
            el
        };
        let c = sized(ui.el("cube"), 200.0, 200.0)
            .preserve_3d(true)
            .child(face(|t| t.depth(100.0)))
            .child(face(|t| t.rotate_y(90.0).translate(100.0, 0.0)))
            .child(face(|t| t.rotate_x(90.0).translate(0.0, -100.0)))
            .child(face(|t| t.rotate_y(-90.0).translate(-100.0, 0.0)))
            .child(face(|t| t.rotate_x(-90.0).translate(0.0, 100.0)))
            .child(face(|t| t.rotate_y(180.0).depth(-100.0)));
        c.set_transform_3d(Transform3d::new().rotate_x(-25.0));
        ui.root().child(w::column(ui).child(sized(ui.el("gap"), 1.0, 250.0)).child(c.clone()));
        k.set(Some(c));
    });
    a.frames(2);
    let c = cube.get_untracked().ok().flatten();
    let samples = time_frames(&mut a, 120, |_, i| {
        if let Some(c) = &c {
            c.set_transform_3d(
                Transform3d::new()
                    .rotate_x(-25.0)
                    .rotate_y(3.0 * i as f32)
                    .perspective(Perspective::Distance(900.0)),
            );
        }
    });
    results.push(Result { name: "preserve_3d_cube_spin", unit: "frame", samples });
    drop(a);

    // 3D: 100 cards turning together.
    let cards = Signal::new(Vec::<El>::new());
    let k = cards;
    let mut a = app(move |ui| {
        let mut grid = w::wrap(ui).gap(8.0);
        let mut all = Vec::new();
        for _ in 0..100 {
            let c = card(ui, 110.0, 64.0);
            all.push(c.clone());
            grid = grid.child(c);
        }
        ui.root().child(grid);
        k.set(all);
    });
    a.frames(2);
    let all = cards.get_untracked().unwrap_or_default();
    let samples = time_frames(&mut a, 60, |_, i| {
        for (n, c) in all.iter().enumerate() {
            c.set_transform_3d(Transform3d::new().rotate_y(20.0 + ((i + n) % 40) as f32).rotate_x(10.0));
        }
    });
    results.push(Result { name: "cards_3d_100", unit: "frame", samples });
    drop(a);

    println!(
        "{:<34} {:>10} {:>10} {:>10} {:>10} {:>10} {:>6}",
        "scene", "median ms", "p95 ms", "p99 ms", "worst ms", "best ms", "n"
    );
    for r in &results {
        println!(
            "{:<34} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>10.3} {:>6}",
            r.name,
            ms(r.at(0.5)),
            ms(r.at(0.95)),
            ms(r.at(0.99)),
            ms(r.at(1.0)),
            ms(r.at(0.0)),
            r.samples.len()
        );
    }
    if let Some(path) = json {
        let entries: Vec<String> = results
            .iter()
            .map(|r| {
                format!(
                    "    {{\"name\": \"{}\", \"unit\": \"{}\", \"median_ms\": {:.4}, \"p95_ms\": {:.4}, \"p99_ms\": {:.4}, \"worst_ms\": {:.4}, \"best_ms\": {:.4}, \"samples\": {}}}",
                    r.name,
                    r.unit,
                    ms(r.at(0.5)),
                    ms(r.at(0.95)),
                    ms(r.at(0.99)),
                    ms(r.at(1.0)),
                    ms(r.at(0.0)),
                    r.samples.len()
                )
            })
            .collect();
        let doc = format!("{{\n  \"scenes\": [\n{}\n  ]\n}}\n", entries.join(",\n"));
        if let Err(e) = std::fs::write(&path, doc) {
            eprintln!("cannot write {path}: {e}");
            std::process::exit(1);
        }
    }
}
