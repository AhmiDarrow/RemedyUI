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

use std::collections::HashMap;

use remedy_ui_core::tree::{Dirty, ElementId, Tree};
use remedy_ui_core::{Point, Projective, Rect, Size, Vec2};

use crate::compositor::Projection;
use crate::paint::{Backface, Matrix3d, Origin3d, Perspective, SharedCamera, Transform3d};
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

/// True when `d` opens a 3D space its turned children share ([`El::preserve_3d`]): it is
/// turned, preserves 3D, and has nothing that makes it one flat picture, as on the web (an
/// opacity below 1, glass, a filter, scrolling).
pub(crate) fn opens_space(d: &ElData) -> bool {
    let s = &d.resolved;
    d.preserve3d
        && d.transform3d.is_some()
        && !d.scroll
        && s.opacity >= 1.0
        && s.backdrop_blur <= 0.0
        && !s.drop_shadow.is_visible()
        && s.blur <= 0.0
        && s.color_matrix.is_identity()
}

/// A turned element in a 3D space an ancestor opened ([`opens_space`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct InSpace {
    /// Its projection, from its own box (0, 0 to its size) to where its flat box would be.
    pub(crate) projection: Projection,
    /// Its flat box's corner, from the space's root element's.
    pub(crate) offset: Vec2,
    /// The element whose space it is in (the outermost that opens one).
    pub(crate) root: ElementId,
    /// How far towards the viewer its center is in that space, before the camera.
    pub(crate) depth: f32,
}

/// Where `id` is in a 3D space its parent (and maybe theirs) opened: its transform composed in
/// 3D with each ancestor's, up to the outermost one that opens a space, then seen through that
/// one's camera. `None` when its parent opens no space or it is not turned. `rects` holds each
/// element's box in its parent.
pub(crate) fn in_space(
    els: &HashMap<ElementId, ElData>,
    tree: &Tree,
    rects: &HashMap<ElementId, Rect>,
    id: ElementId,
) -> Option<InSpace> {
    let d = els.get(&id)?;
    let t = d.transform3d.as_deref()?;
    let mut chain = vec![id];
    let mut at = tree.parent(id);
    while let Some(p) = at {
        if !els.get(&p).is_some_and(opens_space) {
            break;
        }
        chain.push(p);
        at = tree.parent(p);
    }
    if chain.len() < 2 {
        return None;
    }
    let root = *chain.last()?;
    let rd = els.get(&root)?;
    let rt = rd.transform3d.as_deref()?;
    let rr = *rects.get(&root)?;
    let shared = tree.parent(root).and_then(|p| {
        let pd = els.get(&p)?;
        let size = rects.get(&p).map_or(Size::ZERO, |r| r.size());
        pd.shared_camera.map(|(perspective, origin)| SharedCamera::new(perspective, origin, size))
    });
    // The root's camera, as its own projection has it.
    let camera = match (rt.perspective, shared) {
        (Perspective::Auto, Some(cam)) => {
            let at = rr.min.to_vec2();
            Matrix3d::translate(at.x, at.y, 0.0)
                .then(&Transform3d::camera(cam.perspective, cam.origin, cam.size))
                .then(&Matrix3d::translate(-at.x, -at.y, 0.0))
        }
        _ => Transform3d::camera(rt.perspective, rt.perspective_origin, rr.size()),
    };
    // From each element's box to the root's space, before the camera.
    let mut into_root = rt.local(rr.size());
    let mut offset = Vec2::ZERO;
    for el in chain.iter().rev().skip(1) {
        let et = els.get(el)?.transform3d.as_deref()?;
        let er = *rects.get(el)?;
        offset = offset + er.min.to_vec2();
        // In a space, `Auto` is the space's camera; a camera of its own set explicitly is part
        // of its transform (as CSS's `perspective()` function).
        let own = match et.perspective {
            Perspective::Auto => Matrix3d::IDENTITY,
            p => Transform3d::camera(p, et.perspective_origin, er.size()),
        };
        into_root = et
            .local(er.size())
            .then(&own)
            .then(&Matrix3d::translate(er.min.x, er.min.y, 0.0))
            .then(&into_root);
    }
    let size = rects.get(&id)?.size();
    let m = into_root.then(&camera).then(&Matrix3d::translate(-offset.x, -offset.y, 0.0));
    if !m.is_finite() {
        return None;
    }
    Some(InSpace {
        projection: Projection::new(m.to_projective()).backface_hidden(t.backface == Backface::Hidden),
        offset,
        root,
        depth: center_depth(&into_root, size),
    })
}

/// How far towards the viewer the center of a box of `size` goes through `m`.
pub(crate) fn center_depth(m: &Matrix3d, size: Size) -> f32 {
    let [_, _, z, w] = m.apply4([size.width / 2.0, size.height / 2.0, 0.0]);
    let depth = if w.abs() > f32::EPSILON { z / w } else { z };
    if depth.is_finite() { depth } else { 0.0 }
}

/// The depth of the center of the root of a 3D space ([`opens_space`]) in its own space.
pub(crate) fn root_depth(d: &ElData, size: Size) -> f32 {
    d.transform3d.as_deref().map_or(0.0, |t| center_depth(&t.local(size), size))
}

/// The forward map of projection `p` in window coordinates, for an element whose flat box
/// starts at `abs`.
pub(crate) fn forward(p: &Projection, abs: Point) -> Projective {
    Projective::translate(-abs.x, -abs.y).then(&p.matrix).then(&Projective::translate(abs.x, abs.y))
}

/// The hit-testing map of an element in a shared 3D space: from its parent's flat window space
/// (where the pointer is once the parent's map has taken it there) to its own, given the
/// parent's forward map (`parent`) and its own projection at `abs`. Nothing is placed while it
/// shows nothing.
pub(crate) fn unproject_in(parent: &Projective, p: &Projection, abs: Point) -> Projective {
    const NOTHING: Projective = Projective([0.0; 9]);
    if !p.shows() {
        return NOTHING;
    }
    forward(p, abs).inverse().map_or(NOTHING, |inv| parent.then(&inv))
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

    /// Whether its turned children share its 3D space ([`El::preserve_3d`]).
    pub fn preserves_3d(&self) -> bool {
        self.ui.0.borrow().els.get(&self.id).is_some_and(|d| d.preserve3d)
    }

    /// Lets its turned children share its 3D space (CSS `transform-style: preserve-3d`): each
    /// is turned in 3D on top of this element's turn and seen through this element's camera,
    /// instead of being drawn flat into it, and they are drawn farthest first (planes are not
    /// split where they cross). Only an element that is itself turned opens a space, and an
    /// opacity below 1, glass, a filter or scrolling make it flat again, as on the web.
    pub fn preserve_3d(self, preserve: bool) -> Self {
        let mut i = self.ui.0.borrow_mut();
        if let Some(d) = i.els.get_mut(&self.id)
            && d.preserve3d != preserve
        {
            d.preserve3d = preserve;
            i.layers_changed = true;
        }
        drop(i);
        self.ui.request(crate::view::Request::Frame);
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

/// A face of a cube ([`cube_face`], [`cube`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CubeFace {
    /// Towards the viewer.
    Front,
    /// The right side.
    Right,
    /// Away from the viewer, facing out the back.
    Back,
    /// The left side.
    Left,
    /// The top.
    Top,
    /// The bottom.
    Bottom,
}

impl CubeFace {
    /// Every face, in the order [`cube`] takes them.
    pub const ALL: [CubeFace; 6] =
        [CubeFace::Front, CubeFace::Right, CubeFace::Back, CubeFace::Left, CubeFace::Top, CubeFace::Bottom];
}

/// The transform that stands a `size` × `size` element as `face` of a cube `size` across
/// centered on it, facing out, in a parent that [preserves 3D](El::preserve_3d) (the faces
/// laid over each other in the parent's box). Turn the parent to turn the cube.
pub fn cube_face(face: CubeFace, size: f32) -> Transform3d {
    let h = if size.is_finite() { size.max(0.0) / 2.0 } else { 0.0 };
    match face {
        CubeFace::Front => Transform3d::new().depth(h),
        CubeFace::Right => Transform3d::new().rotate_y(90.0).translate(h, 0.0),
        CubeFace::Back => Transform3d::new().rotate_y(180.0).depth(-h),
        CubeFace::Left => Transform3d::new().rotate_y(-90.0).translate(-h, 0.0),
        CubeFace::Top => Transform3d::new().rotate_x(90.0).translate(0.0, -h),
        CubeFace::Bottom => Transform3d::new().rotate_x(-90.0).translate(0.0, h),
    }
}

/// Side `index` of a prism of `count` sides, each `width` wide, standing round the vertical
/// axis and facing out, turned `spin` degrees, in a parent that [preserves 3D](El::preserve_3d)
/// (sides laid over each other in the parent's box): a carousel whose cards sort by depth with
/// their neighbors, a rotating banner. With 4 sides of the parent's width it is a cube without
/// a top and bottom.
pub fn prism_side(index: usize, count: usize, width: f32, spin: f32) -> Transform3d {
    let n = count.max(3) as f32;
    let w = if width.is_finite() { width.max(0.0) } else { 0.0 };
    // The distance from the axis to each side's middle.
    let apothem = w / 2.0 / (std::f32::consts::PI / n).tan();
    let angle = index as f32 * 360.0 / n + if spin.is_finite() { spin } else { 0.0 };
    Transform3d::new().origin(Origin3d::CENTER.depth(-apothem)).depth(apothem).rotate_y(angle)
}

/// A cube `size` across: a `size` × `size` element that [preserves 3D](El::preserve_3d), with
/// `faces` stood as its faces in [`CubeFace::ALL`]'s order (front, right, back, left, top,
/// bottom), each sized to the cube and laid over the others. Turn the element it returns
/// (`set_transform_3d`, `animate`, `tilt_on_hover`) to turn the cube; give it a perspective of
/// its own (`Transform3d::perspective`) or its parent a
/// [`shared_perspective`](El::shared_perspective).
pub fn cube(ui: &crate::view::Ui, size: f32, faces: [El; 6]) -> El {
    let px = remedy_ui_core::layout::Length::Px(size);
    let mut cube = ui
        .el("cube")
        .layout(|l| {
            l.width = px;
            l.height = px;
        })
        .preserve_3d(true);
    cube.set_transform_3d(Transform3d::new());
    for (face, el) in CubeFace::ALL.into_iter().zip(faces) {
        let el = el.layout(|l| {
            l.position = remedy_ui_core::layout::Position::Absolute;
            l.width = px;
            l.height = px;
        });
        el.set_transform_3d(cube_face(face, size));
        cube = cube.child(el);
    }
    cube
}
