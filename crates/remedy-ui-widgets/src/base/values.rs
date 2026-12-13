//! Values: sliders and steppers.

use remedy_ui_core::a11y::{Action, Role, Semantics};
use remedy_ui_core::input::{Buttons, Key, PointerPhase};
use remedy_ui_core::layout::Align;
use remedy_ui_core::reactive::Signal;
use remedy_ui_core::{CornerRadii, Rect};
use remedy_ui_engine::paint::Brush;
use remedy_ui_engine::view::{El, Ui};

use crate::slider::{SliderKey, SliderRange, SliderStyle, snap};

/// `v` as a stepper shows it: with the fraction digits `step` is written with, so a step of
/// 0.1 reads "0.3", not the nearest binary fraction's "0.30000000000000004".
fn stepped_text(v: f64, step: f64) -> String {
    let digits = format!("{step}").split_once('.').map_or(0, |(_, f)| f.len()).min(12);
    let text = format!("{v:.digits$}");
    // A value a rounding error below zero reads "0", not "-0" or "-0.0".
    match text.strip_prefix('-') {
        Some(rest) if rest.bytes().all(|b| b == b'0' || b == b'.') => rest.to_owned(),
        _ => text,
    }
}

/// A horizontal slider over `min..=max` in steps of `step` (0 for continuous). Drag it, or
/// use arrows (one step), Page Up/Down (a tenth) and Home/End. Right to left, the minimum is
/// at the right and the Left arrow increases the value, as it moves the thumb that way.
///
/// It draws with the theme's colors `slider-track`, `slider-fill` and `slider-thumb` when the
/// theme has them (else the line, the accent and the text), and its sizes `slider-thumb` (the
/// thumb's width) and `slider-track` (the track's thickness) from
/// [`Theme::metrics`](remedy_ui_core::style::Theme::metrics) (else a thumb 0.6 of its height, at
/// least 10, on a 4 px track).
#[track_caller]
pub fn slider(ui: &Ui, label: impl Into<String>, value: Signal<f64>, min: f64, max: f64, step: f64) -> El {
    let label = label.into();
    let h = ui.theme().spacing.control_height;
    let range = SliderRange::new(min, max, step);
    let s = ui.el("slider").height(h).fill_width().focusable(true);
    let s2 = s.clone();
    // The thumb's radius as last painted: the value under the pointer is the one the painter
    // draws the thumb there for, so pressing the thumb does not move it and the ends are
    // reached with the pointer on the thumb.
    let thumb_r = std::rc::Rc::new(std::cell::Cell::new(f32::NAN));
    let painted_r = thumb_r.clone();
    let set_from_x = move |x: f32| {
        if let Some(b) = s2.bounds() {
            let r = thumb_r.get();
            let r = if r.is_nan() {
                let thumb_width = s2.ui().theme().metrics.get("slider-thumb").copied();
                SliderStyle { track: (), fill: (), thumb: (), thumb_width, track_height: 0.0 }
                    .thumb_radius(b.height())
            } else {
                r
            };
            value.set(range.at_track_x(x - b.min.x, b.width(), r, s2.is_rtl()));
        }
    };
    let painter_value = value;
    let s3 = s.clone();
    let key_el = s.clone();
    let l2 = label.clone();
    s.paint(move |cx| {
        let d = cx.theme.derive();
        let token = |name: &str| cx.theme.colors.custom.get(name).copied();
        let style = SliderStyle {
            track: token("slider-track").unwrap_or(d.line),
            fill: token("slider-fill").unwrap_or(cx.theme.colors.accent),
            thumb: token("slider-thumb").unwrap_or(d.text),
            thumb_width: cx.theme.metrics.get("slider-thumb").copied(),
            track_height: cx.theme.metric("slider-track", 4.0),
        };
        painted_r.set(style.thumb_radius(cx.size.height));
        range.paint(
            painter_value.get_untracked().unwrap_or(min),
            cx.rtl,
            [cx.size.width, cx.size.height],
            style,
            |[x0, y0, x1, y1], radius, color| {
                cx.list.fill_rounded(
                    Rect::new(x0, y0, x1, y1),
                    CornerRadii::all(radius),
                    Brush::Solid(color),
                );
            },
        );
    })
    .on_pointer(move |e| {
        let drag = e.phase == PointerPhase::Down
            || (e.phase == PointerPhase::Move && e.buttons.contains(Buttons::PRIMARY));
        if drag {
            set_from_x(e.position.x);
        }
        drag
    })
    .on_key(move |e| {
        if !e.pressed {
            return false;
        }
        let key = match e.key {
            Key::ArrowUp => SliderKey::Up,
            Key::ArrowDown => SliderKey::Down,
            Key::ArrowLeft => SliderKey::Left,
            Key::ArrowRight => SliderKey::Right,
            Key::PageUp => SliderKey::PageUp,
            Key::PageDown => SliderKey::PageDown,
            Key::Home => SliderKey::Home,
            Key::End => SliderKey::End,
            _ => return false,
        };
        value.set(range.on_key(value.get_untracked().unwrap_or(min), key, key_el.is_rtl()));
        true
    })
    .bind(move || {
        let v = value.get();
        let mut sem = Semantics::new(Role::Slider)
            .label(l2.clone())
            .numeric(v, min, max)
            .action(Action::Increment)
            .action(Action::Decrement);
        // Stepped, the value is read as the step writes it: "0.3", not "0.30000000000000004".
        if step > 0.0 {
            sem = sem.value(stepped_text(v, step));
        }
        let _ = s3.clone().semantics(sem);
        s3.repaint();
    })
}

/// Shows `target` (a [`slider`], say) only while the pointer is over `group` or keyboard focus
/// is inside it, `width` wide then and folded to nothing otherwise, as a player's volume
/// beside its mute button. Folded, it stays in the tab order and the accessibility tree: Tab
/// reaches it (which unfolds it) and screen readers find it. It fades in and out with the
/// theme's quick motion (at once under reduced motion). Returns `group`.
pub fn reveal_on_hover(group: El, target: &El, width: f32) -> El {
    let (hover, focus) = (Signal::new(false), Signal::new(false));
    let t = target.clone();
    let ui = group.ui().clone();
    let quick = ui.theme().motion.quick;
    group
        .on_hover(move |on| hover.set_if_changed(on))
        .on_focus_within(move |on| focus.set_if_changed(on))
        .bind(move || {
            let shown = hover.get() || focus.get();
            let _ = t.clone().layout(move |l| {
                l.width = remedy_ui_core::layout::Length::Px(if shown { width } else { 0.0 })
            });
            let to = remedy_ui_engine::view::motion::Target::Opacity(if shown { 1.0 } else { 0.0 });
            match ui.reduced_motion() {
                true => t.set_animated(to),
                false => t.animate(
                    to,
                    remedy_ui_engine::view::motion::Motion::Tween {
                        duration: quick,
                        easing: remedy_ui_engine::view::motion::Easing::EASE_IN_OUT,
                    },
                ),
            }
        })
}

/// A number with − and + buttons, in steps of `step` within `min..=max`.
#[track_caller]
pub fn stepper(ui: &Ui, label: impl Into<String>, value: Signal<f64>, min: f64, max: f64, step: f64) -> El {
    let label = label.into();
    let gap = ui.theme().spacing.unit;
    let shown = ui.el("label").nowrap().layout(|l| l.min_width = remedy_ui_core::layout::Length::Px(32.0));
    let (u1, l1, u2, l2) = (ui.clone(), label.clone(), ui.clone(), label.clone());
    let minus = crate::base::icon_button(
        ui,
        crate::base::Icon::Minus,
        move || crate::base::STRINGS.format(&u1, "stepper-decrease", &[("label", l1.as_str().into())]),
        move || value.update(|v| *v = snap(*v - step, min, max, step)),
    );
    let plus = crate::base::icon_button(
        ui,
        crate::base::Icon::Plus,
        move || crate::base::STRINGS.format(&u2, "stepper-increase", &[("label", l2.as_str().into())]),
        move || value.update(|v| *v = snap(*v + step, min, max, step)),
    );
    let row = ui
        .el("stepper")
        .row()
        .align(Align::Center)
        .gap(gap)
        .child(minus.clone())
        .child(shown.clone())
        .child(plus.clone());
    let r2 = row.clone();
    // Assistive technology raises and lowers it as the buttons do.
    let row = row.on_accessibility_action(move |a| {
        let by = match a {
            Action::Increment => step,
            Action::Decrement => -step,
            _ => return false,
        };
        value.update(|v| *v = snap(*v + by, min, max, step));
        true
    });
    row.bind(move || {
        let v = value.get();
        let text = stepped_text(v, step);
        let _ = shown.clone().text(remedy_ui_engine::view::RichText::plain(text.clone()));
        let _ = minus.clone().disabled(v <= min);
        let _ = plus.clone().disabled(v >= max);
        let _ = r2
            .clone()
            .semantics(
                Semantics::new(Role::Slider)
                    .label(label.clone())
                    .numeric(v, min, max)
                    .value(text)
                    .action(Action::Increment)
                    .action(Action::Decrement),
            );
    })
}

#[cfg(test)]
mod tests {
    use super::{snap, stepped_text};

    #[test]
    fn a_stepper_shows_as_many_digits_as_its_step() {
        assert_eq!(stepped_text(3.0, 1.0), "3");
        assert_eq!(stepped_text(snap(0.2 + 0.1, 0.0, 1.0, 0.1), 0.1), "0.3");
        assert_eq!(stepped_text(0.75, 0.25), "0.75");
        assert_eq!(stepped_text(-1e-17, 0.1), "0.0", "no minus on a zero");
        assert_eq!(stepped_text(-0.0, 1.0), "0");
        assert_eq!(stepped_text(-0.25, 0.25), "-0.25");
    }

    #[test]
    fn an_inverted_or_undefined_range_does_not_panic() {
        assert_eq!(snap(5.0, 10.0, 0.0, 1.0), 10.0);
        assert!(snap(5.0, f64::NAN, 1.0, 1.0).is_nan());
        assert_eq!(snap(5.0, 0.0, f64::NAN, 0.0), 0.0);
        assert_eq!(snap(0.26, 0.0, 1.0, 0.25), 0.25);
    }
}
