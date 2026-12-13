//! The horizontal slider's range, input behavior and shape painting.
//! Used by the retained widget and by hosts drawing the control directly.

/// Keys recognized by a focused horizontal slider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderKey {
    /// Increase one step.
    Up,
    /// Decrease one step.
    Down,
    /// Move one step toward the left.
    Left,
    /// Move one step toward the right.
    Right,
    /// Increase by a tenth of the span.
    PageUp,
    /// Decrease by a tenth of the span.
    PageDown,
    /// Go to the minimum.
    Home,
    /// Go to the maximum.
    End,
}

/// Paint tokens resolved by the host from its theme.
pub struct SliderStyle<C> {
    /// Unfilled track color.
    pub track: C,
    /// Track color between the minimum and the current value.
    pub fill: C,
    /// Thumb color.
    pub thumb: C,
    /// Thumb diameter, or `None` to derive it from the control height.
    pub thumb_width: Option<f32>,
    /// Track thickness.
    pub track_height: f32,
}

impl<C> SliderStyle<C> {
    /// The thumb's radius in a control `height` tall: half of `thumb_width`, or 0.3 of the
    /// height and at least 5 when that is `None`.
    pub fn thumb_radius(&self, height: f32) -> f32 {
        self.thumb_width.map_or((height * 0.3).max(5.0), |w| w / 2.0)
    }
}

/// A horizontal slider's inclusive bounds and increment.
#[derive(Clone, Copy, Debug)]
pub struct SliderRange {
    min: f64,
    max: f64,
    step: f64,
}

pub(crate) fn snap(v: f64, min: f64, max: f64, step: f64) -> f64 {
    if min > max || min.is_nan() || max.is_nan() {
        return min;
    }
    let v = v.clamp(min, max);
    if step > 0.0 { (min + libm::round((v - min) / step) * step).clamp(min, max) } else { v }
}

impl SliderRange {
    /// Creates the bounds. A zero or negative step allows continuous values.
    pub const fn new(min: f64, max: f64, step: f64) -> Self {
        Self { min, max, step }
    }

    fn span(self) -> f64 {
        (self.max - self.min).max(f64::MIN_POSITIVE)
    }

    /// Maps a local pointer coordinate across the whole control width.
    pub fn at_x(self, local_x: f32, width: f32, rtl: bool) -> f64 {
        let mut t = f64::from((local_x / width.max(1.0)).clamp(0.0, 1.0));
        if rtl {
            t = 1.0 - t;
        }
        snap(self.min + t * self.span(), self.min, self.max, self.step)
    }

    /// Maps a local pointer coordinate along the thumb's travel, as [`paint`](Self::paint)
    /// draws it: the thumb's centre runs from `thumb_radius` to `width - thumb_radius`, so a
    /// press on the thumb keeps its value, and the ends are reached with the pointer on the
    /// thumb instead of past it. [`SliderStyle::thumb_radius`] gives the radius.
    pub fn at_track_x(self, local_x: f32, width: f32, thumb_radius: f32, rtl: bool) -> f64 {
        let r = thumb_radius.max(0.0).min(width / 2.0);
        self.at_x(local_x - r, width - 2.0 * r, rtl)
    }

    /// Applies a pressed key to the current value, clamping and snapping to the range.
    pub fn on_key(self, current: f64, key: SliderKey, rtl: bool) -> f64 {
        let span = self.span();
        let delta = if self.step > 0.0 { self.step } else { span / 100.0 };
        let next = match key {
            SliderKey::Up => current + delta,
            SliderKey::Down => current - delta,
            SliderKey::Left if rtl => current + delta,
            SliderKey::Right if rtl => current - delta,
            SliderKey::Left => current - delta,
            SliderKey::Right => current + delta,
            SliderKey::PageUp => current + span / 10.0,
            SliderKey::PageDown => current - span / 10.0,
            SliderKey::Home => self.min,
            SliderKey::End => self.max,
        };
        snap(next, self.min, self.max, self.step)
    }

    /// Paints track, fill and thumb in order. The callback receives the local
    /// bounds `[left, top, right, bottom]`, corner radius and color of each shape.
    pub fn paint<C>(
        self,
        value: f64,
        rtl: bool,
        [width, height]: [f32; 2],
        style: SliderStyle<C>,
        mut fill_rounded: impl FnMut([f32; 4], f32, C),
    ) {
        let t = ((value - self.min) / self.span()).clamp(0.0, 1.0) as f32;
        let mid = height / 2.0;
        let r = style.thumb_radius(height);
        let half = style.track_height / 2.0;
        let (x0, x1) = (r, width - r);
        let x = if rtl { x1 - (x1 - x0) * t } else { x0 + (x1 - x0) * t };
        let (f0, f1) = if rtl { (x, x1) } else { (x0, x) };
        fill_rounded([x0, mid - half, x1, mid + half], half, style.track);
        fill_rounded([f0, mid - half, f1, mid + half], half, style.fill);
        fill_rounded([x - r, mid - r, x + r, mid + r], r, style.thumb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_and_keys_snap_and_reverse_in_rtl() {
        let range = SliderRange::new(0.0, 100.0, 25.0);
        assert_eq!(range.at_x(156.0, 192.0, false), 75.0);
        assert_eq!(range.at_x(156.0, 192.0, true), 25.0);
        assert_eq!(range.at_x(-12.0, 192.0, false), 0.0);
        assert_eq!(range.at_x(400.0, 192.0, false), 100.0);
        assert_eq!(range.on_key(25.0, SliderKey::Right, false), 50.0);
        assert_eq!(range.on_key(25.0, SliderKey::Right, true), 0.0);
        assert_eq!(range.on_key(25.0, SliderKey::Up, true), 50.0);
        let continuous = SliderRange::new(20.0, 220.0, 0.0);
        assert_eq!(continuous.on_key(40.0, SliderKey::Up, false), 42.0);
        assert_eq!(continuous.on_key(40.0, SliderKey::PageUp, false), 60.0);
        assert_eq!(continuous.on_key(40.0, SliderKey::PageDown, false), 20.0);
        assert_eq!(continuous.on_key(40.0, SliderKey::Home, false), 20.0);
        assert_eq!(continuous.on_key(40.0, SliderKey::End, false), 220.0);
    }

    #[test]
    fn a_press_on_the_painted_thumb_keeps_its_value() {
        let continuous = SliderRange::new(0.0, 100.0, 0.0);
        let style = SliderStyle { track: 1, fill: 2, thumb: 3, thumb_width: Some(24.0), track_height: 8.0 };
        let r = style.thumb_radius(96.0);
        assert_eq!(r, 12.0);
        for rtl in [false, true] {
            for value in [0.0, 25.0, 50.0, 100.0] {
                let mut thumb_x = 0.0;
                let style =
                    SliderStyle { track: 1, fill: 2, thumb: 3, thumb_width: Some(24.0), track_height: 8.0 };
                continuous.paint(value, rtl, [192.0, 96.0], style, |[x0, _, x1, _], _, color| {
                    if color == 3 {
                        thumb_x = (x0 + x1) / 2.0;
                    }
                });
                assert_eq!(continuous.at_track_x(thumb_x, 192.0, r, rtl), value, "rtl {rtl}");
            }
            // Past the thumb's travel, the value stays at the ends.
            assert_eq!(continuous.at_track_x(4.0, 192.0, r, rtl), if rtl { 100.0 } else { 0.0 });
            assert_eq!(continuous.at_track_x(190.0, 192.0, r, rtl), if rtl { 0.0 } else { 100.0 });
        }
        // A thumb wider than the control, or no width at all, does not divide by zero.
        assert!(continuous.at_track_x(5.0, 8.0, 12.0, false).is_finite());
        assert!(continuous.at_track_x(5.0, 0.0, f32::NAN, false).is_finite());
        let default = SliderStyle { track: 1, fill: 2, thumb: 3, thumb_width: None, track_height: 4.0 };
        assert_eq!(default.thumb_radius(10.0), 5.0, "at least 5");
        assert_eq!(default.thumb_radius(40.0), 12.0);
    }

    #[test]
    fn paints_track_fill_and_thumb_in_order_with_physical_bounds() {
        let range = SliderRange::new(0.0, 100.0, 25.0);
        for (rtl, left, right, thumb_x) in [(false, 12.0, 54.0, 54.0), (true, 138.0, 180.0, 138.0)] {
            let mut parts = Vec::new();
            let style =
                SliderStyle { track: 1, fill: 2, thumb: 3, thumb_width: Some(24.0), track_height: 8.0 };
            range.paint(25.0, rtl, [192.0, 96.0], style, |rect, radius, color| {
                parts.push((rect, radius, color))
            });
            assert_eq!(
                parts,
                [
                    ([12.0, 44.0, 180.0, 52.0], 4.0, 1),
                    ([left, 44.0, right, 52.0], 4.0, 2),
                    ([thumb_x - 12.0, 36.0, thumb_x + 12.0, 60.0], 12.0, 3),
                ]
            );
        }
    }
}
