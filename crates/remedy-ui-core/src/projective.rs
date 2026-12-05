//! Projective maps of the plane: what a flat element tilted in depth and seen through a
//! perspective camera becomes on screen.
//!
//! A [`Projective`] is a 3 × 3 matrix acting on homogeneous points `(x, y, 1)`:
//!
//! ```text
//! X = m0·x + m1·y + m2
//! Y = m3·x + m4·y + m5
//! W = m6·x + m7·y + m8          x' = X / W,  y' = Y / W
//! ```
//!
//! `W` is how far in front of the eye a point is (1 on the screen plane, smaller nearer the
//! eye). A point with `W` at or below [`Projective::NEAR`] is behind the eye or in it and has
//! no place on screen: [`Projective::apply`] says so instead of returning a point mirrored
//! through the eye, and [`Projective::map_rect`] clips the part of a box behind the eye away
//! before measuring it. Nothing here panics: degenerate, infinite and NaN matrices map
//! nothing and invert to `None`.

#[cfg(target_os = "none")]
use core_maths::CoreFloat;

use crate::geometry::{Point, Rect};

/// A projective map of the plane (a homography), row-major. See the [module](self).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "geometry-serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Projective(pub [f32; 9]);

impl Default for Projective {
    fn default() -> Self {
        Projective::IDENTITY
    }
}

/// The largest number of corners a box clipped at the near plane keeps (four, plus one per
/// corner the plane cuts off).
const CLIPPED: usize = 8;

impl Projective {
    /// No change.
    pub const IDENTITY: Projective = Projective([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

    /// The nearest a point may be to the eye and still be drawn, as its `W`: 1/1024 of the
    /// way from the eye to the screen plane. Closer points are clipped away.
    pub const NEAR: f32 = 1.0 / 1024.0;

    /// The affine map `x' = a·x + c·y + e`, `y' = b·x + d·y + f` (the order of
    /// `remedy_ui_engine::paint::Affine`).
    pub const fn from_affine([a, b, c, d, e, f]: [f32; 6]) -> Self {
        Projective([a, c, e, b, d, f, 0.0, 0.0, 1.0])
    }

    /// A move.
    pub const fn translate(x: f32, y: f32) -> Self {
        Projective([1.0, 0.0, x, 0.0, 1.0, y, 0.0, 0.0, 1.0])
    }

    /// A scale about the origin.
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Projective([sx, 0.0, 0.0, 0.0, sy, 0.0, 0.0, 0.0, 1.0])
    }

    /// The affine part as `[a, b, c, d, e, f]` (see [`from_affine`](Self::from_affine)), when
    /// the map is affine: its last row is `0 0 w` with `w` positive.
    pub fn to_affine(&self) -> Option<[f32; 6]> {
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.0;
        if m6 != 0.0 || m7 != 0.0 || m8.is_nan() || m8 <= 0.0 || !self.is_finite() {
            return None;
        }
        let k = 1.0 / m8;
        let a = [m0 * k, m3 * k, m1 * k, m4 * k, m2 * k, m5 * k];
        a.iter().all(|v| v.is_finite()).then_some(a)
    }

    /// True when every entry is finite.
    pub fn is_finite(&self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }

    /// True when the map is affine (no perspective): parallel lines stay parallel.
    pub fn is_affine(&self) -> bool {
        self.to_affine().is_some()
    }

    /// `self`, then `other`.
    pub fn then(&self, other: &Projective) -> Projective {
        mul(&other.0, &self.0)
    }

    /// The homogeneous image `[X, Y, W]` of `p` (not divided).
    pub fn apply_homogeneous(&self, p: Point) -> [f32; 3] {
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.0;
        [m0 * p.x + m1 * p.y + m2, m3 * p.x + m4 * p.y + m5, m6 * p.x + m7 * p.y + m8]
    }

    /// Where `p` goes, or `None` when it lands behind the eye (or the map is broken there).
    pub fn apply(&self, p: Point) -> Option<Point> {
        let [x, y, w] = self.apply_homogeneous(p);
        if w.is_nan() || w < Self::NEAR {
            return None;
        }
        let q = Point::new(x / w, y / w);
        (q.x.is_finite() && q.y.is_finite()).then_some(q)
    }

    /// The map that undoes this one, or `None` when it has none (it collapses the plane onto
    /// a line or a point, or is not finite). The inverse keeps `W` positive for points in
    /// front of the eye: `inverse().apply(apply(p))` is `p` for every `p` that `apply` places.
    pub fn inverse(&self) -> Option<Projective> {
        if !self.is_finite() {
            return None;
        }
        let m = self.0.map(f64::from);
        let [a, b, c, d, e, f, g, h, i] = m;
        let co = [
            e * i - f * h,
            c * h - b * i,
            b * f - c * e,
            f * g - d * i,
            a * i - c * g,
            c * d - a * f,
            d * h - e * g,
            b * g - a * h,
            a * e - b * d,
        ];
        let [c0, _, _, c3, _, _, c6, _, _] = co;
        let det = a * c0 + b * c3 + c * c6;
        let scale = m.iter().fold(0.0f64, |s, v| s.max(v.abs()));
        // Singular, relative to the size of its entries.
        if !det.is_finite() || det.abs() <= f64::EPSILON * scale * scale * scale * 64.0 {
            return None;
        }
        let out = co.map(|v| (v / det) as f32);
        out.iter().all(|v| v.is_finite()).then_some(Projective(out))
    }

    /// The determinant: negative when the map mirrors the plane (an element seen from
    /// behind), zero when it collapses it (seen edge on).
    pub fn determinant(&self) -> f32 {
        let [a, b, c, d, e, f, g, h, i] = self.0.map(f64::from);
        (a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)) as f32
    }

    /// True when the side of the plane facing the eye is the front: the map keeps the plane's
    /// orientation where it is in front of the eye. An element seen from behind, edge on, or
    /// through a broken map is not front facing.
    pub fn is_front_facing(&self) -> bool {
        let d = self.determinant();
        d.is_finite() && d > 0.0
    }

    /// The four corners of `r` mapped, in order (top-left, top-right, bottom-right,
    /// bottom-left), or `None` when any lands behind the eye.
    pub fn map_quad(&self, r: Rect) -> Option<[Point; 4]> {
        let [a, b, c, d] = corners(r);
        Some([self.apply(a)?, self.apply(b)?, self.apply(c)?, self.apply(d)?])
    }

    /// The bounding box of `r` mapped, with the part of `r` behind the eye clipped away, or
    /// `None` when all of it is behind the eye (or the map is broken).
    pub fn map_rect(&self, r: Rect) -> Option<Rect> {
        if !self.is_finite()
            || !(r.min.x.is_finite() && r.min.y.is_finite() && r.max.x.is_finite() && r.max.y.is_finite())
        {
            return None;
        }
        let (pts, n) = self.clip_near(r);
        let mut bounds: Option<Rect> = None;
        for p in pts.iter().take(n) {
            // Every corner left is in front: one cut at the near plane may land a rounding
            // error behind it, and still counts (or the box would miss its far reach).
            let [x, y, w] = self.apply_homogeneous(*p);
            let w = w.max(Self::NEAR);
            let q = Point::new(x / w, y / w);
            if q.x.is_finite() && q.y.is_finite() {
                let b = Rect::from_points(q, q);
                bounds = Some(match bounds {
                    Some(r) => Rect::from_points(
                        Point::new(r.min.x.min(b.min.x), r.min.y.min(b.min.y)),
                        Point::new(r.max.x.max(b.max.x), r.max.y.max(b.max.y)),
                    ),
                    None => b,
                });
            }
        }
        bounds
    }

    /// The polygon of `r` in front of the near plane (at most [`CLIPPED`] corners, and how
    /// many), in `r`'s space: Sutherland–Hodgman against `W ≥ NEAR`, which is a line there.
    fn clip_near(&self, r: Rect) -> ([Point; CLIPPED], usize) {
        let [_, _, _, _, _, _, g, h, i] = self.0;
        let w = |p: Point| g * p.x + h * p.y + i - Self::NEAR;
        let mut out = [Point::ZERO; CLIPPED];
        let mut n = 0usize;
        let mut push = |p: Point, out: &mut [Point; CLIPPED]| {
            if let Some(slot) = out.get_mut(n) {
                *slot = p;
                n += 1;
            }
        };
        let c = corners(r);
        for (&a, &b) in c.iter().zip(c.iter().cycle().skip(1)) {
            let (wa, wb) = (w(a), w(b));
            if wa >= 0.0 {
                push(a, &mut out);
            }
            if (wa >= 0.0) != (wb >= 0.0) {
                let t = wa / (wa - wb);
                if t.is_finite() {
                    push(Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t), &mut out);
                }
            }
        }
        (out, n)
    }

    /// How much the map magnifies lengths at `p`, at most over all directions (the largest
    /// singular value of its derivative there), or `None` behind the eye.
    pub fn magnification_at(&self, p: Point) -> Option<f32> {
        let [m0, m1, _, m3, m4, _, m6, m7, _] = self.0;
        let [x, y, w] = self.apply_homogeneous(p);
        if w.is_nan() || w < Self::NEAR {
            return None;
        }
        let (u, v) = (x / w, y / w);
        // d(u, v)/d(x, y).
        let (a, b, c, d) = ((m0 - u * m6) / w, (m1 - u * m7) / w, (m3 - v * m6) / w, (m4 - v * m7) / w);
        let s = largest_singular(a, b, c, d);
        s.is_finite().then_some(s)
    }
}

/// The largest singular value of `[[a, b], [c, d]]`.
pub(crate) fn largest_singular(a: f32, b: f32, c: f32, d: f32) -> f32 {
    let p = a * a + b * b + c * c + d * d;
    let q = a * d - b * c;
    let disc = (p * p - 4.0 * q * q).max(0.0).sqrt();
    ((p + disc) / 2.0).max(0.0).sqrt()
}

fn corners(r: Rect) -> [Point; 4] {
    [r.min, Point::new(r.max.x, r.min.y), r.max, Point::new(r.min.x, r.max.y)]
}

/// `a · b`.
fn mul(a: &[f32; 9], b: &[f32; 9]) -> Projective {
    let a = a.map(f64::from);
    let b = b.map(f64::from);
    let mut out = [0.0f32; 9];
    for (k, o) in out.iter_mut().enumerate() {
        let (r, c) = (k / 3, k % 3);
        let at = |m: &[f64; 9], i: usize| m.get(i).copied().unwrap_or(0.0);
        *o = (at(&a, r * 3) * at(&b, c)
            + at(&a, r * 3 + 1) * at(&b, 3 + c)
            + at(&a, r * 3 + 2) * at(&b, 6 + c)) as f32;
    }
    Projective(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tilt: the right edge 200 units away, seen from 800 units.
    fn tilt() -> Projective {
        // x' = x / w, w = 1 + x / 800 · 0.25
        Projective([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.25 / 800.0, 0.0, 1.0])
    }

    #[test]
    fn identity_and_affine_round_trip() {
        let p = Point::new(3.0, -7.0);
        assert_eq!(Projective::IDENTITY.apply(p), Some(p));
        let a = [2.0, 0.5, -0.25, 3.0, 10.0, -4.0];
        assert_eq!(Projective::from_affine(a).to_affine(), Some(a));
        assert!(!tilt().is_affine());
    }

    #[test]
    fn inverse_undoes() {
        let m = tilt().then(&Projective::translate(40.0, 12.0));
        let Some(inv) = m.inverse() else { unreachable!("invertible") };
        for (x, y) in [(0.0, 0.0), (100.0, 50.0), (-80.0, 300.0)] {
            let p = Point::new(x, y);
            let Some(back) = m.apply(p).and_then(|q| inv.apply(q)) else { unreachable!("in front") };
            assert!((back.x - x).abs() < 1e-2 && (back.y - y).abs() < 1e-2, "{back:?} vs {p:?}");
        }
    }

    #[test]
    fn broken_maps_map_nothing() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let m = Projective([bad, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
            assert!(m.inverse().is_none());
            assert!(m.map_rect(Rect::new(0.0, 0.0, 1.0, 1.0)).is_none());
            assert!(!m.is_front_facing());
        }
        assert!(Projective([0.0; 9]).inverse().is_none());
        assert!(Projective([0.0; 9]).apply(Point::ZERO).is_none());
    }

    #[test]
    fn the_part_behind_the_eye_is_clipped() {
        // w = 1 - x / 100: everything right of x = 100 is behind the eye.
        let m = Projective([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -0.01, 0.0, 1.0]);
        let Some(b) = m.map_rect(Rect::new(0.0, 0.0, 200.0, 10.0)) else { unreachable!("part in front") };
        assert!(b.min.x == 0.0 && b.max.x.is_finite() && b.max.x > 1000.0, "{b:?}");
        assert!(m.map_rect(Rect::new(150.0, 0.0, 200.0, 10.0)).is_none());
        assert!(m.map_quad(Rect::new(0.0, 0.0, 200.0, 10.0)).is_none());
    }

    #[test]
    fn mirrored_is_back_facing() {
        assert!(Projective::IDENTITY.is_front_facing());
        assert!(!Projective::scale(-1.0, 1.0).is_front_facing());
        assert!(!Projective::scale(0.0, 1.0).is_front_facing());
    }

    #[test]
    fn magnification_of_a_scale() {
        let m = Projective::scale(2.0, 0.5);
        assert_eq!(m.magnification_at(Point::new(5.0, 5.0)), Some(2.0));
    }

    /// A small deterministic generator (no dependency): xorshift64*.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        /// Uniform in [lo, hi).
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            lo + (hi - lo) * ((self.next() >> 40) as f32 / (1u64 << 24) as f32)
        }
        /// Anything: ordinary values, huge and tiny ones, zero, NaN and infinities.
        fn wild(&mut self) -> f32 {
            match self.next() % 10 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => f32::NEG_INFINITY,
                3 => 0.0,
                4 => self.range(-1.0e30, 1.0e30),
                5 => self.range(-1.0e-30, 1.0e-30),
                6 => f32::MAX,
                7 => f32::MIN_POSITIVE,
                _ => self.range(-1000.0, 1000.0),
            }
        }
    }

    #[test]
    fn fuzz_nothing_panics_on_any_input() {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..20_000 {
            let m = Projective(core::array::from_fn(|_| r.wild()));
            let p = Point::new(r.wild(), r.wild());
            let rect = Rect::new(r.wild(), r.wild(), r.wild(), r.wild());
            let _ = (m.apply(p), m.apply_homogeneous(p), m.inverse(), m.determinant(), m.is_front_facing());
            let _ = (m.map_quad(rect), m.map_rect(rect), m.magnification_at(p), m.to_affine(), m.is_finite());
            let _ = m.then(&m);
            if let Some(b) = m.map_rect(rect) {
                assert!(
                    b.min.x.is_finite() && b.min.y.is_finite() && b.max.x.is_finite() && b.max.y.is_finite()
                );
            }
            if let Some(q) = m.apply(p) {
                assert!(q.x.is_finite() && q.y.is_finite());
            }
        }
    }

    /// A random perspective view of a plane: what a 3D transform gives.
    fn view(r: &mut Rng) -> Projective {
        let (a, b) = (r.range(-1.2, 1.2), r.range(-1.2, 1.2));
        let d = r.range(200.0, 2000.0);
        let (sa, ca, sb, cb) = (a.sin(), a.cos(), b.sin(), b.cos());
        // Turned about y by a, then about x by b, seen from d (rows: x, y, w).
        Projective([
            ca,
            sa * sb,
            r.range(-50.0, 50.0),
            0.0,
            cb,
            r.range(-50.0, 50.0),
            -sa / d,
            ca * sb / d,
            1.0,
        ])
    }

    #[test]
    fn fuzz_inverse_round_trips_and_boxes_hold_their_points() {
        let mut r = Rng(42);
        for _ in 0..5_000 {
            let m = view(&mut r);
            let Some(inv) = m.inverse() else { continue };
            let rect = Rect::new(
                r.range(-300.0, 0.0),
                r.range(-300.0, 0.0),
                r.range(1.0, 300.0),
                r.range(1.0, 300.0),
            );
            let bbox = m.map_rect(rect);
            for _ in 0..8 {
                let p = Point::new(r.range(rect.min.x, rect.max.x), r.range(rect.min.y, rect.max.y));
                let Some(q) = m.apply(p) else { continue };
                let Some(back) = inv.apply(q) else { unreachable!("{m:?}: {p:?} came back behind the eye") };
                let tol = 1e-3 * (1.0 + p.x.abs().max(p.y.abs()));
                assert!((back.x - p.x).abs() < tol && (back.y - p.y).abs() < tol, "{m:?} {p:?} {back:?}");
                let Some(b) = bbox else { unreachable!("a point shows, so the box does") };
                let slack = 1e-3 * (1.0 + q.x.abs().max(q.y.abs()));
                assert!(
                    q.x >= b.min.x - slack
                        && q.x <= b.max.x + slack
                        && q.y >= b.min.y - slack
                        && q.y <= b.max.y + slack,
                    "{q:?} outside {b:?}"
                );
            }
            assert_eq!(m.is_front_facing(), m.determinant() > 0.0);
        }
    }
}
