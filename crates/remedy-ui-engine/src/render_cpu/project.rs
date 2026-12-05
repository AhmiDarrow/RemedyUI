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

use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};

use remedy_ui_core::Projective;

/// The most samples one pixel takes along its footprint.
pub(crate) const MAX_TAPS: u32 = 8;

/// How much longer than wide a footprint may be and still be read with one tap fewer: a
/// nearly round footprint needs no second tap, and its level of detail covers the rest.
pub(crate) const TAP_SLACK: f32 = 0.25;

/// The largest squared footprint (in picture pixels per frame pixel) read with one bilinear
/// sample: up to a sixteenth past one to one, where a mipmap level would change nothing seen.
pub(crate) const BILINEAR_REACH: f32 = 1.0625 * 1.0625;

/// The largest `1 / W` a sampled point may have: points nearer the eye than
/// [`Projective::NEAR`] are not drawn.
pub(crate) const FAR_Q: f32 = 1.0 / Projective::NEAR;

/// A picture and its mipmap levels, each half the size of the one before (rounded up, as
/// [`halve`](crate::render_cpu::mip::halve) makes them), premultiplied RGBA8.
#[derive(Clone)]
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
        let (fx0, fy0) = (floor(x), floor(y));
        let (fx, fy) = (x - fx0, y - fy0);
        // Far outside, `as` saturates; texel() is transparent there.
        let (x0, y0) = (fx0.clamp(-1.0e9, 1.0e9) as i32, fy0.clamp(-1.0e9, 1.0e9) as i32);
        let Some((w, h, px)) = self.levels.get(k) else { return [0.0; 4] };
        let inside = x0 >= 0 && y0 >= 0 && (x0 as u32) + 1 < *w && (y0 as u32) + 1 < *h;
        let (a, b, c, d) = if inside {
            // Both rows of the 2 × 2 read straight from the level.
            let stride = *w as usize * 4;
            let i = y0 as usize * stride + x0 as usize * 4;
            let top = px.get(i..i + 8).and_then(|s| <&[u8; 8]>::try_from(s).ok());
            let bottom = px.get(i + stride..i + stride + 8).and_then(|s| <&[u8; 8]>::try_from(s).ok());
            let (Some(&[t0, t1, t2, t3, t4, t5, t6, t7]), Some(&[b0, b1, b2, b3, b4, b5, b6, b7])) =
                (top, bottom)
            else {
                return [0.0; 4];
            };
            let f = |r: u8, g: u8, b: u8, a: u8| [f32::from(r), f32::from(g), f32::from(b), f32::from(a)];
            (f(t0, t1, t2, t3), f(t4, t5, t6, t7), f(b0, b1, b2, b3), f(b4, b5, b6, b7))
        } else {
            (
                self.texel(k, x0, y0),
                self.texel(k, x0.saturating_add(1), y0),
                self.texel(k, x0, y0.saturating_add(1)),
                self.texel(k, x0.saturating_add(1), y0.saturating_add(1)),
            )
        };
        let top = lerp4(a, b, fx);
        let bottom = lerp4(c, d, fx);
        lerp4(top, bottom, fy)
    }

    /// The picture read at `(u, v)` (its level-0 pixels) from level of detail `lod` (0 the
    /// picture, 1 the level half its size), blending the two levels around it.
    #[inline]
    fn trilinear(&self, u: f32, v: f32, lod: f32, top: f32) -> [f32; 4] {
        let lod = lod.clamp(0.0, top);
        let l0 = floor(lod);
        let f = lod - l0;
        let k0 = l0 as usize;
        let s0 = 1.0 / (1u32 << k0.min(31)) as f32;
        let a = self.bilinear(k0, u * s0, v * s0);
        if f <= 0.0 {
            return a;
        }
        let s1 = s0 * 0.5;
        let b = self.bilinear(k0 + 1, u * s1, v * s1);
        lerp4(a, b, f)
    }
}

/// `x.floor()`, exactly, without the library call baseline x86-64 makes of it (it has no
/// rounding instruction before SSE4.1): the sampler floors several times a pixel.
#[inline(always)]
fn floor(x: f32) -> f32 {
    // From 2^23 up every f32 is whole; NaN goes to the library.
    if x.is_nan() || x.abs() >= 8_388_608.0 {
        return x.floor();
    }
    let t = x as i32 as f32;
    if t > x { t - 1.0 } else { t }
}

/// `a + (b - a) * t`, channel by channel (the shader's `mix` as it writes it).
#[inline(always)]
fn lerp4([a0, a1, a2, a3]: [f32; 4], [b0, b1, b2, b3]: [f32; 4], t: f32) -> [f32; 4] {
    [a0 + (b0 - a0) * t, a1 + (b1 - a1) * t, a2 + (b2 - a2) * t, a3 + (b3 - a3) * t]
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
    // One division a pixel: everything below is over `q`.
    let r = 1.0 / q;
    let u = (g0 * x + g1 * y + g2) * r;
    let v = (g3 * x + g4 * y + g5) * r;
    if !(u.is_finite() && v.is_finite()) {
        return [0; 4];
    }
    // The footprint: how far the picture moves for a pixel's step across and down.
    let ux = (g0 - u * g6) * r;
    let uy = (g1 - u * g7) * r;
    let vx = (g3 - v * g6) * r;
    let vy = (g4 - v * g7) * r;
    let (la2, lb2) = (ux * ux + vx * vx, uy * uy + vy * vy);
    let (pw, ph) = levels.levels.first().map_or((0.0, 0.0), |(w, h, _)| (*w as f32, *h as f32));
    if la2 <= BILINEAR_REACH && lb2 <= BILINEAR_REACH {
        // Magnified (or one to one): a bilinear read, transparent well outside the picture.
        if u < -2.0 || v < -2.0 || u > pw + 2.0 || v > ph + 2.0 {
            return [0; 4];
        }
        return levels.bilinear(0, u, v).map(|v| (v.clamp(0.0, 255.0) + 0.5) as u8);
    }
    let (la, lb) = (la2.sqrt(), lb2.sqrt());
    let (major, minor) = if la >= lb { (la, lb) } else { (lb, la) };
    // Far enough outside the picture that every texel read is outside it: transparent, as
    // the reads would give (the taps reach half the footprint, a bilinear read one texel
    // of its level, no larger than the footprint).
    let reach = 2.0 * major + 1.0;
    if u < -reach || v < -reach || u > pw + reach || v > ph + reach {
        return [0; 4];
    }
    let c = {
        let taps = (major / minor.max(1.0) - TAP_SLACK).ceil().clamp(1.0, MAX_TAPS as f32);
        let lod = (major / taps).max(minor).max(1.0).log2();
        let (ax, ay) = if la >= lb { (ux, vx) } else { (uy, vy) };
        let n = taps as u32;
        let per = 1.0 / taps;
        let mut sum = [0.0f32; 4];
        for i in 0..n {
            let t = (i as f32 + 0.5) * per - 0.5;
            let [s0, s1, s2, s3] = levels.trilinear(u + t * ax, v + t * ay, lod, top);
            let [o0, o1, o2, o3] = sum;
            sum = [o0 + s0, o1 + s1, o2 + s2, o3 + s3];
        }
        sum.map(|v| v * per)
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
/// `top`. Areas of more than a few thousand pixels are split by rows across the warp
/// workers ([`Workers`]), this thread taking a share.
pub(crate) fn warp(
    levels: &Arc<Levels>,
    inv: &Projective,
    out: &mut [u8],
    ow: u32,
    origin: (f32, f32),
    top: usize,
) {
    let top = top.min(levels.levels.len().saturating_sub(1)) as f32;
    let row = ow as usize * 4;
    if row == 0 {
        return;
    }
    let m = inv.0;
    let rows = out.len() / row;
    // A share of rows pays for handing it over from about this many pixels.
    const PER_SHARE: usize = 2 * 1024;
    let pixels = rows * ow as usize;
    let workers = Workers::get().filter(|_| pixels >= 2 * PER_SHARE);
    let Some(workers) = workers else {
        fill(levels, &m, out, row, origin, 0, top);
        return;
    };
    let n = (workers.count + 1).min(pixels / PER_SHARE).max(1);
    let per = rows.div_ceil(n).max(1);
    let (tx, rx) = mpsc::channel::<(usize, Vec<u8>)>();
    let mut handed = Vec::new();
    let mut chunks = out.chunks_mut(per * row).enumerate();
    let mine = chunks.next();
    for (k, chunk) in chunks {
        let (shared, tx, len) = (Arc::clone(levels), tx.clone(), chunk.len());
        let job: Job = Box::new(move || {
            let mut part = vec![0u8; len];
            fill(&shared, &m, &mut part, row, origin, k * per, top);
            // Let go of the picture before saying it is done, so its owner has it alone again.
            drop(shared);
            let _ = tx.send((k, part));
        });
        if workers.send(job) {
            handed.push(k);
        } else {
            fill(levels, &m, chunk, row, origin, k * per, top);
        }
    }
    drop(tx);
    if let Some((_, chunk)) = mine {
        fill(levels, &m, chunk, row, origin, 0, top);
    }
    while !handed.is_empty() {
        let Ok((k, part)) = rx.recv() else { break };
        handed.retain(|&h| h != k);
        if let Some(dst) = out.get_mut(k * per * row..).and_then(|d| d.get_mut(..part.len())) {
            dst.copy_from_slice(&part);
        }
    }
    // A share that never came back (its worker is gone) is drawn here.
    for k in handed {
        if let Some(dst) = out.get_mut(k * per * row..) {
            let len = (per * row).min(dst.len());
            if let Some(dst) = dst.get_mut(..len) {
                fill(levels, &m, dst, row, origin, k * per, top);
            }
        }
    }
}

/// Rows `first..` of a warp into `chunk` (whole rows of `row` bytes).
fn fill(
    levels: &Levels,
    m: &[f32; 9],
    chunk: &mut [u8],
    row: usize,
    origin: (f32, f32),
    first: usize,
    top: f32,
) {
    for (j, line) in chunk.chunks_exact_mut(row).enumerate() {
        let y = origin.1 + (first + j) as f32 + 0.5;
        for (i, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = sample(levels, m, origin.0 + i as f32 + 0.5, y, top);
        }
    }
}

/// Work handed to the warp workers.
type Job = Box<dyn FnOnce() + Send>;

/// The warp workers: threads started the first time a large warp needs them, one fewer than
/// the machine's cores (at most seven), that wait for work and use nothing while there is
/// none. Starting threads per warp would cost more than a small card's warp.
struct Workers {
    queue: Mutex<mpsc::Sender<Job>>,
    count: usize,
}

impl Workers {
    /// The workers, or `None` on a single core or where threads cannot be started.
    fn get() -> Option<&'static Workers> {
        static WORKERS: OnceLock<Option<Workers>> = OnceLock::new();
        WORKERS
            .get_or_init(|| {
                let want =
                    std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).saturating_sub(1);
                if want == 0 {
                    return None;
                }
                let (tx, rx) = mpsc::channel::<Job>();
                let rx = Arc::new(Mutex::new(rx));
                let started = (0..want)
                    .filter(|k| {
                        let rx = Arc::clone(&rx);
                        std::thread::Builder::new()
                            .name(format!("remedy-warp-{k}"))
                            .spawn(move || {
                                loop {
                                    let job = rx.lock().unwrap_or_else(PoisonError::into_inner).recv();
                                    let Ok(job) = job else { return };
                                    job();
                                }
                            })
                            .is_ok()
                    })
                    .count();
                (started > 0).then(|| Workers { queue: Mutex::new(tx), count: started })
            })
            .as_ref()
    }

    /// Hands `job` to a worker; false when none takes work any more.
    fn send(&self, job: Job) -> bool {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).send(job).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> Levels {
        let px: Vec<u8> = (0..w * h).flat_map(|_| c).collect();
        Levels::new(w, h, px, 16)
    }

    #[test]
    fn the_fast_floor_is_floor() {
        let mut r = 0x2545_f491_u32;
        for _ in 0..200_000 {
            r ^= r << 13;
            r ^= r >> 17;
            r ^= r << 5;
            let x = f32::from_bits(r);
            let (a, b) = (floor(x), x.floor());
            assert!(a == b || (a.is_nan() && b.is_nan()), "{x}: {a} {b}");
            let y = (r as f32 / u32::MAX as f32 - 0.5) * 4096.0;
            assert_eq!(floor(y), y.floor(), "{y}");
        }
        for x in [
            -0.0f32,
            0.0,
            -0.5,
            0.5,
            -1.0,
            1.0,
            -1.5,
            8_388_607.5,
            -8_388_607.5,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            assert_eq!(floor(x), x.floor(), "{x}");
        }
    }

    #[test]
    fn identity_maps_pixel_for_pixel() {
        let px: Vec<u8> = (0..16u32).flat_map(|i| [i as u8 * 10, 0, 0, 255]).collect();
        let l = Levels::new(4, 4, px.clone(), 0);
        let mut out = vec![0u8; 64];
        warp(&Arc::new(l), &Projective::IDENTITY, &mut out, 4, (0.0, 0.0), 0);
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
    levels: Arc<Levels>,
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
    pub(crate) fn get(&mut self, group: &crate::render_cpu::ProjectionGroup<'_>) -> Option<&mut Arc<Levels>> {
        use crate::compositor::CompositeOp;
        let present = self.present;
        let rastered = &self.rastered;
        let p = self.pictures.get_mut(&group.layer)?;
        let size = p.levels.levels.first().map(|(w, h, _)| (*w, *h));
        let fresh = size == Some(group.size)
            && p.ops == group.ops
            && (p.present == present
                || !group
                    .ops
                    .iter()
                    .any(|op| matches!(op, CompositeOp::Tile { layer, .. } if rastered.contains(layer))));
        if !fresh {
            return None;
        }
        self.reused += 1;
        Some(&mut p.levels)
    }

    /// Keeps `levels`, drawn by `group`.
    pub(crate) fn put(
        &mut self,
        group: &crate::render_cpu::ProjectionGroup<'_>,
        levels: Levels,
    ) -> &mut Arc<Levels> {
        self.drawn += 1;
        let p = Picture { ops: group.ops.to_vec(), levels: Arc::new(levels), present: self.present };
        let slot = self.pictures.entry(group.layer).insert_entry(p).into_mut();
        &mut slot.levels
    }

    /// Bytes of pictures held.
    pub(crate) fn bytes(&self) -> usize {
        self.pictures.values().map(|p| p.levels.bytes()).sum()
    }
}
