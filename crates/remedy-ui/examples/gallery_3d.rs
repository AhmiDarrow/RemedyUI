//! Elements in 3D: a card that flips to show its back, a grid of cards that tilt towards the
//! pointer, and a window switcher that fans its windows out in perspective. Every card is an
//! ordinary element (its buttons work while it is turned), drawn once and turned by the
//! compositor, on the GPU or the CPU renderer.
//!
//! ```text
//! cargo run --release -p remedy-ui --example gallery_3d
//! cargo run --release -p remedy-ui --example gallery_3d -- --cpu
//! ```

use remedy_ui::core::{Color, Insets};
use remedy_ui::layout::{AUTO, Position};
use remedy_ui::motion::{Pace, Target};
use remedy_ui::paint::{Origin3d, Perspective, Transform3d};
use remedy_ui::reactive::{Signal, untrack};
use remedy_ui::style::Style;
use remedy_ui::view::space3d::{flip_back, flip_front, overview};
use remedy_ui::widgets as w;
use remedy_ui::{App, AppConfig, El, Ui, WindowSpec};

fn ink() -> Color {
    Color::rgb8(28, 34, 30)
}
fn paper() -> Color {
    Color::rgb8(238, 234, 220)
}
fn forest() -> Color {
    Color::rgb8(36, 92, 62)
}
const WINDOWS: usize = 5;

/// `el` placed `x`, `y` from its parent's top left corner, over its siblings.
fn at(el: El, x: f32, y: f32) -> El {
    el.layout(move |l| {
        l.position = Position::Absolute;
        l.inset = Insets { top: y, start: x, end: AUTO, bottom: AUTO };
    })
}

fn face(ui: &Ui, title: &str, body: &str, background: Color, ink: Color) -> El {
    w::column(ui)
        .gap(8.0)
        .padding(18.0)
        .width(240.0)
        .height(150.0)
        .style(Style::new().background(background).radius(12.0))
        .child(w::text(ui, title.to_owned()).style(Style::new().foreground(ink).weight(700.0)))
        .child(w::text(ui, body.to_owned()).style(Style::new().foreground(ink)))
}

/// A card with a front and a back; the button on either side turns it over.
fn flip_card(ui: &Ui) -> El {
    let card = ui.el("flip card").width(240.0).height(150.0).transform_3d(Transform3d::new());
    let front_shown = Signal::new(true);
    let turn = {
        let (card, ui) = (card.clone(), ui.clone());
        move || {
            let front = !untrack(|| front_shown.get());
            front_shown.set(front);
            card.flip_to(front, ui.motion(Pace::Emphasized));
        }
    };
    let front = face(ui, "Front", "A card turned in 3D, its button live.", paper(), ink())
        .transform_3d(flip_front())
        .child(w::button(ui, "Turn over", turn.clone()));
    let back = face(ui, "Back", "Its back, hidden until it faces you.", forest(), paper())
        .transform_3d(flip_back())
        .child(w::button(ui, "Turn back", turn));
    card.shared_perspective(Perspective::Distance(900.0)).child(at(front, 0.0, 0.0)).child(at(back, 0.0, 0.0))
}

/// Cards that lean towards the pointer over them.
fn tilt_grid(ui: &Ui) -> El {
    (1..=8).fold(w::wrap(ui).gap(14.0).width(560.0), |grid, k| {
        let card = face(ui, &format!("Card {k}"), "Hover me.", paper(), ink()).width(120.0).height(80.0);
        grid.child(card.tilt_on_hover(12.0))
    })
}

/// Window cards fanned out in perspective; the buttons bring the next one forward.
fn switcher(ui: &Ui) -> El {
    let selected = Signal::new(2_usize);
    let cards: Vec<El> = (0..WINDOWS)
        .map(|i| {
            let card = face(ui, &format!("Window {}", i + 1), "A window in the overview.", paper(), ink());
            at(card, 260.0, 20.0).transform_3d(overview(i, WINDOWS, 2, 150.0))
        })
        .collect();
    let stage = cards.iter().fold(
        ui.el("windows")
            .height(200.0)
            .width(760.0)
            .shared_perspective(Perspective::Relative(1.6))
            .shared_perspective_origin(Origin3d::CENTER),
        |stage, c| stage.child(c.clone()),
    );
    let go = |step: isize| {
        let (cards, ui) = (cards.clone(), ui.clone());
        move || {
            let now = untrack(|| selected.get()) as isize + step;
            let s = now.clamp(0, WINDOWS as isize - 1) as usize;
            selected.set(s);
            for (i, c) in cards.iter().enumerate() {
                c.animate(Target::Transform3d(overview(i, WINDOWS, s, 150.0)), ui.motion(Pace::Standard));
            }
        }
    };
    w::column(ui).gap(12.0).child(stage).child(
        w::row(ui).gap(10.0).child(w::button(ui, "Previous", go(-1))).child(w::button(ui, "Next", go(1))),
    )
}

fn content(ui: &Ui) -> El {
    let heading = |s: &str| w::text(ui, s.to_owned()).style(Style::new().foreground(paper()).weight(700.0));
    w::column(ui)
        .gap(22.0)
        .padding(32.0)
        .child(heading("Card flip"))
        .child(flip_card(ui))
        .child(heading("Tilt on hover"))
        .child(tilt_grid(ui))
        .child(heading("Overview switcher"))
        .child(switcher(ui))
}

fn app(app: &App) {
    let _ = app.open(WindowSpec::new("Elements in 3D").size(860.0, 860.0), |ui, _| {
        let back =
            ui.el("background").style(Style::new().background(Color::rgb8(14, 22, 18))).child(content(ui));
        ui.root().child(back.grow(1.0));
    });
}

fn main() {
    let mut config = AppConfig::new("Elements in 3D");
    config = if std::env::args().any(|a| a == "--cpu") { config.cpu_only() } else { config.gpu_first() };
    if let Err(e) = remedy_ui::run(config, app) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
