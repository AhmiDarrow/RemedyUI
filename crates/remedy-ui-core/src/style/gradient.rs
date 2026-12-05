//! Gradient backgrounds: CSS's `linear-gradient`, `radial-gradient` (circles and ellipses,
//! with the extent keywords) and `conic-gradient`, their `repeating-` forms, and stops placed
//! in pixels, as values and parsed from CSS text, with colors from theme roles. An element's `background_layers` draw over its `background` color,
//! the first layer on top, as CSS's `background-image` does.

use std::collections::HashSet;
use std::sync::Mutex;

use crate::{Color, Point, Size, Vec2};

use crate::style::{ColorRef, ColorRole, Theme};
use crate::suggest::with_suggestion;

/// A color stop: a color (a value or a theme role), an alpha it is scaled by (CSS
/// `color-mix(in srgb, var(--gold) 16%, transparent)` is the gold role at alpha 0.16), and
/// where it sits along the gradient (0 to 1), or `None` to space it as CSS does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// The color.
    pub color: ColorRef,
    /// Multiplies the color's alpha, 0 to 1.
    pub alpha: f32,
    /// Where it sits, 0 to 1; `None` spaces it evenly between its neighbours.
    pub at: Option<f32>,
}

impl GradientStop {
    /// A stop of `color`, placed as CSS places a stop with no position.
    pub fn new(color: impl Into<ColorRef>) -> Self {
        GradientStop { color: color.into(), alpha: 1.0, at: None }
    }

    /// The stop at `at` (0 to 1) along the gradient.
    pub fn at(mut self, at: f32) -> Self {
        self.at = Some(at);
        self
    }

    /// The stop's color with its alpha scaled by `alpha`.
    pub fn alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }
}

/// A coordinate or length: logical pixels, or a fraction of the box's width or height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pos {
    /// Logical pixels.
    Px(f32),
    /// A fraction of the box (CSS percent / 100).
    Fraction(f32),
}

impl Pos {
    /// The center: 50%.
    pub const CENTER: Pos = Pos::Fraction(0.5);

    /// In logical pixels along a side `len` long.
    pub fn px(self, len: f32) -> f32 {
        match self {
            Pos::Px(v) => v,
            Pos::Fraction(f) => f * len,
        }
    }
}

/// CSS's radial extent keywords: how far offset 1 reaches from the center.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    /// To the nearest side (of each axis, for an ellipse).
    ClosestSide,
    /// Through the nearest corner.
    ClosestCorner,
    /// To the farthest side (of each axis, for an ellipse).
    FarthestSide,
    /// Through the farthest corner (CSS's default).
    FarthestCorner,
}

/// A box's corner, which a linear gradient can run toward (CSS `to top right`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    /// Up and to the left.
    TopLeft,
    /// Up and to the right.
    TopRight,
    /// Down and to the right.
    BottomRight,
    /// Down and to the left.
    BottomLeft,
}

impl Corner {
    /// The direction toward it in a box `size` large, in degrees clockwise from up: the
    /// angle whose line is square to the diagonal joining the other two corners.
    pub fn angle(self, size: Size) -> f32 {
        let a = size.height.max(0.0).atan2(size.width.max(0.0)).to_degrees();
        match self {
            Corner::TopRight => a,
            Corner::BottomRight => 180.0 - a,
            Corner::BottomLeft => 180.0 + a,
            Corner::TopLeft => 360.0 - a,
        }
    }
}

/// The size of a radial gradient's offset-1 shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RadialSize {
    /// Reaching an [`Extent`].
    Extent(Extent),
    /// These radii: horizontal and vertical (a circle uses the first).
    Radii(Pos, Pos),
}

/// A gradient: what one background layer draws.
///
/// ```
/// use remedy_ui_core::Size;
/// use remedy_ui_core::style::*;
///
/// // Portal's page glow, as CSS writes it.
/// let g = Gradient::parse(
///     "radial-gradient(ellipse 72rem 28rem at -6% -12%, \
///      color-mix(in srgb, var(--gold) 16%, transparent), transparent 62%)",
/// )
/// .unwrap();
/// let GradientGeometry::Radial { center, radii } = g.geometry(Size::new(1000.0, 800.0)) else { panic!() };
/// let round = |v: f32| v.round();
/// assert_eq!([center.x, center.y, radii.x, radii.y].map(round), [-60.0, -96.0, 1152.0, 448.0]);
/// ```
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Gradient {
    /// Along a line through the box's center at `angle` degrees (CSS: 0 up, 90 to the right).
    Linear {
        /// The direction, in degrees clockwise from up.
        angle: f32,
        /// The stops.
        stops: Vec<GradientStop>,
    },
    /// Toward a corner (CSS `to top right`): the line runs from the opposite corner to it,
    /// at the angle that puts the two other corners on its middle, so it depends on the box's
    /// shape.
    LinearToCorner {
        /// The corner offset 1 reaches.
        corner: Corner,
        /// The stops.
        stops: Vec<GradientStop>,
    },
    /// Out from a center, in a circle or an axis-aligned ellipse.
    Radial {
        /// A circle rather than an ellipse.
        circle: bool,
        /// How far offset 1 reaches.
        size: RadialSize,
        /// The center (CSS `at x y`).
        at: [Pos; 2],
        /// The stops.
        stops: Vec<GradientStop>,
    },
    /// Around a center, clockwise from `from` degrees (0 up).
    Conic {
        /// Where offset 0 is, in degrees clockwise from up.
        from: f32,
        /// The center.
        at: [Pos; 2],
        /// The stops.
        stops: Vec<GradientStop>,
    },
    /// The gradient's stops repeated end to end over all the box draws (CSS
    /// `repeating-linear-gradient` and the others): the run from its first stop to its last
    /// is one period. A period too fine to draw (more than 4,096 stops to fill the box, or
    /// none at all) fills with its average color, as CSS allows.
    Repeating(Box<Gradient>),
    /// The gradient with some stops placed in logical pixels along its line rather than as a
    /// fraction of it (CSS `red 20px`): along the gradient line for a linear gradient, along
    /// the horizontal radius for a radial one. `px[i]`, when set, places stop `i`; a conic
    /// gradient has no length, so it ignores them.
    PixelStops {
        /// The gradient.
        gradient: Box<Gradient>,
        /// Each stop's place in logical pixels, or `None` to keep its own.
        px: Vec<Option<f32>>,
    },
}

/// Where a gradient lies in a box, in the box's own logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum GradientGeometry {
    /// From `start` (offset 0) to `end` (offset 1).
    Linear {
        /// Offset 0.
        start: Point,
        /// Offset 1.
        end: Point,
    },
    /// Offset 1 on the ellipse with these radii around `center` (equal radii: a circle).
    Radial {
        /// The center.
        center: Point,
        /// The horizontal and vertical radii.
        radii: Vec2,
    },
    /// Around `center` from `start_angle` radians (from the positive x axis, clockwise).
    Conic {
        /// The center.
        center: Point,
        /// Offset 0's angle.
        start_angle: f32,
    },
}

/// Why CSS gradient text did not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseGradientError(pub String);

impl std::fmt::Display for ParseGradientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "gradient: {}", self.0)
    }
}

impl std::error::Error for ParseGradientError {}

impl Gradient {
    /// A linear gradient at `angle` degrees (0 up, 90 to the right).
    pub fn linear(angle: f32, stops: impl IntoIterator<Item = GradientStop>) -> Gradient {
        Gradient::Linear { angle, stops: stops.into_iter().collect() }
    }

    /// An elliptical radial gradient centered `at`, reaching the farthest corner (change it
    /// with [`size`](Self::size)).
    pub fn ellipse(at: [Pos; 2], stops: impl IntoIterator<Item = GradientStop>) -> Gradient {
        Gradient::Radial {
            circle: false,
            size: RadialSize::Extent(Extent::FarthestCorner),
            at,
            stops: stops.into_iter().collect(),
        }
    }

    /// A circular radial gradient centered `at`, reaching the farthest corner.
    pub fn circle(at: [Pos; 2], stops: impl IntoIterator<Item = GradientStop>) -> Gradient {
        Gradient::Radial {
            circle: true,
            size: RadialSize::Extent(Extent::FarthestCorner),
            at,
            stops: stops.into_iter().collect(),
        }
    }

    /// A conic gradient centered `at`, starting `from` degrees (0 up) and going clockwise.
    pub fn conic(from: f32, at: [Pos; 2], stops: impl IntoIterator<Item = GradientStop>) -> Gradient {
        Gradient::Conic { from, at, stops: stops.into_iter().collect() }
    }

    /// The same radial gradient with offset 1 at `size` (other kinds are unchanged).
    pub fn size(mut self, new: RadialSize) -> Gradient {
        match &mut self {
            Gradient::Radial { size, .. } => *size = new,
            Gradient::Repeating(g) | Gradient::PixelStops { gradient: g, .. } => {
                **g = std::mem::replace(&mut **g, Gradient::linear(0.0, [])).size(new);
            }
            _ => {}
        }
        self
    }

    /// The same gradient repeated over the box (CSS `repeating-linear-gradient`).
    ///
    /// ```
    /// use remedy_ui_core::{Color, Size};
    /// use remedy_ui_core::style::*;
    ///
    /// // A black-to-white ramp 10 px long, repeated across a box 40 px wide.
    /// let g = Gradient::linear(90.0, [GradientStop::new(Color::BLACK), GradientStop::new(Color::WHITE)])
    ///     .stop_px(1, 10.0)
    ///     .repeating();
    /// let stops = g.stops_in(&Theme::dark_forest(), Size::new(40.0, 10.0));
    /// assert_eq!(stops.len(), 8); // four periods of two stops
    /// ```
    pub fn repeating(self) -> Gradient {
        Gradient::Repeating(Box::new(self))
    }

    /// The same gradient with stop `index` placed `px` logical pixels along its line (see
    /// [`Gradient::PixelStops`]).
    pub fn stop_px(self, index: usize, px: f32) -> Gradient {
        let mut g = match self {
            g @ Gradient::PixelStops { .. } => g,
            g => {
                let n = g.stop_list().len();
                Gradient::PixelStops { gradient: Box::new(g), px: vec![None; n] }
            }
        };
        if let Gradient::PixelStops { px: list, .. } = &mut g {
            if list.len() <= index {
                list.resize(index + 1, None);
            }
            if let Some(slot) = list.get_mut(index) {
                *slot = Some(px);
            }
        }
        g
    }

    /// Whether its stops repeat over the box.
    pub fn is_repeating(&self) -> bool {
        match self {
            Gradient::Repeating(_) => true,
            Gradient::PixelStops { gradient, .. } => gradient.is_repeating(),
            _ => false,
        }
    }

    /// Its stops as written.
    pub fn stop_list(&self) -> &[GradientStop] {
        match self {
            Gradient::Linear { stops, .. }
            | Gradient::LinearToCorner { stops, .. }
            | Gradient::Radial { stops, .. }
            | Gradient::Conic { stops, .. } => stops,
            Gradient::Repeating(g) | Gradient::PixelStops { gradient: g, .. } => g.stop_list(),
        }
    }

    fn stop_list_mut(&mut self) -> &mut [GradientStop] {
        match self {
            Gradient::Linear { stops, .. }
            | Gradient::LinearToCorner { stops, .. }
            | Gradient::Radial { stops, .. }
            | Gradient::Conic { stops, .. } => stops,
            Gradient::Repeating(g) | Gradient::PixelStops { gradient: g, .. } => g.stop_list_mut(),
        }
    }

    /// The same gradient with its theme roles resolved under `theme`.
    pub fn resolve(&self, theme: &Theme) -> Gradient {
        let mut g = self.clone();
        for s in g.stop_list_mut() {
            s.color = ColorRef::Value(s.color.resolve(theme));
        }
        g
    }

    /// Each stop's place as written, as a fraction of the line in a box `size` large (pixel
    /// stops divided by the line's length).
    fn written_at(&self, size: Size) -> Vec<Option<f32>> {
        match self {
            Gradient::Repeating(g) => g.written_at(size),
            Gradient::PixelStops { gradient, px } => {
                let mut at = gradient.written_at(size);
                let len = match gradient.shape(size) {
                    GradientGeometry::Linear { start, end } => (end - start).length(),
                    GradientGeometry::Radial { radii, .. } => radii.x,
                    GradientGeometry::Conic { .. } => 0.0,
                };
                if len.is_finite() && len > 0.0 {
                    for (a, p) in at.iter_mut().zip(px) {
                        if let Some(p) = p.filter(|p| p.is_finite()) {
                            *a = Some(p / len);
                        }
                    }
                }
                at
            }
            g => g.stop_list().iter().map(|s| s.at).collect(),
        }
    }

    /// Where each stop sits in a box `size` large, fixed up as CSS does (see
    /// [`stops`](Self::stops)), before the cut at the drawn range.
    fn positions(&self, size: Size) -> Vec<f32> {
        let mut at = self.written_at(size);
        if let Some(first) = at.first_mut() {
            first.get_or_insert(0.0);
        }
        if let Some(last) = at.last_mut() {
            last.get_or_insert(1.0);
        }
        let mut max = f32::MIN;
        for a in at.iter_mut().flatten() {
            max = max.max(*a);
            *a = max;
        }
        // Missing ones between known neighbours spread evenly (the last is always known).
        let (mut prev, mut gap, mut filled) = (0.0f32, Vec::new(), Vec::with_capacity(at.len()));
        for a in at {
            match a {
                None => {
                    gap.push(filled.len());
                    filled.push(prev);
                }
                Some(v) => {
                    let steps = gap.len() as f32 + 1.0;
                    for (k, idx) in gap.drain(..).enumerate() {
                        if let Some(slot) = filled.get_mut(idx) {
                            *slot = prev + (v - prev) * (k as f32 + 1.0) / steps;
                        }
                    }
                    filled.push(v);
                    prev = v;
                }
            }
        }
        filled.into_iter().map(|a| if a.is_finite() { a } else { 0.0 }).collect()
    }

    /// The stops ready to draw: colors under `theme` with their alpha applied, and positions
    /// fixed up as CSS does (a missing first is 0, a missing last 1, missing ones between
    /// spread evenly, and none before the one ahead of it). Pixel stops and repeats depend on
    /// the box: this measures them in a box 100 px square; [`stops_in`](Self::stops_in) takes
    /// the box, as drawing does.
    pub fn stops(&self, theme: &Theme) -> Vec<(f32, Color)> {
        self.stops_in(theme, Size::new(100.0, 100.0))
    }

    /// [`stops`](Self::stops) for a box `size` large: what drawing it there uses, with
    /// [`geometry`](Self::geometry) for the same size.
    pub fn stops_in(&self, theme: &Theme, size: Size) -> Vec<(f32, Color)> {
        let list = self.stop_list();
        let at = self.positions(size);
        let placed: Vec<(f32, Color)> = list
            .iter()
            .zip(at)
            .map(|(s, a)| {
                let c = s.color.resolve(theme);
                (a, c.with_alpha(c.a * s.alpha.clamp(0.0, 1.0)))
            })
            .collect();
        // Stops past the ends are cut where the drawn range ends, with the color the line has
        // there, as CSS draws them (not moved to the ends, which changed every color between):
        // 0 to 1 for a linear or conic gradient (a box holds no more of its line, a turn no
        // more of its circle), and out to the last stop for a radial one, which lies past its
        // offset-1 shape (the shape grows to match: see `reach`). A repeating one is laid end
        // to end over that range first.
        let reach = self.reach(size);
        let placed = if self.is_repeating() { repeat_stops(placed, reach) } else { placed };
        let cut = cut_stops(placed, reach);
        cut.into_iter().map(|(a, c)| (a / reach, c)).collect()
    }

    /// How far the drawn range runs past a radial gradient's offset-1 shape, as a multiple of
    /// it (at most 1,000): to its last stop (at least 1), or for a repeating one to the
    /// farthest corner of the box. 1 for other kinds.
    fn reach(&self, size: Size) -> f32 {
        let GradientGeometry::Radial { center, radii } = self.shape(size) else { return 1.0 };
        if self.is_repeating() {
            if !(radii.x > 0.0 && radii.y > 0.0) {
                return 1.0;
            }
            let corners = [(0.0, 0.0), (size.width, 0.0), (0.0, size.height), (size.width, size.height)];
            let far = corners
                .iter()
                .map(|&(x, y)| ((x - center.x) / radii.x).hypot((y - center.y) / radii.y))
                .fold(0.0f32, f32::max);
            return if far.is_finite() { far.clamp(1e-3, 1000.0) } else { 1.0 };
        }
        self.positions(size).last().copied().unwrap_or(1.0).clamp(1.0, 1000.0)
    }

    /// Where it lies in a box `size` large, as CSS places it.
    pub fn geometry(&self, size: Size) -> GradientGeometry {
        match self.shape(size) {
            // Stops past offset 1 grow the shape to reach them (`stops` scales them back).
            GradientGeometry::Radial { center, radii } => {
                GradientGeometry::Radial { center, radii: radii * self.reach(size) }
            }
            g => g,
        }
    }

    /// [`geometry`](Self::geometry) with a radial gradient's offset-1 shape as written.
    fn shape(&self, size: Size) -> GradientGeometry {
        let (w, h) = (size.width, size.height);
        let center = |at: &[Pos; 2]| Point::new(at[0].px(w), at[1].px(h));
        let linear = |angle: f32| {
            let (s, c) = angle.to_radians().sin_cos();
            // Half the gradient line: long enough that its ends' perpendiculars touch the corners.
            let half = ((w * s).abs() + (h * c).abs()) / 2.0;
            let (dx, dy) = (s * half, -c * half);
            GradientGeometry::Linear {
                start: Point::new(w / 2.0 - dx, h / 2.0 - dy),
                end: Point::new(w / 2.0 + dx, h / 2.0 + dy),
            }
        };
        match self {
            Gradient::Linear { angle, .. } => linear(*angle),
            Gradient::LinearToCorner { corner, .. } => linear(corner.angle(size)),
            Gradient::Radial { circle, size, at, .. } => {
                let c = center(at);
                let (near_x, far_x) = ((c.x).abs().min((w - c.x).abs()), (c.x).abs().max((w - c.x).abs()));
                let (near_y, far_y) = ((c.y).abs().min((h - c.y).abs()), (c.y).abs().max((h - c.y).abs()));
                let radii = match (*size, *circle) {
                    (RadialSize::Radii(rx, _), true) => {
                        let r = rx.px(w);
                        Vec2::new(r, r)
                    }
                    (RadialSize::Radii(rx, ry), false) => Vec2::new(rx.px(w), ry.px(h)),
                    (RadialSize::Extent(e), true) => {
                        let r = match e {
                            Extent::ClosestSide => near_x.min(near_y),
                            Extent::FarthestSide => far_x.max(far_y),
                            Extent::ClosestCorner => near_x.hypot(near_y),
                            Extent::FarthestCorner => far_x.hypot(far_y),
                        };
                        Vec2::new(r, r)
                    }
                    (RadialSize::Extent(e), false) => match e {
                        Extent::ClosestSide => Vec2::new(near_x, near_y),
                        Extent::FarthestSide => Vec2::new(far_x, far_y),
                        // The side ellipse scaled to pass through the corner: by √2.
                        Extent::ClosestCorner => Vec2::new(near_x, near_y) * std::f32::consts::SQRT_2,
                        Extent::FarthestCorner => Vec2::new(far_x, far_y) * std::f32::consts::SQRT_2,
                    },
                };
                GradientGeometry::Radial { center: c, radii }
            }
            Gradient::Conic { from, at, .. } => {
                GradientGeometry::Conic { center: center(at), start_angle: (from - 90.0).to_radians() }
            }
            Gradient::Repeating(g) | Gradient::PixelStops { gradient: g, .. } => g.shape(size),
        }
    }

    /// Parses one CSS gradient: `linear-gradient(...)`, `radial-gradient(...)` or
    /// `conic-gradient(...)`. Colors are `#hex`, `rgb()`/`rgba()`, `transparent`, `black`,
    /// `white`, a theme role as `var(--accent)` (any role's name; other names are the theme's
    /// custom colors), and `color-mix(in srgb, <color> N%, transparent)`. Lengths are `px`,
    /// `rem`/`em` (16 px) and `%`; angles `deg`, `turn`, `rad` and `grad`, or `to right` and
    /// the other sides, or `to top right` and the other corners. Stop positions are `%` or a
    /// length (`px`, `rem`/`em`, not on a conic gradient), and each kind has its `repeating-`
    /// form.
    pub fn parse(css: &str) -> Result<Gradient, ParseGradientError> {
        let css = css.trim();
        let open = css.find('(').ok_or_else(|| err("no arguments"))?;
        let inner = css[open + 1..].strip_suffix(')').ok_or_else(|| err("no closing parenthesis"))?;
        let name = css[..open].trim();
        let (repeating, name) = match name.strip_prefix("repeating-") {
            Some(rest) => (true, rest),
            None => (false, name),
        };
        let args = split_top(inner, ',');
        let (prelude, stop_args) = match args.first().map(|a| parse_stops(a)) {
            Some(Ok(_)) | None => (None, &args[..]),
            Some(Err(_)) => (args.first().copied(), args.get(1..).unwrap_or_default()),
        };
        let (mut stops, mut px) = (Vec::new(), Vec::new());
        for a in stop_args {
            for (stop, p) in parse_stops(a)? {
                stops.push(stop);
                px.push(p);
            }
        }
        if stops.len() < 2 {
            return Err(err("a gradient needs at least two stops"));
        }
        let words: Vec<&str> = prelude.map(|p| split_top(p, ' ')).unwrap_or_default();
        let pixel_stops = px.iter().any(Option::is_some);
        if pixel_stops && name == "conic-gradient" {
            return Err(err("a conic gradient's stops are placed in % (it has no length)"));
        }
        let base = Self::parse_kind(name, &words, stops)?;
        let g = if pixel_stops { Gradient::PixelStops { gradient: Box::new(base), px } } else { base };
        Ok(if repeating { g.repeating() } else { g })
    }

    /// One gradient kind (`linear-gradient` and the others) from its prelude's words and stops.
    fn parse_kind(
        name: &str,
        words: &[&str],
        stops: Vec<GradientStop>,
    ) -> Result<Gradient, ParseGradientError> {
        match name {
            "linear-gradient" => {
                let angle = match words {
                    [] => 180.0,
                    ["to", side] => match *side {
                        "top" => 0.0,
                        "right" => 90.0,
                        "bottom" => 180.0,
                        "left" => 270.0,
                        other => {
                            return Err(err(&with_suggestion(
                                format!("unknown direction `{other}`"),
                                other,
                                ["top", "right", "bottom", "left"],
                            )));
                        }
                    },
                    // A corner, its two sides in either order.
                    ["to", a, b] => {
                        let corner = match (*a, *b) {
                            ("top", "left") | ("left", "top") => Corner::TopLeft,
                            ("top", "right") | ("right", "top") => Corner::TopRight,
                            ("bottom", "right") | ("right", "bottom") => Corner::BottomRight,
                            ("bottom", "left") | ("left", "bottom") => Corner::BottomLeft,
                            _ => return Err(err(&format!("unknown direction `to {a} {b}`"))),
                        };
                        return Ok(Gradient::LinearToCorner { corner, stops });
                    }
                    [a] => angle(a)?,
                    _ => return Err(err(&format!("unknown direction `{}`", words.join(" ")))),
                };
                Ok(Gradient::Linear { angle, stops })
            }
            "radial-gradient" => {
                let (shape, at) = split_at_keyword(words);
                let at = position(at)?;
                let (mut circle, mut extent, mut lengths) = (None, None, Vec::new());
                for w in shape {
                    match *w {
                        "circle" => circle = Some(true),
                        "ellipse" => circle = Some(false),
                        "closest-side" => extent = Some(Extent::ClosestSide),
                        "closest-corner" => extent = Some(Extent::ClosestCorner),
                        "farthest-side" => extent = Some(Extent::FarthestSide),
                        "farthest-corner" => extent = Some(Extent::FarthestCorner),
                        other => lengths.push(length(other).map_err(|e| {
                            let extents = [
                                "circle",
                                "ellipse",
                                "closest-side",
                                "closest-corner",
                                "farthest-side",
                                "farthest-corner",
                            ];
                            err(&with_suggestion(e.0, other, extents))
                        })?),
                    }
                }
                let circle = circle.unwrap_or(lengths.len() == 1);
                let size = match (lengths.as_slice(), extent) {
                    ([], e) => RadialSize::Extent(e.unwrap_or(Extent::FarthestCorner)),
                    ([r], None) if circle => RadialSize::Radii(*r, *r),
                    ([rx, ry], None) if !circle => RadialSize::Radii(*rx, *ry),
                    _ => return Err(err("a circle takes one radius, an ellipse two")),
                };
                Ok(Gradient::Radial { circle, size, at, stops })
            }
            "conic-gradient" => {
                let (head, at) = split_at_keyword(words);
                let from = match head {
                    [] => 0.0,
                    ["from", a] => angle(a)?,
                    _ => return Err(err(&format!("unknown conic start `{}`", head.join(" ")))),
                };
                Ok(Gradient::Conic { from, at: position(at)?, stops })
            }
            other => Err(err(&with_suggestion(
                format!("unknown gradient `{other}`"),
                other,
                ["linear-gradient", "radial-gradient", "conic-gradient"],
            ))),
        }
    }

    /// Parses CSS `background-image` layers: gradients separated by commas, the first on top.
    ///
    /// ```
    /// use remedy_ui_core::style::Gradient;
    /// let layers = Gradient::parse_layers(
    ///     "linear-gradient(90deg, var(--panel) 0%, transparent 55%), linear-gradient(to top, #000, transparent)",
    /// )
    /// .unwrap();
    /// assert_eq!(layers.len(), 2);
    /// ```
    pub fn parse_layers(css: &str) -> Result<Vec<Gradient>, ParseGradientError> {
        split_top(css, ',').into_iter().map(Gradient::parse).collect()
    }
}

/// `stops` (in order) cut to `0..=hi`: those inside kept as they are, and where the line
/// crosses an end between two stops, a stop there of the color between them (mixed
/// premultiplied, as CSS mixes stops). A list wholly inside comes back unchanged.
fn cut_stops(stops: Vec<(f32, Color)>, hi: f32) -> Vec<(f32, Color)> {
    if stops.iter().all(|s| (0.0..=hi).contains(&s.0)) {
        return stops;
    }
    let mix = |a: (f32, Color), b: (f32, Color), at: f32| {
        let t = if b.0 > a.0 { ((at - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { 1.0 };
        let (ca, cb) = (a.1, b.1);
        let alpha = ca.a + (cb.a - ca.a) * t;
        let ch = |x: f32, y: f32| {
            let v = x * ca.a + (y * cb.a - x * ca.a) * t;
            if alpha > 0.0 { (v / alpha).clamp(0.0, 1.0) } else { 0.0 }
        };
        Color { r: ch(ca.r, cb.r), g: ch(ca.g, cb.g), b: ch(ca.b, cb.b), a: alpha }
    };
    // The color at `at`: between the stops either side, or the nearest end stop's beyond them.
    let at_point = |at: f32| -> Color {
        let after = stops.iter().position(|s| s.0 >= at);
        match after {
            Some(0) | None => {
                stops.get(after.unwrap_or(stops.len().saturating_sub(1))).map_or(Color::TRANSPARENT, |s| s.1)
            }
            Some(i) => match (stops.get(i - 1), stops.get(i)) {
                (Some(a), Some(b)) => mix(*a, *b, at),
                _ => Color::TRANSPARENT,
            },
        }
    };
    let mut out = Vec::with_capacity(stops.len() + 2);
    if stops.first().is_some_and(|s| s.0 < 0.0) {
        out.push((0.0, at_point(0.0)));
    }
    out.extend(stops.iter().copied().filter(|s| (0.0..=hi).contains(&s.0)));
    if stops.last().is_some_and(|s| s.0 > hi) {
        // The color just before the end: the last stop at or below it, mixed toward the next.
        let i = stops.iter().position(|s| s.0 > hi).unwrap_or(0);
        let c = match (i.checked_sub(1).and_then(|j| stops.get(j)), stops.get(i)) {
            (Some(a), Some(b)) => mix(*a, *b, hi),
            (None, Some(b)) => b.1,
            _ => Color::TRANSPARENT,
        };
        out.push((hi, c));
    }
    out
}

fn err(msg: &str) -> ParseGradientError {
    ParseGradientError(msg.to_owned())
}

/// Splits at `sep` outside parentheses, dropping empty pieces.
fn split_top(s: &str, sep: char) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0i32, 0);
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if depth == 0 && (c == sep || (sep == ' ' && c.is_whitespace())) => {
                out.push(&s[start..i]);
                start = i + ch.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out.into_iter().map(str::trim).filter(|p| !p.is_empty()).collect()
}

fn split_at_keyword<'a, 'b>(words: &'b [&'a str]) -> (&'b [&'a str], &'b [&'a str]) {
    match words.iter().position(|w| *w == "at").and_then(|i| words.split_at_checked(i)) {
        Some((head, rest)) => (head, rest.split_first().map_or(&[][..], |(_, r)| r)),
        None => (words, &[]),
    }
}

fn number(s: &str, unit: &str) -> Option<f32> {
    s.strip_suffix(unit)?.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn angle(s: &str) -> Result<f32, ParseGradientError> {
    number(s, "deg")
        .or_else(|| number(s, "turn").map(|t| t * 360.0))
        .or_else(|| number(s, "grad").map(|g| g * 0.9))
        .or_else(|| number(s, "rad").map(f32::to_degrees))
        .or_else(|| (s == "0").then_some(0.0))
        .ok_or_else(|| err(&format!("bad angle `{s}`")))
}

fn length(s: &str) -> Result<Pos, ParseGradientError> {
    number(s, "%")
        .map(|p| Pos::Fraction(p / 100.0))
        .or_else(|| number(s, "px").map(Pos::Px))
        .or_else(|| number(s, "rem").or_else(|| number(s, "em")).map(|r| Pos::Px(r * 16.0)))
        .or_else(|| (s == "0").then_some(Pos::Px(0.0)))
        .ok_or_else(|| err(&format!("bad length `{s}`")))
}

/// CSS `<position>`: one or two keywords or lengths; nothing is the center.
fn position(words: &[&str]) -> Result<[Pos; 2], ParseGradientError> {
    let keyword = |w: &str| match w {
        "left" | "top" => Some(Pos::Fraction(0.0)),
        "center" => Some(Pos::CENTER),
        "right" | "bottom" => Some(Pos::Fraction(1.0)),
        _ => None,
    };
    let one = |w: &str| keyword(w).map_or_else(|| length(w), Ok);
    match words {
        [] => Ok([Pos::CENTER, Pos::CENTER]),
        [w] if matches!(*w, "top" | "bottom") => Ok([Pos::CENTER, one(w)?]),
        [w] => Ok([one(w)?, Pos::CENTER]),
        // `top left` names y first.
        [a, b] if matches!(*a, "top" | "bottom") || matches!(*b, "left" | "right") => Ok([one(b)?, one(a)?]),
        [a, b] => Ok([one(a)?, one(b)?]),
        _ => Err(err(&format!("unsupported position `{}`", words.join(" ")))),
    }
}

/// One stop argument: a color and up to two positions (two make two stops), each with its
/// place in pixels when it was written as a length.
fn parse_stops(arg: &str) -> Result<Vec<(GradientStop, Option<f32>)>, ParseGradientError> {
    let words = split_top(arg, ' ');
    let (first, rest) = words.split_first().ok_or_else(|| err("empty stop"))?;
    let (color, alpha) = parse_color(first)?;
    let stop = GradientStop { color, alpha, at: None };
    let placed = |w: &str| match length(w) {
        Ok(Pos::Fraction(f)) => Ok((stop.at(f), None)),
        Ok(Pos::Px(p)) => Ok((stop, Some(p))),
        Err(_) => Err(err(&format!("bad stop position `{w}`"))),
    };
    match rest {
        [] => Ok(vec![(stop, None)]),
        [a] => Ok(vec![placed(a)?]),
        [a, b] => Ok(vec![placed(a)?, placed(b)?]),
        _ => Err(err(&format!("bad stop `{arg}`"))),
    }
}

/// Most stops a repeating gradient is laid out with before it fills with its average color.
const MAX_REPEATED_STOPS: usize = 4096;

/// `stops` (one period, in order) laid end to end to cover `0..=hi`, or two stops of their
/// average color when the period is empty or would take more than [`MAX_REPEATED_STOPS`].
fn repeat_stops(stops: Vec<(f32, Color)>, hi: f32) -> Vec<(f32, Color)> {
    let (Some(&(first, _)), Some(&(last, _))) = (stops.first(), stops.last()) else { return stops };
    let period = last - first;
    let copies = |p: f32| {
        let lo = (-first / p).floor();
        let up = ((hi - last) / p).ceil();
        (lo, up)
    };
    if period > hi * 1e-6 && period.is_finite() {
        let (lo, up) = copies(period);
        let count = up - lo + 1.0;
        if count.is_finite() && count >= 1.0 && count * stops.len() as f32 <= MAX_REPEATED_STOPS as f32 {
            let mut out = Vec::with_capacity(count as usize * stops.len());
            let mut m = lo;
            while m <= up {
                out.extend(stops.iter().map(|&(a, c)| (a + m * period, c)));
                m += 1.0;
            }
            return out;
        }
    }
    let avg = average_color(&stops);
    vec![(0.0, avg), (hi, avg)]
}

/// The average color along `stops` (premultiplied, each span weighted by its length; an
/// empty span averages the stops themselves).
fn average_color(stops: &[(f32, Color)]) -> Color {
    let pre = |c: Color| [c.r * c.a, c.g * c.a, c.b * c.a, c.a];
    let (mut sum, mut weight) = ([0.0f32; 4], 0.0f32);
    for w in stops.windows(2) {
        if let [(a, ca), (b, cb)] = w {
            let span = b - a;
            if span > 0.0 {
                let (pa, pb) = (pre(*ca), pre(*cb));
                for ((acc, x), y) in sum.iter_mut().zip(pa).zip(pb) {
                    *acc += (x + y) / 2.0 * span;
                }
                weight += span;
            }
        }
    }
    if weight <= 0.0 || !weight.is_finite() {
        sum = [0.0; 4];
        for (_, c) in stops {
            for (acc, x) in sum.iter_mut().zip(pre(*c)) {
                *acc += x;
            }
        }
        weight = stops.len().max(1) as f32;
    }
    let [r, g, b, a] = sum.map(|v| v / weight);
    if a > 0.0 {
        Color {
            r: (r / a).clamp(0.0, 1.0),
            g: (g / a).clamp(0.0, 1.0),
            b: (b / a).clamp(0.0, 1.0),
            a: a.clamp(0.0, 1.0),
        }
    } else {
        Color::TRANSPARENT
    }
}

/// How deep `color-mix()` may nest inside `color-mix()`. Each level reads its arguments again,
/// so text from a stranger nested without end would cost time and stack without end; themes
/// nest once or twice.
const MIX_DEPTH: u32 = 16;

/// A CSS color: the color and an alpha to scale it by.
fn parse_color(s: &str) -> Result<(ColorRef, f32), ParseGradientError> {
    parse_color_within(s, MIX_DEPTH)
}

/// [`parse_color`] with `depth` more levels of `color-mix()` allowed inside.
fn parse_color_within(s: &str, depth: u32) -> Result<(ColorRef, f32), ParseGradientError> {
    let bad = || err(&format!("bad color `{s}`"));
    match s {
        "transparent" => return Ok((ColorRef::Value(Color::TRANSPARENT), 1.0)),
        "black" => return Ok((ColorRef::Value(Color::BLACK), 1.0)),
        "white" => return Ok((ColorRef::Value(Color::WHITE), 1.0)),
        _ => {}
    }
    if s.starts_with('#') {
        return Color::from_hex(s).map(|c| (ColorRef::Value(c), 1.0)).map_err(|_| bad());
    }
    let named = || err(&with_suggestion(format!("bad color `{s}`"), s, ["transparent", "black", "white"]));
    let (name, inner) = s.split_once('(').ok_or_else(named)?;
    let inner = inner.strip_suffix(')').ok_or_else(bad)?.trim();
    match name {
        "var" => {
            let var = inner.strip_prefix("--").ok_or_else(bad)?;
            Ok((
                ColorRef::Role(
                    role_named(var).ok_or_else(|| err(&format!("too many custom colors to name `{var}`")))?,
                ),
                1.0,
            ))
        }
        "rgb" | "rgba" => {
            let parts: Vec<&str> = inner
                .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
                .filter(|p| !p.is_empty())
                .collect();
            let channel = |p: &str| p.parse::<f32>().ok().filter(|v| v.is_finite()).ok_or_else(bad);
            let alpha = |p: &str| number(p, "%").map(|v| v / 100.0).map_or_else(|| channel(p), Ok);
            match parts.as_slice() {
                [r, g, b] => Ok((
                    ColorRef::Value(Color::new(
                        channel(r)? / 255.0,
                        channel(g)? / 255.0,
                        channel(b)? / 255.0,
                        1.0,
                    )),
                    1.0,
                )),
                [r, g, b, a] => Ok((
                    ColorRef::Value(Color::new(
                        channel(r)? / 255.0,
                        channel(g)? / 255.0,
                        channel(b)? / 255.0,
                        alpha(a)?.clamp(0.0, 1.0),
                    )),
                    1.0,
                )),
                _ => Err(bad()),
            }
        }
        "color-mix" => {
            // shortcut: only mixes with `transparent` (a color at an alpha), the form themes use; mixing two colors needs a ColorRef of two roles.
            let Some(depth) = depth.checked_sub(1) else {
                return Err(err("color-mix is nested too deeply"));
            };
            let parts = split_top(inner, ',');
            let ["in srgb", a, b] = parts.as_slice() else { return Err(bad()) };
            let side = |p: &str| -> Result<(ColorRef, f32, Option<f32>), ParseGradientError> {
                let w = split_top(p, ' ');
                let (c, a) = parse_color_within(w.first().ok_or_else(bad)?, depth)?;
                let pct = match w.get(1) {
                    Some(v) => Some(number(v, "%").ok_or_else(bad)? / 100.0),
                    None => None,
                };
                Ok((c, a, pct))
            };
            let (a, b) = (side(a)?, side(b)?);
            let clear = |c: &ColorRef| *c == ColorRef::Value(Color::TRANSPARENT);
            let (color, other) = match (clear(&a.0), clear(&b.0)) {
                (false, true) => (a, b),
                (true, false) => (b, a),
                _ => return Err(err(&format!("only color-mix with transparent is supported: `{s}`"))),
            };
            let share = color.2.or(other.2.map(|p| 1.0 - p)).unwrap_or(0.5);
            Ok((color.0, color.1 * share.clamp(0.0, 1.0)))
        }
        other => {
            Err(err(&with_suggestion(format!("bad color `{s}`"), other, ["var", "rgb", "rgba", "color-mix"])))
        }
    }
}

/// The theme role a CSS variable names; names that are no role are the theme's custom colors.
fn role_named(name: &str) -> Option<ColorRole> {
    Some(match name {
        "bg" => ColorRole::Bg,
        "panel" => ColorRole::Panel,
        "card" => ColorRole::Card,
        "text" => ColorRole::Text,
        "muted" => ColorRole::Muted,
        "accent" => ColorRole::Accent,
        "on-accent" => ColorRole::OnAccent,
        "danger" => ColorRole::Danger,
        "warn" => ColorRole::Warn,
        "ok" => ColorRole::Ok,
        "line" => ColorRole::Line,
        "focus" => ColorRole::Focus,
        "selected" => ColorRole::Selected,
        other => ColorRole::Custom(intern(other)?),
    })
}

/// The most distinct custom color names kept, and the longest one: more than any theme has.
const MAX_CUSTOM_NAMES: usize = 4096;
const MAX_CUSTOM_NAME: usize = 128;

/// Custom roles hold `&'static str`; each distinct name is kept once for the process. CSS
/// comes from theme files, so what is kept is bounded: past [`MAX_CUSTOM_NAMES`] names, or
/// for a name longer than [`MAX_CUSTOM_NAME`] bytes, there is no role.
fn intern(name: &str) -> Option<&'static str> {
    static NAMES: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut guard = NAMES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(n) = set.get(name) {
        return Some(n);
    }
    if set.len() >= MAX_CUSTOM_NAMES || name.len() > MAX_CUSTOM_NAME {
        return None;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    set.insert(leaked);
    Some(leaked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Theme {
        let mut t = Theme::dark_forest();
        t.colors.custom.insert("gold".into(), Color::rgb8(226, 177, 90));
        t
    }

    #[test]
    fn portals_page_glow_parses_and_resolves() {
        let g = Gradient::parse(
            "radial-gradient(ellipse 72rem 28rem at -6% -12%, color-mix(in srgb, var(--gold) 16%, transparent), transparent 62%)",
        )
        .unwrap_or_else(|e| unreachable!("{e:?}"));
        let Gradient::Radial { circle, size, at, stops } = &g else { unreachable!("{g:?}") };
        assert!(!circle);
        assert_eq!(*size, RadialSize::Radii(Pos::Px(1152.0), Pos::Px(448.0)));
        assert_eq!(*at, [Pos::Fraction(-0.06), Pos::Fraction(-0.12)]);
        assert_eq!(stops.first().map(|s| s.color), Some(ColorRef::Role(ColorRole::Custom("gold"))));
        assert!(stops.first().is_some_and(|s| (s.alpha - 0.16).abs() < 1e-6));
        let t = theme();
        let s = g.stops(&t);
        let [(a0, c0), (a1, c1)] = s[..] else { unreachable!("{s:?}") };
        assert_eq!(a0, 0.0);
        assert!((c0.a - 0.16).abs() < 1e-6 && (c0.r - 226.0 / 255.0).abs() < 1e-6);
        assert!((a1 - 0.62).abs() < 1e-6 && c1.a == 0.0);
        // Resolving swaps the role for its value.
        let r = g.resolve(&t);
        assert_eq!(r.stop_list().first().map(|s| s.color), Some(ColorRef::Value(Color::rgb8(226, 177, 90))));
    }

    #[test]
    fn every_portal_gradient_parses() {
        for css in [
            "radial-gradient(ellipse 46rem 24rem at 108% -14%, color-mix(in srgb, var(--gold) 9%, transparent), transparent 58%)",
            "radial-gradient(circle at 50% 42%, color-mix(in srgb, var(--gold) 16%, transparent), transparent 62%)",
            "linear-gradient(to right, var(--text) 30%, var(--track) 30%)",
            "linear-gradient(rgba(0, 0, 0, 0.55), rgba(0, 0, 0, 0.78))",
            "linear-gradient(to top, rgba(0, 0, 0, 0.85), rgba(0, 0, 0, 0.4) 60%, transparent)",
            "linear-gradient(to bottom, rgba(0, 0, 0, 0.7), transparent)",
            "radial-gradient(ellipse at center, color-mix(in srgb, var(--gold) 12%, transparent), transparent 62%)",
            "linear-gradient(90deg, var(--raised) 0%, color-mix(in srgb, var(--raised) 82%, transparent) 42%, color-mix(in srgb, var(--raised) 35%, transparent) 100%)",
            "linear-gradient(0deg, var(--raised) 0%, transparent 55%)",
            "linear-gradient(to bottom, color-mix(in srgb, var(--raised) 10%, transparent) 20%, var(--raised) 98%)",
            "conic-gradient(from 90deg at 25% 75%, #f00, #00f)",
        ] {
            assert!(Gradient::parse(css).is_ok(), "{css}: {:?}", Gradient::parse(css));
        }
        for bad in [
            "linear-gradient(#000)",
            "linear-gradient(to top top, #000, #fff)",
            "radial-gradient(circle 10px 20px, #000, #fff)",
            "linear-gradient(#000, nonsense)",
            "spiral-gradient(#000, #fff)",
            "linear-gradient(#000, #fff",
        ] {
            assert!(Gradient::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn stops_are_placed_as_css_places_them() {
        let t = theme();
        let at = |g: Gradient| g.stops(&t).into_iter().map(|(a, _)| (a * 100.0).round()).collect::<Vec<_>>();
        let g = Gradient::parse("linear-gradient(#000, #111, #222, #333 90%, #444 20%)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        // Spread evenly up to 90%; a stop behind the one before it moves up to it.
        assert_eq!(at(g), vec![0.0, 30.0, 60.0, 90.0, 90.0]);
        let hard = Gradient::parse("linear-gradient(to right, #000 25% 50%, #fff 50%)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        assert_eq!(at(hard), vec![25.0, 50.0, 50.0]);
    }

    #[test]
    fn geometry_follows_css() {
        let size = Size::new(200.0, 100.0);
        let lin =
            |css: &str| match Gradient::parse(css).unwrap_or_else(|e| unreachable!("{e:?}")).geometry(size) {
                GradientGeometry::Linear { start, end } => {
                    (start.x.round(), start.y.round(), end.x.round(), end.y.round())
                }
                g => unreachable!("{g:?}"),
            };
        assert_eq!(lin("linear-gradient(to right, #000, #fff)"), (0.0, 50.0, 200.0, 50.0));
        assert_eq!(lin("linear-gradient(#000, #fff)"), (100.0, 0.0, 100.0, 100.0));
        assert_eq!(lin("linear-gradient(0deg, #000, #fff)"), (100.0, 100.0, 100.0, 0.0));
        // 45deg: half-length (200 + 100) / 2 · sin 45°.
        let (x0, y0, x1, y1) = lin("linear-gradient(45deg, #000, #fff)");
        assert_eq!((x0, y0, x1, y1), (25.0, 125.0, 175.0, -25.0));
        let rad =
            |css: &str| match Gradient::parse(css).unwrap_or_else(|e| unreachable!("{e:?}")).geometry(size) {
                GradientGeometry::Radial { center, radii } => {
                    let r = |v: f32| (v * 1000.0).round() / 1000.0;
                    (r(center.x), r(center.y), r(radii.x), r(radii.y))
                }
                g => unreachable!("{g:?}"),
            };
        assert_eq!(rad("radial-gradient(closest-side at 50px 50%, #000, #fff)"), (50.0, 50.0, 50.0, 50.0));
        assert_eq!(
            rad("radial-gradient(circle closest-side at 50px 50%, #000, #fff)"),
            (50.0, 50.0, 50.0, 50.0)
        );
        assert_eq!(rad("radial-gradient(farthest-side at 50px 30%, #000, #fff)"), (50.0, 30.0, 150.0, 70.0));
        let (_, _, rx, ry) = rad("radial-gradient(ellipse at center, #000, #fff)");
        assert!(
            (rx - 100.0 * std::f32::consts::SQRT_2).abs() < 1e-2
                && (ry - 50.0 * std::f32::consts::SQRT_2).abs() < 1e-2
        );
        let (_, _, r, r2) = rad("radial-gradient(circle at left top, #000, #fff)");
        assert!((r - 200.0f32.hypot(100.0)).abs() < 1e-2 && r == r2);
        assert_eq!(rad("radial-gradient(circle 40px, #000, #fff)"), (100.0, 50.0, 40.0, 40.0));
        match Gradient::parse("conic-gradient(from 90deg at 25% 75%, #f00, #00f)")
            .unwrap_or_else(|e| unreachable!("{e:?}"))
            .geometry(size)
        {
            GradientGeometry::Conic { center, start_angle } => {
                assert_eq!((center.x, center.y, start_angle), (50.0, 75.0, 0.0));
            }
            g => unreachable!("{g:?}"),
        }
    }

    #[test]
    fn corner_directions_follow_the_box_shape() {
        let lin = |css: &str, size: Size| match Gradient::parse(css)
            .unwrap_or_else(|e| unreachable!("{e:?}"))
            .geometry(size)
        {
            GradientGeometry::Linear { start, end } => [start.x, start.y, end.x, end.y].map(|v| v.round()),
            g => unreachable!("{g:?}"),
        };
        // A square: the diagonal, corner to corner.
        let sq = Size::new(100.0, 100.0);
        assert_eq!(lin("linear-gradient(to top right, #000, #fff)", sq), [0.0, 100.0, 100.0, 0.0]);
        assert_eq!(lin("linear-gradient(to left bottom, #000, #fff)", sq), [100.0, 0.0, 0.0, 100.0]);
        // A wide box: square to the other diagonal, so the top-left and bottom-right corners
        // lie on its middle (CSS's "magic corners"), and its ends' perpendiculars touch the
        // bottom-left and top-right corners.
        let wide = Size::new(200.0, 100.0);
        let g = Gradient::parse("linear-gradient(to top right, #000, #fff)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        let GradientGeometry::Linear { start, end } = g.geometry(wide) else { unreachable!() };
        let d = Vec2::new(end.x - start.x, end.y - start.y);
        let along = |x: f32, y: f32| ((x - start.x) * d.x + (y - start.y) * d.y) / (d.x * d.x + d.y * d.y);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(along(0.0, 0.0), 0.5) && near(along(200.0, 100.0), 0.5), "magic corners on the middle");
        assert!(near(along(0.0, 100.0), 0.0) && near(along(200.0, 0.0), 1.0), "ends at the corners");
        for corner in ["to top left", "to bottom right", "to bottom left"] {
            assert!(Gradient::parse(&format!("linear-gradient({corner}, #000, #fff)")).is_ok(), "{corner}");
        }
        assert!(Gradient::parse("linear-gradient(to top bottom, #000, #fff)").is_err());
    }

    #[test]
    fn stops_past_the_ends_are_cut_with_the_color_there() {
        let t = theme();
        let stops = |css: &str| {
            Gradient::parse(css)
                .unwrap_or_else(|e| unreachable!("{e:?}"))
                .stops(&t)
                .into_iter()
                .map(|(a, c)| ((a * 100.0).round(), (c.r * 255.0).round()))
                .collect::<Vec<_>>()
        };
        // Black at -100% to white at 200%: the box shows a third of the ramp, from 1/3 to 2/3
        // gray (85 to 170), not black to white (as clamping both stops to the ends drew it).
        assert_eq!(stops("linear-gradient(#000 -100%, #fff 200%)"), vec![(0.0, 85.0), (100.0, 170.0)]);
        // A hard stop inside is kept; only the ends are cut.
        assert_eq!(
            stops("linear-gradient(to right, #000 -50%, #000 50%, #fff 50%, #fff 150%)"),
            vec![(0.0, 0.0), (50.0, 0.0), (50.0, 255.0), (100.0, 255.0)]
        );
        // A radial gradient's stops past offset 1 grow its shape instead: offset 1 reaches
        // twice as far, and the stops are placed on it.
        let g = Gradient::parse("radial-gradient(circle 50px, #000, #fff 200%)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        assert_eq!(stops("radial-gradient(circle 50px, #000, #fff 200%)"), vec![(0.0, 0.0), (100.0, 255.0)]);
        let GradientGeometry::Radial { radii, .. } = g.geometry(Size::new(200.0, 100.0)) else {
            unreachable!()
        };
        assert_eq!(radii.x, 100.0);
        // Inside the ends, nothing changes.
        assert_eq!(stops("linear-gradient(#000 10%, #fff 90%)"), vec![(10.0, 0.0), (90.0, 255.0)]);
    }

    #[test]
    fn layers_resolve_through_sheets_and_elements() {
        use crate::style::{States, StyleKey, StylePatch, StyleSheet};
        let t = theme();
        let glow = Gradient::ellipse(
            [Pos::CENTER, Pos::Fraction(0.0)],
            [GradientStop::new(ColorRole::Accent).alpha(0.2), GradientStop::new(Color::TRANSPARENT).at(0.6)],
        );
        let mut sheet = StyleSheet::new();
        sheet.rule("page", None, States::NONE, StylePatch::new().background_layers([glow.clone()]));
        let key = StyleKey { widget: "page", variant: "", states: States::NONE };
        let d = StylePatch::defaults(&t);
        assert_eq!(sheet.resolve(&key, &d, &StylePatch::new()).background_layers, vec![glow.clone()]);
        // An element's own layers replace the sheet's; an empty list takes them away.
        let scrim =
            Gradient::linear(180.0, [GradientStop::new(Color::BLACK), GradientStop::new(Color::TRANSPARENT)]);
        let own = StylePatch::new().background_layers([scrim.clone()]);
        assert_eq!(sheet.resolve(&key, &d, &own).background_layers, vec![scrim]);
        assert!(
            sheet.resolve(&key, &d, &StylePatch::new().background_layers([])).background_layers.is_empty()
        );
        // Nothing set: none, and children do not inherit them.
        let other = StyleKey { widget: "box", variant: "", states: States::NONE };
        assert!(sheet.resolve(&other, &d, &StylePatch::new()).background_layers.is_empty());
        // A token style with roles is not plain, and resolves them.
        let s = crate::style::Style::new().background_layers([glow]);
        assert!(!s.is_plain());
        let p = s.resolve(&t);
        let layers = p.background_layers.unwrap_or_default();
        let first = layers.first().and_then(|g| g.stop_list().first()).map(|s| s.color);
        assert_eq!(first, Some(ColorRef::Value(t.colors.accent)));
    }

    #[test]
    fn colors_parse() {
        assert_eq!(
            parse_color("rgba(0, 0, 0, 0.5)").unwrap_or_else(|e| unreachable!("{e:?}")).0,
            ColorRef::Value(Color::new(0.0, 0.0, 0.0, 0.5))
        );
        assert_eq!(
            parse_color("rgb(255 0 0 / 50%)").unwrap_or_else(|e| unreachable!("{e:?}")).0,
            ColorRef::Value(Color::new(1.0, 0.0, 0.0, 0.5))
        );
        assert_eq!(
            parse_color("var(--accent)").unwrap_or_else(|e| unreachable!("{e:?}")),
            (ColorRef::Role(ColorRole::Accent), 1.0)
        );
        let (c, a) = parse_color("color-mix(in srgb, transparent 70%, var(--bg))")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        assert_eq!(c, ColorRef::Role(ColorRole::Bg));
        assert!((a - 0.3).abs() < 1e-6);
        assert!(parse_color("color-mix(in srgb, #fff 50%, #000)").is_err());
        // Nesting goes a few levels, not without end.
        let nested = |levels: usize| {
            let mut css = "var(--bg)".to_owned();
            for _ in 0..levels {
                css = format!("color-mix(in srgb, {css} 50%, transparent)");
            }
            parse_color(&css)
        };
        let twice = nested(2).unwrap_or_else(|e| unreachable!("{e:?}"));
        assert!(twice.0 == ColorRef::Role(ColorRole::Bg) && (twice.1 - 0.25).abs() < 1e-6);
        assert!(nested(10_000).is_err());
        // The same custom name is the same &'static str.
        let (a, b) = (intern("glow"), intern("glow"));
        assert!(a.zip(b).is_some_and(|(a, b)| std::ptr::eq(a, b)));
    }

    #[test]
    fn a_custom_color_name_no_theme_would_have_is_no_role() {
        let long = "x".repeat(MAX_CUSTOM_NAME + 1);
        assert!(Gradient::parse(&format!("linear-gradient(var(--{long}), #000)")).is_err());
        assert!(Gradient::parse("linear-gradient(var(--gold), #000)").is_ok());
    }

    #[test]
    fn pixel_stops_are_measured_along_the_line_of_the_box() {
        let t = theme();
        let g = Gradient::parse("linear-gradient(to right, #000 20px, #f00 3rem, #fff 50%)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        assert!(matches!(g, Gradient::PixelStops { .. }), "{g:?}");
        let at = |w: f32| g.stops_in(&t, Size::new(w, 10.0)).iter().map(|s| s.0).collect::<Vec<_>>();
        // 20 px and 48 px (3rem) are fractions of the line, which the % stop is not.
        assert_eq!(at(200.0), vec![0.1, 0.24, 0.5]);
        assert_eq!(at(400.0), vec![0.05, 0.12, 0.5]);
        // Along a radial gradient's horizontal radius.
        let r = Gradient::parse("radial-gradient(circle 40px at 50% 50%, #000 10px, #fff 40px)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        assert_eq!(
            r.stops_in(&t, Size::new(100.0, 100.0)).iter().map(|s| s.0).collect::<Vec<_>>(),
            vec![0.25, 1.0]
        );
        // A conic gradient has no length to measure.
        assert!(Gradient::parse("conic-gradient(#000 10px, #fff)").is_err());
        // The builder gives the same as the text.
        let built =
            Gradient::linear(90.0, [GradientStop::new(Color::BLACK), GradientStop::new(Color::WHITE)])
                .stop_px(0, 20.0)
                .stop_px(1, 100.0);
        let from_css = Gradient::parse("linear-gradient(90deg, #000 20px, #fff 100px)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        assert_eq!(built.stops_in(&t, Size::new(200.0, 10.0)), from_css.stops_in(&t, Size::new(200.0, 10.0)));
    }

    #[test]
    fn repeating_gradients_repeat_their_period_over_the_box() {
        let t = theme();
        // Stripes: black 0 to 10 px, white 10 to 20 px, over 50 px.
        let g =
            Gradient::parse("repeating-linear-gradient(90deg, #000 0px, #000 10px, #fff 10px, #fff 20px)")
                .unwrap_or_else(|e| unreachable!("{e:?}"));
        assert!(g.is_repeating());
        let stops = g.stops_in(&t, Size::new(50.0, 10.0));
        assert!(stops.windows(2).all(|w| matches!(w, [a, b] if a.0 <= b.0)), "in order: {stops:?}");
        assert_eq!((stops.first().map(|s| s.0), stops.last().map(|s| s.0)), (Some(0.0), Some(1.0)));
        let color_at = |x: f32| {
            let f = x / 50.0;
            let i = stops.iter().position(|s| s.0 > f).unwrap_or(stops.len());
            stops.get(i.saturating_sub(1)).map_or(-1.0, |s| s.1.r)
        };
        for (x, want) in [(5.0, 0.0), (15.0, 1.0), (25.0, 0.0), (35.0, 1.0), (45.0, 0.0)] {
            assert_eq!(color_at(x), want, "at {x} px: {stops:?}");
        }
        // A period that starts before 0 is shifted back to cover the start.
        let off = Gradient::parse("repeating-linear-gradient(90deg, #000 30%, #fff 80%)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        let s = off.stops_in(&t, Size::new(100.0, 10.0));
        assert_eq!(s.first().map(|s| s.0), Some(0.0));
        assert!(
            s.first().is_some_and(|s| (s.1.r - 0.4).abs() < 1e-3),
            "0 is 40% of the way through a period: {s:?}"
        );
        // Radial: the range runs to the farthest corner, which the shape grows to reach.
        let r = Gradient::parse("repeating-radial-gradient(circle 10px at 0 0, #000, #fff 10px)")
            .unwrap_or_else(|e| unreachable!("{e:?}"));
        let size = Size::new(30.0, 40.0);
        let GradientGeometry::Radial { radii, .. } = r.geometry(size) else { unreachable!() };
        assert!((radii.x - 50.0).abs() < 1e-3, "out to the far corner, 50 px: {radii:?}");
        assert_eq!(r.stops_in(&t, size).len(), 10, "five periods of two stops");
    }

    #[test]
    fn a_repeating_gradient_too_fine_to_draw_fills_with_its_average() {
        let t = theme();
        // An empty period, and one that needs a million stops: both the average grey.
        for css in [
            "repeating-linear-gradient(90deg, #000 10px, #fff 10px)",
            "repeating-linear-gradient(90deg, #000 0, #fff 0.001px)",
        ] {
            let g = Gradient::parse(css).unwrap_or_else(|e| unreachable!("{e:?}"));
            let s = g.stops_in(&t, Size::new(1000.0, 10.0));
            assert_eq!(s.len(), 2, "{css}: {s:?}");
            assert!(s.iter().all(|(_, c)| (c.r - 0.5).abs() < 1e-3), "{css}: {s:?}");
        }
    }

    #[test]
    fn slips_of_the_keyboard_say_what_was_meant() {
        let message = |css: &str| match Gradient::parse(css) {
            Err(e) => e.0,
            Ok(g) => unreachable!("{css} parsed: {g:?}"),
        };
        for (css, want) in [
            ("linear-gradiant(#000, #fff)", "did you mean `linear-gradient`?"),
            ("linear-gradient(to rigth, #000, #fff)", "did you mean `right`?"),
            ("radial-gradient(cirlce, #000, #fff)", "did you mean `circle`?"),
            ("radial-gradient(farthest-coner, #000, #fff)", "did you mean `farthest-corner`?"),
            ("linear-gradient(#000, trasparent)", "did you mean `transparent`?"),
            ("linear-gradient(#000, rbg(1, 2, 3))", "did you mean `rgb`?"),
        ] {
            let m = message(css);
            assert!(m.ends_with(want), "{css}: {m}");
        }
        assert!(!message("sparkly-gradient(#000, #fff)").contains("did you mean"));
    }
}
