//! Perspective and 3D transforms of elements: one projective transform per layer, not a 3D
//! engine (design 17, "3D placement of UI").
//!
//! [`Transform3d`] describes how an element is turned in depth, in the terms people think
//! in: rotations about each axis in degrees, a move in depth, where it pivots and where the
//! camera is. It is plain data: animate it as a whole or a field at a time, compare it, send
//! it anywhere. [`Matrix3d`] is the 4 × 4 matrix it becomes, and the escape hatch for
//! anything the fields do not say.
//!
//! Coordinates follow the screen and CSS: x grows to the right, y downward and z toward the
//! viewer. Lengths are logical pixels.
//!
//! ```
//! use remedy_ui_engine::paint::{Perspective, Transform3d};
//!
//! // A card turned 30° to the right, seen from twice its size away.
//! let turned = Transform3d::new().rotate_y(30.0).perspective(Perspective::Relative(2.0));
//! assert!(!turned.is_identity());
//! ```

use remedy_ui_core::{Projective, Size, Vec2};

/// A 4 × 4 transform of 3D space, row-major, acting on column vectors `(x, y, z, 1)`.
///
/// Flutter's `Matrix4` and CSS `matrix3d()` list the same matrix column by column: build
/// one from those with [`Matrix3d::from_columns`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix3d(pub [f32; 16]);

impl Default for Matrix3d {
    fn default() -> Self {
        Matrix3d::IDENTITY
    }
}

impl Matrix3d {
    /// No change.
    pub const IDENTITY: Matrix3d =
        Matrix3d([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);

    /// The matrix listed row by row.
    pub const fn from_rows(m: [f32; 16]) -> Self {
        Matrix3d(m)
    }

    /// The matrix listed column by column, as CSS `matrix3d(a1, b1, c1, d1, a2, ...)` and
    /// Flutter's `Matrix4(...)` / `Matrix4.storage` list it.
    pub const fn from_columns(c: [f32; 16]) -> Self {
        let [a, b, cc, d, e, f, g, h, i, j, k, l, m, n, o, p] = c;
        Matrix3d([a, e, i, m, b, f, j, n, cc, g, k, o, d, h, l, p])
    }

    /// A move.
    pub const fn translate(x: f32, y: f32, z: f32) -> Self {
        Matrix3d([1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, y, 0.0, 0.0, 1.0, z, 0.0, 0.0, 0.0, 1.0])
    }

    /// A scale about the origin.
    pub const fn scale(x: f32, y: f32, z: f32) -> Self {
        Matrix3d([x, 0.0, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, 0.0, z, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    /// A turn about the x axis by `degrees`: positive tips the top away from the viewer (CSS
    /// `rotateX`).
    pub fn rotate_x(degrees: f32) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        Matrix3d([1.0, 0.0, 0.0, 0.0, 0.0, c, -s, 0.0, 0.0, s, c, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    /// A turn about the y axis by `degrees`: positive turns the right edge away from the
    /// viewer (CSS `rotateY`).
    pub fn rotate_y(degrees: f32) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        Matrix3d([c, 0.0, s, 0.0, 0.0, 1.0, 0.0, 0.0, -s, 0.0, c, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    /// A turn in the screen's plane by `degrees`, clockwise on screen (CSS `rotate`).
    pub fn rotate_z(degrees: f32) -> Self {
        let (s, c) = degrees.to_radians().sin_cos();
        Matrix3d([c, -s, 0.0, 0.0, s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    /// A perspective camera `distance` from the plane z = 0, looking at the origin (CSS
    /// `perspective()`): things nearer than the plane grow, farther ones shrink. A distance
    /// that is not a positive finite number is no perspective.
    pub fn perspective(distance: f32) -> Self {
        let mut m = Matrix3d::IDENTITY;
        if distance.is_finite() && distance > 0.0 {
            m.0[14] = -1.0 / distance;
        }
        m
    }

    /// `self`, then `other`.
    pub fn then(&self, other: &Matrix3d) -> Matrix3d {
        let (a, b) = (other.0.map(f64::from), self.0.map(f64::from));
        let at = |m: &[f64; 16], i: usize| m.get(i).copied().unwrap_or(0.0);
        let mut out = [0.0f32; 16];
        for (k, o) in out.iter_mut().enumerate() {
            let (r, c) = (k / 4, k % 4);
            *o = (0..4).map(|j| at(&a, r * 4 + j) * at(&b, j * 4 + c)).sum::<f64>() as f32;
        }
        Matrix3d(out)
    }

    /// True when every entry is finite.
    pub fn is_finite(&self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }

    /// What the matrix does to the plane z = 0 (where an element lies) seen on the screen:
    /// the projective map from the element's plane to the screen's.
    pub fn to_projective(&self) -> Projective {
        let [m0, m1, _, m3, m4, m5, _, m7, _, _, _, _, m12, m13, _, m15] = self.0;
        Projective([m0, m1, m3, m4, m5, m7, m12, m13, m15])
    }

    /// Where the point `(x, y, z)` goes, before the division by `w`: `[x, y, z, w]`.
    pub fn apply4(&self, [x, y, z]: [f32; 3]) -> [f32; 4] {
        let row = |r: usize| {
            let m = |c: usize| self.0.get(r * 4 + c).copied().unwrap_or(0.0);
            m(0) * x + m(1) * y + m(2) * z + m(3)
        };
        [row(0), row(1), row(2), row(3)]
    }
}

/// How far the camera an element is seen through stands from it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Perspective {
    /// The camera its parent shares with its children ([`El::shared_perspective`]), or two
    /// and a half times the element's larger side when the parent shares none.
    ///
    /// [`El::shared_perspective`]: crate::view::El::shared_perspective
    Auto,
    /// No perspective: depth does not change size (an orthographic view; CSS without
    /// `perspective`).
    None,
    /// The camera this many logical pixels from the screen plane (CSS `perspective`).
    Distance(f32),
    /// The camera this many times the element's larger side away (its parent's, for a shared
    /// perspective): the same look at any size. 2 to 4 reads as natural; below 1 is dramatic.
    Relative(f32),
    /// The camera's vertical field of view over the element (its parent, for a shared
    /// perspective), in degrees: as a 3D tool's camera. 30° to 50° reads as natural.
    FieldOfView(f32),
}

impl Default for Perspective {
    fn default() -> Self {
        Perspective::Auto
    }
}

/// [`Perspective::Auto`] without a shared camera: this many times the larger side.
pub const AUTO_RELATIVE: f32 = 2.5;

impl Perspective {
    /// The camera's distance in logical pixels for a box of `size`, or `None` for no
    /// perspective (and for a broken value). `Auto` is measured as [`AUTO_RELATIVE`].
    pub fn distance(&self, size: Size) -> Option<f32> {
        let side = size.width.max(size.height).max(1.0);
        let d = match *self {
            Perspective::None => return None,
            Perspective::Auto => AUTO_RELATIVE * side,
            Perspective::Distance(d) => d,
            Perspective::Relative(k) => k * side,
            Perspective::FieldOfView(deg) => {
                let half = (deg.clamp(0.1, 179.0) / 2.0).to_radians().tan();
                size.height.max(1.0) / 2.0 / half
            }
        };
        (d.is_finite() && d > 0.0).then_some(d.max(1.0))
    }
}

/// A point of a box: where an element turns about, or where the eye looks from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Origin3d {
    /// Across the box, 0 its left edge and 1 its right (fractions outside reach past it).
    pub x: f32,
    /// Down the box, 0 its top and 1 its bottom.
    pub y: f32,
    /// In depth, logical pixels toward the viewer (negative: behind the box). A card that
    /// turns about a point behind it swings around it: a carousel.
    pub z: f32,
}

impl Default for Origin3d {
    fn default() -> Self {
        Origin3d::CENTER
    }
}

impl Origin3d {
    /// The box's center.
    pub const CENTER: Origin3d = Origin3d { x: 0.5, y: 0.5, z: 0.0 };
    /// Its top-left corner.
    pub const TOP_LEFT: Origin3d = Origin3d { x: 0.0, y: 0.0, z: 0.0 };
    /// The middle of its left edge (a page turning on its spine, a door on its hinges).
    pub const LEFT: Origin3d = Origin3d { x: 0.0, y: 0.5, z: 0.0 };
    /// The middle of its right edge.
    pub const RIGHT: Origin3d = Origin3d { x: 1.0, y: 0.5, z: 0.0 };
    /// The middle of its top edge (a flap falling open).
    pub const TOP: Origin3d = Origin3d { x: 0.5, y: 0.0, z: 0.0 };
    /// The middle of its bottom edge.
    pub const BOTTOM: Origin3d = Origin3d { x: 0.5, y: 1.0, z: 0.0 };

    /// The point at fractions `x`, `y` of the box.
    pub const fn new(x: f32, y: f32) -> Self {
        Origin3d { x, y, z: 0.0 }
    }

    /// The same point moved `z` logical pixels toward the viewer.
    pub const fn depth(self, z: f32) -> Self {
        Origin3d { z, ..self }
    }

    /// Where it is in a box of `size`, in logical pixels.
    pub fn at(&self, size: Size) -> [f32; 3] {
        [self.x * size.width, self.y * size.height, self.z]
    }
}

/// Whether an element turned away from the viewer still shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Backface {
    /// It shows, mirrored (CSS's default).
    #[default]
    Visible,
    /// It disappears, and takes no clicks: the back of one face of a card that flips.
    Hidden,
}

/// How an element is turned in depth and seen: see the [module](self).
///
/// The parts apply in a fixed order, about [`origin`](Self::origin): the scale, then the turn
/// in the screen's plane ([`rotate_z`](Self::rotate_z)), then the tilt about the x axis, then
/// the turn about the y axis (which stays upright on screen, so a card tilted toward you
/// still flips about its vertical axis), then [`matrix`](Self::matrix), then the move. Then
/// the camera looks at the result from [`perspective_origin`](Self::perspective_origin).
/// Every part animates smoothly into another value of itself.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Transform3d {
    /// Turn about the x axis, degrees ([`Matrix3d::rotate_x`]).
    pub rotate_x: f32,
    /// Turn about the y axis, degrees ([`Matrix3d::rotate_y`]).
    pub rotate_y: f32,
    /// Turn in the screen's plane, degrees ([`Matrix3d::rotate_z`]).
    pub rotate_z: f32,
    /// Scale across and down (1 is its laid-out size).
    pub scale: Vec2,
    /// Move across and down, logical pixels.
    pub translate: Vec2,
    /// Move toward the viewer, logical pixels (negative: away).
    pub depth: f32,
    /// What it turns and scales about. Default its center.
    pub origin: Origin3d,
    /// The camera. Default [`Perspective::Auto`].
    pub perspective: Perspective,
    /// Where the eye is, over the element (over its parent, for a shared camera). Default
    /// the center. `z` is not used.
    pub perspective_origin: Origin3d,
    /// Whether it shows turned away. Default [`Backface::Visible`].
    pub backface: Backface,
    /// Any further transform, applied about the origin after the turns and before the move:
    /// the escape hatch. Default none.
    pub matrix: Option<Matrix3d>,
}

impl Default for Transform3d {
    fn default() -> Self {
        Transform3d::IDENTITY
    }
}

impl Transform3d {
    /// No change.
    pub const IDENTITY: Transform3d = Transform3d {
        rotate_x: 0.0,
        rotate_y: 0.0,
        rotate_z: 0.0,
        scale: Vec2 { x: 1.0, y: 1.0 },
        translate: Vec2 { x: 0.0, y: 0.0 },
        depth: 0.0,
        origin: Origin3d::CENTER,
        perspective: Perspective::Auto,
        perspective_origin: Origin3d::CENTER,
        backface: Backface::Visible,
        matrix: None,
    };

    /// No change: start here and set what differs.
    pub const fn new() -> Self {
        Transform3d::IDENTITY
    }

    /// Turned `degrees` about the x axis (positive tips the top away).
    pub const fn rotate_x(self, degrees: f32) -> Self {
        Transform3d { rotate_x: degrees, ..self }
    }

    /// Turned `degrees` about the y axis (positive turns the right edge away).
    pub const fn rotate_y(self, degrees: f32) -> Self {
        Transform3d { rotate_y: degrees, ..self }
    }

    /// Turned `degrees` clockwise in the screen's plane.
    pub const fn rotate_z(self, degrees: f32) -> Self {
        Transform3d { rotate_z: degrees, ..self }
    }

    /// Scaled by `s` across and down.
    pub const fn scale(self, s: f32) -> Self {
        Transform3d { scale: Vec2 { x: s, y: s }, ..self }
    }

    /// Scaled by `x` across and `y` down.
    pub const fn scale_xy(self, x: f32, y: f32) -> Self {
        Transform3d { scale: Vec2 { x, y }, ..self }
    }

    /// Moved `x`, `y` logical pixels across and down.
    pub const fn translate(self, x: f32, y: f32) -> Self {
        Transform3d { translate: Vec2 { x, y }, ..self }
    }

    /// Moved `z` logical pixels toward the viewer (negative: away), which under a camera
    /// makes it larger (smaller).
    pub const fn depth(self, z: f32) -> Self {
        Transform3d { depth: z, ..self }
    }

    /// Turning and scaling about `origin`.
    pub const fn origin(self, origin: Origin3d) -> Self {
        Transform3d { origin, ..self }
    }

    /// Seen through `camera`.
    pub const fn perspective(self, camera: Perspective) -> Self {
        Transform3d { perspective: camera, ..self }
    }

    /// The eye over `origin` of the element (of its parent, for a shared camera).
    pub const fn perspective_origin(self, origin: Origin3d) -> Self {
        Transform3d { perspective_origin: origin, ..self }
    }

    /// Showing or not when turned away.
    pub const fn backface(self, backface: Backface) -> Self {
        Transform3d { backface, ..self }
    }

    /// With `matrix` applied about the origin after the turns (the escape hatch).
    pub const fn matrix(self, matrix: Matrix3d) -> Self {
        Transform3d { matrix: Some(matrix), ..self }
    }

    /// True when it changes nothing (whatever the camera, a flat unmoved element looks the
    /// same through it).
    pub fn is_identity(&self) -> bool {
        self.rotate_x == 0.0
            && self.rotate_y == 0.0
            && self.rotate_z == 0.0
            && self.scale == Vec2::new(1.0, 1.0)
            && self.translate == Vec2::ZERO
            && self.depth == 0.0
            && self.matrix.is_none_or(|m| m == Matrix3d::IDENTITY)
    }

    /// The transform of the element's own space (its box from 0, 0 to `size`) without the
    /// camera: where each of its points goes in 3D, still in its own space. Values that are
    /// not finite count as no change.
    pub fn local(&self, size: Size) -> Matrix3d {
        let f = |v: f32, or: f32| if v.is_finite() { v } else { or };
        let [ox, oy, oz] = self.origin.at(size).map(|v| f(v, 0.0));
        let mut m = Matrix3d::translate(-ox, -oy, -oz)
            .then(&Matrix3d::scale(f(self.scale.x, 1.0), f(self.scale.y, 1.0), 1.0))
            .then(&Matrix3d::rotate_z(f(self.rotate_z, 0.0)))
            .then(&Matrix3d::rotate_x(f(self.rotate_x, 0.0)))
            .then(&Matrix3d::rotate_y(f(self.rotate_y, 0.0)));
        if let Some(extra) = self.matrix.filter(Matrix3d::is_finite) {
            m = m.then(&extra);
        }
        m.then(&Matrix3d::translate(f(self.translate.x, 0.0), f(self.translate.y, 0.0), f(self.depth, 0.0)))
            .then(&Matrix3d::translate(ox, oy, oz))
    }

    /// The camera over a box of `size` (the element's own, or the parent's for a shared
    /// one), looking from this transform's perspective origin: identity for no perspective.
    pub fn camera(perspective: Perspective, origin: Origin3d, size: Size) -> Matrix3d {
        match perspective.distance(size) {
            Some(d) => {
                let [ex, ey, _] = origin.at(size);
                let (ex, ey) = (if ex.is_finite() { ex } else { 0.0 }, if ey.is_finite() { ey } else { 0.0 });
                Matrix3d::translate(-ex, -ey, 0.0)
                    .then(&Matrix3d::perspective(d))
                    .then(&Matrix3d::translate(ex, ey, 0.0))
            }
            None => Matrix3d::IDENTITY,
        }
    }

    /// The whole transform of an element of `size` seen through its own camera, as a map
    /// of its plane in its own space (its box from 0, 0 to `size`, before it is placed).
    pub fn to_projective(&self, size: Size) -> Projective {
        self.local(size)
            .then(&Transform3d::camera(self.perspective, self.perspective_origin, size))
            .to_projective()
    }

    /// [`to_projective`](Self::to_projective) for an element whose parent shares one camera
    /// among its children ([`SharedCamera`]): the element's box sits at `at` in the parent's
    /// box. A transform with a camera of its own ([`Perspective::Auto`] is none) keeps it;
    /// with [`Perspective::None`] it has no camera at all.
    pub fn to_projective_shared(&self, size: Size, at: Vec2, shared: Option<&SharedCamera>) -> Projective {
        match (self.perspective, shared) {
            (Perspective::Auto, Some(cam)) => {
                let camera = Transform3d::camera(cam.perspective, cam.origin, cam.size);
                self.local(size)
                    .then(&Matrix3d::translate(at.x, at.y, 0.0))
                    .then(&camera)
                    .then(&Matrix3d::translate(-at.x, -at.y, 0.0))
                    .to_projective()
            }
            _ => self.to_projective(size),
        }
    }

    /// The same transform `t` of the way from this one to `other` (0 here, 1 there), part by
    /// part. The camera, origins and backface switch halfway when they differ in kind; the
    /// matrix escape hatch is blended entry by entry.
    pub fn lerp(&self, other: &Transform3d, t: f32) -> Transform3d {
        let l = |a: f32, b: f32| a + (b - a) * t;
        let lv = |a: Vec2, b: Vec2| Vec2::new(l(a.x, b.x), l(a.y, b.y));
        let lo = |a: Origin3d, b: Origin3d| Origin3d { x: l(a.x, b.x), y: l(a.y, b.y), z: l(a.z, b.z) };
        let half = t >= 0.5;
        let perspective = match (self.perspective, other.perspective) {
            (Perspective::Distance(a), Perspective::Distance(b)) => Perspective::Distance(l(a, b)),
            (Perspective::Relative(a), Perspective::Relative(b)) => Perspective::Relative(l(a, b)),
            (Perspective::FieldOfView(a), Perspective::FieldOfView(b)) => Perspective::FieldOfView(l(a, b)),
            (a, b) => {
                if half {
                    b
                } else {
                    a
                }
            }
        };
        let matrix = match (self.matrix, other.matrix) {
            (None, None) => None,
            (a, b) => {
                let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
                let mut m = a;
                for (o, (x, y)) in m.0.iter_mut().zip(a.0.iter().zip(b.0.iter())) {
                    *o = l(*x, *y);
                }
                Some(m)
            }
        };
        Transform3d {
            rotate_x: l(self.rotate_x, other.rotate_x),
            rotate_y: l(self.rotate_y, other.rotate_y),
            rotate_z: l(self.rotate_z, other.rotate_z),
            scale: lv(self.scale, other.scale),
            translate: lv(self.translate, other.translate),
            depth: l(self.depth, other.depth),
            origin: lo(self.origin, other.origin),
            perspective,
            perspective_origin: lo(self.perspective_origin, other.perspective_origin),
            backface: if half { other.backface } else { self.backface },
            matrix,
        }
    }
}

impl Transform3d {
    /// Its animatable numbers: rotations, scale, move, depth, origin, the camera's number and
    /// the eye's place.
    pub fn components(&self) -> [f32; 14] {
        let cam = match self.perspective {
            Perspective::Distance(v) | Perspective::Relative(v) | Perspective::FieldOfView(v) => v,
            _ => 0.0,
        };
        [
            self.rotate_x,
            self.rotate_y,
            self.rotate_z,
            self.scale.x,
            self.scale.y,
            self.translate.x,
            self.translate.y,
            self.depth,
            self.origin.x,
            self.origin.y,
            self.origin.z,
            cam,
            self.perspective_origin.x,
            self.perspective_origin.y,
        ]
    }

    /// This transform with its animatable numbers set from `c` (as [`components`](Self::components)
    /// lists them); the camera keeps its kind.
    pub fn with_components(&self, c: &[f32]) -> Transform3d {
        let at = |i: usize, or: f32| c.get(i).copied().unwrap_or(or);
        let perspective = match self.perspective {
            Perspective::Distance(v) => Perspective::Distance(at(11, v)),
            Perspective::Relative(v) => Perspective::Relative(at(11, v)),
            Perspective::FieldOfView(v) => Perspective::FieldOfView(at(11, v)),
            p => p,
        };
        Transform3d {
            rotate_x: at(0, self.rotate_x),
            rotate_y: at(1, self.rotate_y),
            rotate_z: at(2, self.rotate_z),
            scale: Vec2::new(at(3, self.scale.x), at(4, self.scale.y)),
            translate: Vec2::new(at(5, self.translate.x), at(6, self.translate.y)),
            depth: at(7, self.depth),
            origin: Origin3d { x: at(8, self.origin.x), y: at(9, self.origin.y), z: at(10, self.origin.z) },
            perspective,
            perspective_origin: Origin3d {
                x: at(12, self.perspective_origin.x),
                y: at(13, self.perspective_origin.y),
                z: self.perspective_origin.z,
            },
            ..*self
        }
    }
}

/// A camera an element shares with all its children's 3D transforms, so they are seen from
/// one eye, in one space (a carousel's cards, a wall of tiles): where the CSS property
/// `perspective` goes on a parent.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SharedCamera {
    /// How far the eye is.
    pub perspective: Perspective,
    /// Where over the parent's box the eye is.
    pub origin: Origin3d,
    /// The parent's size.
    pub size: Size,
}

impl SharedCamera {
    /// A camera at `perspective`, over `origin` of a parent of `size`.
    pub const fn new(perspective: Perspective, origin: Origin3d, size: Size) -> Self {
        SharedCamera { perspective, origin, size }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use remedy_ui_core::Point;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * ((self.next() >> 40) as f32 / (1u64 << 24) as f32)
        }
        fn wild(&mut self) -> f32 {
            match self.next() % 8 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => f32::NEG_INFINITY,
                3 => 0.0,
                4 => self.range(-1.0e30, 1.0e30),
                5 => f32::MAX,
                _ => self.range(-720.0, 720.0),
            }
        }
    }

    const SIZE: Size = Size { width: 160.0, height: 100.0 };

    #[test]
    fn identity_is_identity() {
        assert!(Transform3d::new().is_identity());
        assert_eq!(Transform3d::new().to_projective(SIZE), Projective::IDENTITY);
    }

    #[test]
    fn css_signs() {
        // +rotate_y turns the right edge away: it is drawn smaller than the left.
        let m = Transform3d::new().rotate_y(30.0).to_projective(SIZE);
        let h = |x: f32| {
            let (Some(a), Some(b)) = (m.apply(Point::new(x, 0.0)), m.apply(Point::new(x, SIZE.height)))
            else {
                unreachable!("in front")
            };
            b.y - a.y
        };
        assert!(h(SIZE.width) < h(0.0));
        // +rotate_x tips the top away: the top edge is drawn shorter than the bottom.
        let m = Transform3d::new().rotate_x(30.0).to_projective(SIZE);
        let w = |y: f32| {
            let (Some(a), Some(b)) = (m.apply(Point::new(0.0, y)), m.apply(Point::new(SIZE.width, y))) else {
                unreachable!("in front")
            };
            b.x - a.x
        };
        assert!(w(0.0) < w(SIZE.height));
    }

    #[test]
    fn a_half_turn_shows_the_back() {
        assert!(!Transform3d::new().rotate_y(180.0).to_projective(SIZE).is_front_facing());
        assert!(Transform3d::new().rotate_y(360.0).to_projective(SIZE).is_front_facing());
        assert!(Transform3d::new().rotate_y(89.0).to_projective(SIZE).is_front_facing());
    }

    #[test]
    fn a_turn_and_its_reverse_cancel() {
        let mut r = Rng(7);
        for _ in 0..500 {
            let a = r.range(-80.0, 80.0);
            let m = Matrix3d::rotate_y(a).then(&Matrix3d::rotate_y(-a));
            for (x, y) in m.0.iter().zip(Matrix3d::IDENTITY.0.iter()) {
                assert!((x - y).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn the_plane_map_matches_the_4x4() {
        let mut r = Rng(11);
        for _ in 0..2_000 {
            let t = Transform3d::new()
                .rotate_x(r.range(-70.0, 70.0))
                .rotate_y(r.range(-70.0, 70.0))
                .rotate_z(r.range(-180.0, 180.0))
                .depth(r.range(-200.0, 100.0))
                .perspective(Perspective::Distance(r.range(300.0, 3000.0)));
            let full = t.local(SIZE).then(&Transform3d::camera(t.perspective, t.perspective_origin, SIZE));
            let m = t.to_projective(SIZE);
            let p = Point::new(r.range(0.0, SIZE.width), r.range(0.0, SIZE.height));
            let [x, y, _, w] = full.apply4([p.x, p.y, 0.0]);
            let Some(q) = m.apply(p) else { continue };
            assert!((x / w - q.x).abs() < 1e-2 && (y / w - q.y).abs() < 1e-2, "{t:?} {p:?}");
        }
    }

    #[test]
    fn lerp_ends_where_it_should() {
        let a = Transform3d::new().rotate_y(10.0).backface(Backface::Visible);
        let b = Transform3d::new().rotate_y(170.0).depth(-40.0).backface(Backface::Hidden);
        assert_eq!(a.lerp(&b, 0.0), a);
        assert_eq!(a.lerp(&b, 1.0), b);
        assert_eq!(a.lerp(&b, 0.5).rotate_y, 90.0);
        assert_eq!(a.with_components(&a.components()), a);
    }

    #[test]
    fn fuzz_nothing_panics_on_any_input() {
        let mut r = Rng(0xDEAD_BEEF);
        for _ in 0..5_000 {
            let mut t = Transform3d::new()
                .rotate_x(r.wild())
                .rotate_y(r.wild())
                .rotate_z(r.wild())
                .scale_xy(r.wild(), r.wild())
                .translate(r.wild(), r.wild())
                .depth(r.wild())
                .origin(Origin3d::new(r.wild(), r.wild()).depth(r.wild()));
            t = match r.next() % 5 {
                0 => t.perspective(Perspective::Distance(r.wild())),
                1 => t.perspective(Perspective::Relative(r.wild())),
                2 => t.perspective(Perspective::FieldOfView(r.wild())),
                3 => t.perspective(Perspective::None),
                _ => t,
            };
            if r.next() % 4 == 0 {
                t = t.matrix(Matrix3d(core::array::from_fn(|_| r.wild())));
            }
            let size = Size::new(r.wild(), r.wild());
            let m = t.to_projective(size);
            let _ = (
                m.inverse(),
                m.map_rect(remedy_ui_core::Rect::new(0.0, 0.0, 10.0, 10.0)),
                m.is_front_facing(),
            );
            let _ = t.lerp(&Transform3d::new(), r.range(0.0, 1.0));
        }
    }
}
