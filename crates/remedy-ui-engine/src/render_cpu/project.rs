//! Projected layers ([`CompositeOp::PushProjection`](crate::compositor::CompositeOp)): a
//! picture drawn flat, mapped onto the frame through a projective transform.
//!
//! Mapping is done backwards: each frame pixel's center is taken through the inverse map to
//! the picture, where the picture is sampled. That is exact perspective-correct sampling with
//! nothing to subdivide, and a pixel whose center is behind the eye simply draws nothing.
//!
//! Sampling is anisotropic. Where the picture is magnified it is read bilinearly. Where it
//! is shrunk (a plane turned steeply away), the pixel's footprint in the picture, from the
//! map's derivative there, is a long thin ellipse: up to [`MAX_TAPS`] trilinear samples are
//! taken along its long axis, each from the mipmap level its short axis calls for. That keeps
//! text on a card readable at angles where plain bilinear sampling shimmers and mipmapping
//! alone blurs. The picture has transparency all around it, so its edges come out
//! antialiased by the same sampling.
//!
//! The arithmetic here is what the GPU's shader runs (`render_gpu::project`), operation for
//! operation in `f32` on 0–255 channel values, so both renderers draw the same pixels.

use remedy_ui_core::Projective;

/// The most samples one pixel takes along its footprint.
pub(crate) const MAX_TAPS: u32 = 8;

/// The largest `1 / W` a sampled point may have: points nearer the eye than
/// [`Projective::NEAR`] are not drawn.
pub(crate) const FAR_Q: f32 = 1.0 / Projective::NEAR;

/// A picture and its mipmap levels, each half the size of the one before (rounded up, as
/// [`halve`](crate::render_cpu::mip::halve) makes them), premultiplied RGBA8.
pub(crate) struct Levels {
    pub(crate) levels: Vec<(u32, u32, Vec<u8>)>,
}

impl Levels {
    /// The picture `pixels` of `w` × `h`, with every level below it down to 1 × 1, or as many
    /// as `max` (0: the picture alone).
    pub(crate) fn new(w: u32, h: u32, pixels: Vec<u8>, max: usize) -> Self {
        let mut levels = Levels { levels: vec![(w, h, pixels)] };
        levels.ensure(max);
        levels
    }

    /// Builds levels until there are `max` below the picture (or 1 × 1 is reached).
    pub(crate) fn ensure(&mut self, max: usize) {
        while self.levels.len() <= max {
            let Some((lw, lh, px)) = self.levels.last() else { return };
            if *lw <= 1 && *lh <= 1 {
                return;
            }
            let next = crate::render_cpu::mip::halve(*lw, *lh, px);
            self.levels.push(next);
        }
    }

    /// Bytes held.
    pub(crate) fn bytes(&self) -> usize {
        self.levels.iter().map(|(_, _, p)| p.len()).sum()
    }

    /// Texel `(x, y)` of level `k` as 0–255 values; transparent outside it.
    #[inline]
    fn texel(&self, k: usize, x: i32, y: i32) -> [f32; 4] {
        let Some((w, h, px)) = self.levels.get(k) else { return [0.0; 4] };
        if x < 0 || y < 0 || x as u32 >= *w || y as u32 >= *h {
            return [0.0; 4];
        }
        let i = (y as usize * *w as usize + x as usize) * 4;
        match px.get(i..i + 4) {
            Some(&[r, g, b, a]) => [f32::from(r), f32::from(g), f32::from(b), f32::from(a)],
            _ => [0.0; 4],
        }
    }

    /// Level `k` read bilinearly at `(u, v)`, in that level's pixels (pixel centers at
    /// halves).
    #[inline]
    fn bilinear(&self, k: usize, u: f32, v: f32) -> [f32; 4] {
        let (x, y) = (u - 0.5, v - 0.5);
        let (fx0, fy0) = (x.floor(), y.floor());
        let (fx, fy) = (x - fx0, y - fy0);
        // Far outside, `as` saturates; texel() is transparent there.
        let (x0, y0) = (fx0.clamp(-1.0e9, 1.0e9) as i32, fy0.clamp(-1.0e9, 1.0e9) as i32);
        let a = self.texel(k, x0, y0);
        let b = self.texel(k, x0.saturating_add(1), y0);
        let c = self.texel(k, x0, y0.saturating_add(1));
        let d = self.texel(k, x0.saturating_add(1), y0.saturating_add(1));
        let mut out = [0.0f32; 4];
        for (i, o) in out.iter_mut().enumerate() {
            let at = |p: &[f32; 4]| p.get(i).copied().unwrap_or(0.0);
            let top = at(&a) + (at(&b) - at(&a)) * fx;
            let bottom = at(&c) + (at(&d) - at(&c)) * fx;
            *o = top + (bottom - top) * fy;
        }
        out
    }

    /// The picture read at `(u, v)` (its level-0 pixels) from level of detail `lod` (0 the
    /// picture, 1 the level half its size), blending the two levels around it.
    #[inline]
    fn trilinear(&self, u: f32, v: f32, lod: f32, top: f32) -> [f32; 4] {
        let lod = lod.clamp(0.0, top);
        let l0 = lod.floor();
        let f = lod - l0;
        let k0 = l0 as usize;
        let s0 = 1.0 / (1u32 << k0.min(31)) as f32;
        let a = self.bilinear(k0, u * s0, v * s0);
        if f <= 0.0 {
            return a;
        }
        let s1 = s0 * 0.5;
        let b = self.bilinear(k0 + 1, u * s1, v * s1);
        let mut out = a;
        for (o, (x, y)) in out.iter_mut().zip(a.iter().zip(b.iter())) {
            *o = x + (y - x) * f;
        }
        out
    }
}

/// The color of frame pixel `(x, y)` (its center), with `inv` mapping frame pixels to the
/// picture's: premultiplied RGBA8, transparent where nothing of the picture is.
#[inline]
pub(crate) fn sample(levels: &Levels, inv: &[f32; 9], x: f32, y: f32, top: f32) -> [u8; 4] {
    let [g0, g1, g2, g3, g4, g5, g6, g7, g8] = *inv;
    let q = g6 * x + g7 * y + g8;
    if !(q > 0.0 && q < FAR_Q) {
        return [0; 4];
    }
    let u = (g0 * x + g1 * y + g2) / q;
    let v = (g3 * x + g4 * y + g5) / q;
    if !(u.is_finite() && v.is_finite()) {
        return [0; 4];
    }
    // The footprint: how far the picture moves for a pixel's step across and down.
    let ux = (g0 - u * g6) / q;
    let uy = (g1 - u * g7) / q;
    let vx = (g3 - v * g6) / q;
    let vy = (g4 - v * g7) / q;
    let la = (ux * ux + vx * vx).sqrt();
    let lb = (uy * uy + vy * vy).sqrt();
    let (major, minor) = if la >= lb { (la, lb) } else { (lb, la) };
    let c = if major <= 1.0 {
        levels.bilinear(0, u, v)
    } else {
        let taps = (major / minor.max(1.0)).ceil().clamp(1.0, MAX_TAPS as f32);
        let lod = (major / taps).max(minor).max(1.0).log2();
        let (ax, ay) = if la >= lb { (ux, vx) } else { (uy, vy) };
        let n = taps as u32;
        let mut sum = [0.0f32; 4];
        for i in 0..n {
            let t = (i as f32 + 0.5) / taps - 0.5;
            let s = levels.trilinear(u + t * ax, v + t * ay, lod, top);
            for (o, v) in sum.iter_mut().zip(s.iter()) {
                *o += v;
            }
        }
        sum.map(|v| v / taps)
    };
    c.map(|v| (v.clamp(0.0, 255.0) + 0.5) as u8)
}

/// How many mipmap levels below the picture mapping it through `matrix` (picture to frame)
/// over the frame area `region` can read: from the most it shrinks the picture there.
pub(crate) fn levels_needed(matrix: &Projective, region: remedy_ui_core::Rect, w: u32, h: u32) -> usize {
    let Some(inv) = matrix.inverse() else { return 0 };
    let r = region;
    let corners = [
        r.min,
        remedy_ui_core::Point::new(r.max.x, r.min.y),
        r.max,
        remedy_ui_core::Point::new(r.min.x, r.max.y),
        r.center(),
    ];
    // How much the inverse magnifies: how many picture pixels a frame pixel spans.
    let most = corners.iter().filter_map(|c| inv.magnification_at(*c)).fold(1.0f32, f32::max);
    let need = most.log2().ceil().max(0.0) as usize + 1;
    need.min(crate::render_cpu::mip::level_count(w, h))
}

/// Maps `levels` onto `out` (premultiplied RGBA8, `ow` × `oh`, whose top-left pixel is frame
/// pixel `origin`), with `inv` taking frame pixels to the picture's, reading levels down to
/// `top`. Large areas are split across threads by rows.
pub(crate) fn warp(levels: &Levels, inv: &Projective, out: &mut [u8], ow: u32, origin: (f32, f32), top: usize) {
    let top = top.min(levels.levels.len().saturating_sub(1)) as f32;
    let row = ow as usize * 4;
    if row == 0 {
        return;
    }
    let m = inv.0;
    let rows = out.len() / row;
    let fill = |chunk: &mut [u8], first: usize| {
        for (j, line) in chunk.chunks_exact_mut(row).enumerate() {
            let y = origin.1 + (first + j) as f32 + 0.5;
            for (i, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *px = sample(levels, &m, origin.0 + i as f32 + 0.5, y, top);
            }
        }
    };
    // Threads pay for themselves on larger areas only.
    const PER_THREAD: usize = 64 * 1024;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let pixels = rows * ow as usize;
    if threads < 2 || pixels < 2 * PER_THREAD {
        fill(out, 0);
        return;
    }
    let n = threads.min(pixels / PER_THREAD).max(1);
    let per = rows.div_ceil(n);
    std::thread::scope(|s| {
        for (k, chunk) in out.chunks_mut(per * row).enumerate() {
            s.spawn(move || fill(chunk, k * per));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> Levels {
        let px: Vec<u8> = (0..w * h).flat_map(|_| c).collect();
        Levels::new(w, h, px, 16)
    }

    #[test]
    fn identity_maps_pixel_for_pixel() {
        let px: Vec<u8> = (0..16u32).flat_map(|i| [i as u8 * 10, 0, 0, 255]).collect();
        let l = Levels::new(4, 4, px.clone(), 0);
        let mut out = vec![0u8; 64];
        warp(&l, &Projective::IDENTITY, &mut out, 4, (0.0, 0.0), 0);
        assert_eq!(out, px);
    }

    #[test]
    fn behind_the_eye_draws_nothing() {
        let l = solid(8, 8, [255, 255, 255, 255]);
        // q = -1 everywhere: all behind the eye.
        let m = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0];
        assert_eq!(sample(&l, &m, 2.0, 2.0, 0.0), [0; 4]);
        let nan = [f32::NAN; 9];
        assert_eq!(sample(&l, &nan, 2.0, 2.0, 0.0), [0; 4]);
    }

    #[test]
    fn shrunk_far_reads_the_average() {
        // A 64 × 64 checkerboard shown 8 times smaller: grey, not aliased black or white.
        let px: Vec<u8> = (0..64u32 * 64)
            .flat_map(|i| if (i % 64 + i / 64) % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] })
            .collect();
        let l = Levels::new(64, 64, px, 16);
        let inv = Projective::scale(8.0, 8.0);
        let c = sample(&l, &inv.0, 3.5, 3.5, 6.0);
        assert!((100..=155).contains(&c[0]) && c[3] == 255, "{c:?}");
    }

    #[test]
    fn edges_are_antialiased() {
        let l = solid(4, 4, [255, 255, 255, 255]);
        // Half a pixel past the edge: half covered.
        let c = sample(&l, &Projective::translate(-0.5, 0.0).0, 0.5, 2.0, 0.0);
        assert!((100..=155).contains(&c[3]), "{c:?}");
    }
}

/// Projected layers' pictures, kept while what draws each is unchanged: a card turning
/// redraws nothing of itself, only the warp.
#[derive(Default)]
pub(crate) struct Kept {
    pictures: std::collections::HashMap<crate::compositor::LayerId, Picture>,
    /// Counts presents.
    present: u64,
    /// Layers with tiles rastered this present: pictures drawing them are stale.
    rastered: std::collections::HashSet<crate::compositor::LayerId>,
    /// Pictures drawn and reused this present, for tests.
    pub(crate) drawn: u32,
    pub(crate) reused: u32,
}

/// A kept picture.
struct Picture {
    ops: Vec<crate::compositor::CompositeOp>,
    levels: Levels,
    /// The present it was drawn in.
    present: u64,
}

impl Kept {
    /// Starts a present of `plan`: notes the tiles it rasters and forgets pictures of layers
    /// it no longer projects.
    pub(crate) fn begin(&mut self, plan: &crate::compositor::FramePlan) {
        use crate::compositor::CompositeOp;
        self.present += 1;
        self.drawn = 0;
        self.reused = 0;
        self.rastered.clear();
        self.rastered.extend(plan.raster.iter().map(|r| r.layer));
        if self.pictures.is_empty() {
            return;
        }
        let live: std::collections::HashSet<_> = plan
            .ops
            .iter()
            .filter_map(|op| match op {
                CompositeOp::PushProjection { layer, .. } => Some(*layer),
                _ => None,
            })
            .collect();
        self.pictures.retain(|layer, _| live.contains(layer));
    }

    /// The kept picture drawing `group`, when it is still what its ops draw.
    pub(crate) fn get(&mut self, group: &crate::render_cpu::ProjectionGroup<'_>) -> Option<&mut Levels> {
        use crate::compositor::CompositeOp;
        let present = self.present;
        let rastered = &self.rastered;
        let p = self.pictures.get_mut(&group.layer)?;
        let size = p.levels.levels.first().map(|(w, h, _)| (*w, *h));
        let fresh = size == Some(group.size)
            && p.ops == group.ops
            && (p.present == present
                || !group.ops.iter().any(|op| matches!(op, CompositeOp::Tile { layer, .. } if rastered.contains(layer))));
        if !fresh {
            return None;
        }
        self.reused += 1;
        Some(&mut p.levels)
    }

    /// Keeps `levels`, drawn by `group`.
    pub(crate) fn put(&mut self, group: &crate::render_cpu::ProjectionGroup<'_>, levels: Levels) -> &mut Levels {
        self.drawn += 1;
        let p = Picture { ops: group.ops.to_vec(), levels, present: self.present };
        let slot = self.pictures.entry(group.layer).insert_entry(p).into_mut();
        &mut slot.levels
    }

    /// Bytes of pictures held.
    pub(crate) fn bytes(&self) -> usize {
        self.pictures.values().map(|p| p.levels.bytes()).sum()
    }
}
