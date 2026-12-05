//! 3D transforms on elements: an element turned in space and seen in perspective
//! ([`El::transform_3d`]), children sharing one camera ([`El::shared_perspective`]), and the
//! motions built on them (a card flip, tilt on hover, a page turn, a carousel, an overview
//! of windows).
//!
//! A 3D-transformed element is drawn flat into a compositor layer of its own, and the
//! compositor maps that layer onto the screen through the projection: the element is painted
//! once and turns at frame rate without repainting. Hit testing maps the pointer back through
//! the same projection, so what is under the pointer is what the screen shows there, and
//! pointer events reach the element (and everything in it) in its own flat space: a button on
//! a tilted card works as it does on a flat one. Accessibility reports each element's box as
//! the screen shows it (the bounding box of its projected outline).
//!
//! ```
//! use remedy_ui_engine::paint::{Perspective, Transform3d};
//! use remedy_ui_engine::view::motion::{Motion, Spring, Target};
//! # use remedy_ui_engine::view::Ui;
//! # fn demo(ui: &Ui) {
//! let card = ui.el("card").transform_3d(Transform3d::new().perspective(Perspective::Distance(800.0)));
//! // Turn it over.
//! card.animate(Target::RotateY(180.0), Motion::Spring(Spring::smooth(std::time::Duration::from_millis(500))));
//! # }
//! ```

use remedy_ui_core::tree::Dirty;
use remedy_ui_core::{Point, Projective, Rect, Size};

use crate::compositor::Projection;
use crate::paint::{Backface, Origin3d, Perspective, SharedCamera, Transform3d};
use crate::view::element::{El, ElData};
use crate::view::motion::{Motion, Target};

/// The projection of `d`, laid out at `rect` in its parent (whose data and size `parent`
/// gives): `None` without a 3D transform.
pub(crate) fn projection(d: &ElData, rect: Rect, parent: Option<(&ElData, Size)>) -> Option<Projection> {
    let t = d.transform3d.as_deref()?;
    let shared = parent.and_then(|(p, size)| {
        p.shared_camera.map(|(perspective, origin)| SharedCamera::new(perspective, origin, size))
    });
    let m = t.to_projective_shared(rect.size(), rect.min.to_vec2(), shared.as_ref());
    Some(Projection::new(m).backface_hidden(t.backface == Backface::Hidden))
}

/// The map that takes window points to the element's own (flat) window space for hit
/// testing, for an element with projection `p` whose flat box starts at `abs`: one that
/// places nothing when the element shows nothing (its hidden back, edge on, or broken).
pub(crate) fn unproject(p: &Projection, abs: Point) -> Projective {
    const NOTHING: Projective = Projective([0.0; 9]);
    if !p.shows() {
        return NOTHING;
    }
    let forward =
        Projective::translate(-abs.x, -abs.y).then(&p.matrix).then(&Projective::translate(abs.x, abs.y));
    forward.inverse().unwrap_or(NOTHING)
}

impl El {
    /// Turns the element in 3D and sees it in perspective ([`Transform3d`]): it is drawn into a
    /// compositor layer of its own, which turns without repainting. Layout does not move.
    pub fn transform_3d(self, transform: Transform3d) -> Self {
        self.set_transform_3d(transform);
        self
    }

    /// Sets the element's 3D transform ([`El::transform_3d`]). Changing it only moves the
    /// layer: nothing repaints.
    pub fn set_transform_3d(&self, transform: Transform3d) {
        let fresh = {
            let mut i = self.ui.0.borrow_mut();
            let Some(d) = i.els.get_mut(&self.id) else { return };
            if d.transform3d.as_deref() == Some(&transform) {
                return;
            }
            let fresh = d.transform3d.is_none();
            d.transform3d = Some(Box::new(transform));
            i.layers_changed = true;
            if fresh {
                // Its children move into a layer of their own, snapped there.
                i.frame.bounds_stale = true;
            }
            fresh
        };
        if fresh {
            self.ui.mark(self.id, Dirty::PAINT);
        }
        self.ui.request(crate::view::Request::Frame);
    }

    /// Takes the element's 3D transform away: it is drawn flat, in place, again.
    pub fn clear_transform_3d(&self) {
        let had = {
            let mut i = self.ui.0.borrow_mut();
            let had = i.els.get_mut(&self.id).and_then(|d| d.transform3d.take()).is_some();
            if had {
                i.layers_changed = true;
                i.frame.bounds_stale = true;
            }
            had
        };
        if had {
            self.ui.mark(self.id, Dirty::PAINT);
            self.ui.request(crate::view::Request::Frame);
        }
    }

    /// The element's 3D transform as it is now (part way through an animation, it is where
    /// the animation has it), or `None` without one.
    pub fn transform_3d_now(&self) -> Option<Transform3d> {
        self.ui.0.borrow().els.get(&self.id).and_then(|d| d.transform3d.as_deref().copied())
    }

    /// Sees all the children's 3D transforms through one camera, `perspective` from the
    /// element, over its center (see [`El::shared_perspective_origin`]): children turned in
    /// space look like parts of one scene (a carousel, a wall of tiles) rather than each seen
    /// from straight in front. A child with a camera of its own keeps that one.
    pub fn shared_perspective(self, perspective: Perspective) -> Self {
        self.set_shared_camera(|c| c.0 = perspective);
        self
    }

    /// Where over the element the eye of its shared camera is ([`El::shared_perspective`]).
    pub fn shared_perspective_origin(self, origin: Origin3d) -> Self {
        self.set_shared_camera(|c| c.1 = origin);
        self
    }

    fn set_shared_camera(&self, f: impl FnOnce(&mut (Perspective, Origin3d))) {
        let mut i = self.ui.0.borrow_mut();
        if let Some(d) = i.els.get_mut(&self.id) {
            f(d.shared_camera.get_or_insert((Perspective::Auto, Origin3d::CENTER)));
            i.layers_changed = true;
        }
        drop(i);
        self.ui.request(crate::view::Request::Frame);
    }

    /// `window`, a point in window logical pixels, in the element's own space (from its
    /// top-left corner, as it is laid out), through every 3D transform on the way: where on
    /// the element the pointer is. `None` when that point shows no part of it (behind the
    /// eye, or past the horizon of a plane turned away) or the element is not laid out.
    pub fn local_point(&self, window: Point) -> Option<Point> {
        let tree = self.ui.tree();
        let p = tree.unproject_point(self.id, window, true)?;
        let b = tree.bounds(self.id)?;
        Some(Point::new(p.x - b.min.x, p.y - b.min.y))
    }

    /// Tilts the element towards the pointer while it is over it, up to `max_degrees` at
    /// the edges, and settles it flat when the pointer leaves: the card-under-the-finger
    /// effect. It gives the element a 3D transform (see [`El::transform_3d`]).
    pub fn tilt_on_hover(self, max_degrees: f32) -> Self {
        let max = if max_degrees.is_finite() { max_degrees.clamp(-89.0, 89.0) } else { 0.0 };
        if self.transform_3d_now().is_none() {
            self.set_transform_3d(Transform3d::new());
        }
        let el = self.clone();
        let leave = self.clone();
        self.on_pointer(move |e| {
            let (Some(b), Some(p)) = (el.bounds(), el.local_point(e.position)) else { return false };
            if b.width() <= 0.0 || b.height() <= 0.0 {
                return false;
            }
            let nx = (p.x / b.width() * 2.0 - 1.0).clamp(-1.0, 1.0);
            let ny = (p.y / b.height() * 2.0 - 1.0).clamp(-1.0, 1.0);
            let base = el.transform_3d_target();
            let to = base.rotate_y(nx * max).rotate_x(-ny * max);
            el.animate(Target::Transform3d(to), el.ui.motion(crate::view::motion::Pace::Quick));
            false
        })
        .on_hover(move |on| {
            if !on {
                let flat = leave.transform_3d_target().rotate_x(0.0).rotate_y(0.0);
                leave
                    .animate(Target::Transform3d(flat), leave.ui.motion(crate::view::motion::Pace::Standard));
            }
        })
    }

    /// The 3D transform the element has or is animating to, or a new one.
    fn transform_3d_target(&self) -> Transform3d {
        self.transform_3d_now().unwrap_or_default()
    }

    /// Turns the element over about its vertical axis (`front` true shows its front,
    /// false its back) with `motion`: a card flip. Give the front and back children
    /// [`Backface::Hidden`] and the back a half turn of its own ([`flip_back`]) so each shows
    /// on its side.
    pub fn flip_to(&self, front: bool, motion: Motion) {
        if self.transform_3d_now().is_none() {
            self.set_transform_3d(Transform3d::new());
        }
        self.animate(Target::RotateY(if front { 0.0 } else { 180.0 }), motion);
    }
}

/// The transform for the back face of a flipping card ([`El::flip_to`]): turned half way
/// round, so it faces the viewer when the card is turned over, and hidden from the front.
pub const fn flip_back() -> Transform3d {
    Transform3d::new().rotate_y(180.0).backface(Backface::Hidden)
}

/// The transform for the front face of a flipping card ([`El::flip_to`]): hidden once the
/// card is turned over.
pub const fn flip_front() -> Transform3d {
    Transform3d::new().backface(Backface::Hidden)
}

/// A page of a book turned `turned` of the way over (0 flat on the right, 1 flat on the
/// left), hinged on its left edge: a page turn.
pub fn page_turn(turned: f32) -> Transform3d {
    let t = if turned.is_finite() { turned.clamp(0.0, 1.0) } else { 0.0 };
    Transform3d::new().origin(Origin3d::LEFT).rotate_y(-180.0 * t).backface(Backface::Hidden)
}

/// Card `index` of `count` round a carousel `radius` pixels across, turned `spin` degrees:
/// each card stands on the ring, facing out. Give the carousel's parent a
/// [`shared_perspective`](El::shared_perspective) so the ring is seen as one.
pub fn carousel(index: usize, count: usize, radius: f32, spin: f32) -> Transform3d {
    let n = count.max(1) as f32;
    let angle = index as f32 * 360.0 / n + spin;
    Transform3d::new().origin(Origin3d::CENTER.depth(-radius)).rotate_y(angle).backface(Backface::Hidden)
}

/// Window `index` of `count` in a 3D overview switcher (windows fanned out, tilted back),
/// with `selected` brought forward: the transform each window card takes. `spread` is how
/// far apart they stand, in pixels.
pub fn overview(index: usize, count: usize, selected: usize, spread: f32) -> Transform3d {
    let offset = index as f32 - selected.min(count.saturating_sub(1)) as f32;
    let away = offset.abs().min(6.0);
    Transform3d::new()
        .translate(offset * spread, 0.0)
        .depth(-away * spread * 0.6)
        .rotate_y(-offset.clamp(-1.0, 1.0) * 40.0)
        .rotate_x(if offset == 0.0 { 0.0 } else { 6.0 })
}
