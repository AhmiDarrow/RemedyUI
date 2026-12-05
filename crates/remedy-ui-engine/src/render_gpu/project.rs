//! Projected layers on the GPU: the picture is rendered to a texture, given mipmap levels by
//! the same 2 × 2 rounded average the CPU builds them with, and mapped onto the frame by a
//! fragment pass running the CPU's sampler (`render_cpu::project`) operation for operation:
//! inverse mapping per pixel, behind-the-eye pixels left empty, up to eight trilinear taps
//! along the pixel's footprint. Texels are fetched exactly (`textureLoad`) and filtered in the
//! shader, so no sampler state or driver filtering difference changes a pixel.

use std::collections::{HashMap, HashSet};

use remedy_ui_core::Projective;
use vello_gpu::Scene;

use crate::compositor::{CompositeOp, FramePlan, LayerId};
use crate::render_cpu::ProjectionGroup;
use crate::render_cpu::project::{FAR_Q, MAX_TAPS};
use crate::render_gpu::renderer::FORMAT;
use crate::render_gpu::{GpuContext, GpuError};

const SHADER: &str = r"
struct Warp {
    r0: vec4<f32>,
    r1: vec4<f32>,
    r2: vec4<f32>,
    origin: vec2<f32>,
    size: vec2<f32>,
    top: f32,
    far_q: f32,
    max_taps: f32,
    pad: f32,
};

struct Halve {
    src: vec2<u32>,
    mode: u32,
    pad: u32,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> w: Warp;
@group(0) @binding(2) var<uniform> h: Halve;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn texel(k: u32, x: i32, y: i32) -> vec4<f32> {
    let lw = (u32(w.size.x) + (1u << k) - 1u) >> k;
    let lh = (u32(w.size.y) + (1u << k) - 1u) >> k;
    if (x < 0 || y < 0 || u32(x) >= lw || u32(y) >= lh) {
        return vec4<f32>(0.0);
    }
    return round(level(k, vec2<i32>(x, y)) * 255.0);
}

// Reads level `k` with the level as a constant in each read: some drivers (llvmpipe's GL, at
// least) read every pixel of a 2 x 2 quad from one pixel's level when the level varies across
// the quad, as it does where the level of detail crosses a whole number. Pictures are at most
// 65535 wide, so 16 levels below.
fn level(k: u32, p: vec2<i32>) -> vec4<f32> {
    switch k {
        case 0u: { return textureLoad(src, p, 0); }
        case 1u: { return textureLoad(src, p, 1); }
        case 2u: { return textureLoad(src, p, 2); }
        case 3u: { return textureLoad(src, p, 3); }
        case 4u: { return textureLoad(src, p, 4); }
        case 5u: { return textureLoad(src, p, 5); }
        case 6u: { return textureLoad(src, p, 6); }
        case 7u: { return textureLoad(src, p, 7); }
        case 8u: { return textureLoad(src, p, 8); }
        case 9u: { return textureLoad(src, p, 9); }
        case 10u: { return textureLoad(src, p, 10); }
        case 11u: { return textureLoad(src, p, 11); }
        case 12u: { return textureLoad(src, p, 12); }
        case 13u: { return textureLoad(src, p, 13); }
        case 14u: { return textureLoad(src, p, 14); }
        case 15u: { return textureLoad(src, p, 15); }
        case 16u: { return textureLoad(src, p, 16); }
        default: { return vec4<f32>(0.0); }
    }
}

fn bilinear(k: u32, u: f32, v: f32) -> vec4<f32> {
    let x = u - 0.5;
    let y = v - 0.5;
    let fx0 = floor(x);
    let fy0 = floor(y);
    let fx = x - fx0;
    let fy = y - fy0;
    let x0 = i32(clamp(fx0, -1.0e9, 1.0e9));
    let y0 = i32(clamp(fy0, -1.0e9, 1.0e9));
    let a = texel(k, x0, y0);
    let b = texel(k, x0 + 1, y0);
    let c = texel(k, x0, y0 + 1);
    let d = texel(k, x0 + 1, y0 + 1);
    let top = a + (b - a) * fx;
    let bottom = c + (d - c) * fx;
    return top + (bottom - top) * fy;
}

fn trilinear(u: f32, v: f32, lod: f32) -> vec4<f32> {
    let l = clamp(lod, 0.0, w.top);
    let l0 = floor(l);
    let f = l - l0;
    let k0 = u32(l0);
    let s0 = 1.0 / f32(1u << k0);
    let a = bilinear(k0, u * s0, v * s0);
    if (f <= 0.0) {
        return a;
    }
    let s1 = s0 * 0.5;
    let b = bilinear(k0 + 1u, u * s1, v * s1);
    return a + (b - a) * f;
}

// A footprint up to this much longer than wide is read with one tap fewer (render_cpu::project::TAP_SLACK).
const TAP_SLACK: f32 = 0.25;
// render_cpu::project::BILINEAR_REACH.
const BILINEAR_REACH: f32 = 1.12890625;

@fragment
fn warp(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let x = w.origin.x + p.x;
    let y = w.origin.y + p.y;
    let q = w.r2.x * x + w.r2.y * y + w.r2.z;
    if (!(q > 0.0 && q < w.far_q)) {
        return vec4<f32>(0.0);
    }
    let r = 1.0 / q;
    let u = (w.r0.x * x + w.r0.y * y + w.r0.z) * r;
    let v = (w.r1.x * x + w.r1.y * y + w.r1.z) * r;
    let ux = (w.r0.x - u * w.r2.x) * r;
    let uy = (w.r0.y - u * w.r2.y) * r;
    let vx = (w.r1.x - v * w.r2.x) * r;
    let vy = (w.r1.y - v * w.r2.y) * r;
    let la2 = ux * ux + vx * vx;
    let lb2 = uy * uy + vy * vy;
    var c: vec4<f32>;
    if (la2 <= BILINEAR_REACH && lb2 <= BILINEAR_REACH) {
        c = bilinear(0u, u, v);
    } else {
        let la = sqrt(la2);
        let lb = sqrt(lb2);
        let major = max(la, lb);
        let minor = min(la, lb);
        let taps = clamp(ceil(major / max(minor, 1.0) - TAP_SLACK), 1.0, w.max_taps);
        let lod = log2(max(max(major / taps, minor), 1.0));
        let axis = select(vec2<f32>(uy, vy), vec2<f32>(ux, vx), la >= lb);
        let n = u32(taps);
        let per = 1.0 / taps;
        var sum = vec4<f32>(0.0);
        for (var i = 0u; i < n; i = i + 1u) {
            let t = (f32(i) + 0.5) * per - 0.5;
            sum = sum + trilinear(u + t * axis.x, v + t * axis.y, lod);
        }
        c = sum * per;
    }
    return floor(clamp(c, vec4<f32>(0.0), vec4<f32>(255.0)) + 0.5) / 255.0;
}

@fragment
fn halve(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let d = vec2<u32>(floor(p.xy));
    if (h.mode == 0u) {
        if (d.x >= h.src.x || d.y >= h.src.y) {
            return vec4<f32>(0.0);
        }
        return textureLoad(src, vec2<i32>(d), 0);
    }
    let n = (h.src + vec2<u32>(1u)) / 2u;
    if (d.x >= n.x || d.y >= n.y) {
        return vec4<f32>(0.0);
    }
    let m = h.src - vec2<u32>(1u);
    let x0 = 2u * d.x;
    let y0 = 2u * d.y;
    let x1 = min(x0 + 1u, m.x);
    let y1 = min(y0 + 1u, m.y);
    let s = round(textureLoad(src, vec2<i32>(vec2<u32>(x0, y0)), 0) * 255.0)
        + round(textureLoad(src, vec2<i32>(vec2<u32>(x1, y0)), 0) * 255.0)
        + round(textureLoad(src, vec2<i32>(vec2<u32>(x0, y1)), 0) * 255.0)
        + round(textureLoad(src, vec2<i32>(vec2<u32>(x1, y1)), 0) * 255.0);
    return floor((s + 2.0) / 4.0) / 255.0;
}
";

/// Bytes of the warp's uniform block.
const WARP_BYTES: usize = 80;
/// Bytes of the halving pass's uniform block.
const HALVE_BYTES: usize = 16;

/// The projection passes: made once per device, with the renderer's other pipelines.
pub(crate) struct ProjectPass {
    warp: wgpu::RenderPipeline,
    halve: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl ProjectPass {
    pub(crate) fn new(device: &wgpu::Device, cache: Option<&wgpu::PipelineCache>) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("RemedyUI projection"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("RemedyUI projection"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                uniform(1),
                uniform(2),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("RemedyUI projection"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("RemedyUI projection"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache,
            })
        };
        ProjectPass { warp: pipeline("warp"), halve: pipeline("halve"), layout }
    }

    /// One fullscreen pass of `pipeline` into `target`, reading `src`.
    fn run(
        &self,
        ctx: &GpuContext,
        enc: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        src: &wgpu::TextureView,
        params: (&[u8], &[u8]),
        target: &wgpu::TextureView,
    ) {
        let buffer = |bytes: &[u8]| {
            let b = ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("RemedyUI projection"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            ctx.queue.write_buffer(&b, 0, bytes);
            b
        };
        let (warp, halve) = (buffer(params.0), buffer(params.1));
        let group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("RemedyUI projection"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                wgpu::BindGroupEntry { binding: 1, resource: warp.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: halve.as_entire_binding() },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("RemedyUI projection"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// A picture of `w` × `h` (rendered into `drawn`, any 8-bit RGBA or BGRA format) as a
    /// texture with `levels` mipmap levels below it, each built from the one above by the
    /// CPU's rounded 2 × 2 average.
    fn mipmapped(
        &self,
        ctx: &GpuContext,
        drawn: &wgpu::TextureView,
        (w, h): (u32, u32),
        levels: u32,
    ) -> wgpu::Texture {
        // Sized so every level holds the CPU's (rounded-up) level: a multiple of 2^levels.
        let pad = |n: u32| n.div_ceil(1 << levels) << levels;
        let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("RemedyUI projected picture"),
            size: wgpu::Extent3d { width: pad(w), height: pad(h), depth_or_array_layers: 1 },
            mip_level_count: levels + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut enc = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("RemedyUI projection") });
        let warp = [0u8; WARP_BYTES];
        let (mut sw, mut sh) = (w, h);
        let mut source = drawn.clone();
        for k in 0..=levels {
            // Level k is drawn into a texture of its own and copied in: a pass never reads
            // and writes one texture.
            let (lw, lh) = if k == 0 { (w, h) } else { (sw.div_ceil(2), sh.div_ceil(2)) };
            let scratch = ctx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("RemedyUI projected level"),
                size: wgpu::Extent3d { width: lw.max(1), height: lh.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let mut halve = Vec::with_capacity(HALVE_BYTES);
            for v in [sw, sh, u32::from(k > 0), 0] {
                halve.extend(v.to_le_bytes());
            }
            let target = scratch.create_view(&wgpu::TextureViewDescriptor::default());
            self.run(ctx, &mut enc, &self.halve, &source, (&warp, &halve), &target);
            enc.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &scratch,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: k,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d { width: lw.max(1), height: lh.max(1), depth_or_array_layers: 1 },
            );
            source = texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: k,
                mip_level_count: Some(1),
                ..Default::default()
            });
            (sw, sh) = (lw.max(1), lh.max(1));
        }
        ctx.queue.submit([enc.finish()]);
        texture
    }

    /// `picture` (its level 0 `w` × `h`, `top` levels below it read) mapped by `inv` (frame
    /// pixels to the picture's) onto a texture of `[x, y, w, h]` of the frame.
    fn warp(
        &self,
        ctx: &GpuContext,
        picture: &wgpu::Texture,
        size: (u32, u32),
        inv: &Projective,
        top: u32,
        [x, y, w, h]: [u16; 4],
    ) -> wgpu::Texture {
        let out = ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("RemedyUI projected layer"),
            size: wgpu::Extent3d { width: u32::from(w), height: u32::from(h), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let [g0, g1, g2, g3, g4, g5, g6, g7, g8] = inv.0;
        let mut params = Vec::with_capacity(WARP_BYTES);
        for v in [
            g0,
            g1,
            g2,
            0.0,
            g3,
            g4,
            g5,
            0.0,
            g6,
            g7,
            g8,
            0.0,
            f32::from(x),
            f32::from(y),
            size.0 as f32,
            size.1 as f32,
            top as f32,
            FAR_Q,
            MAX_TAPS as f32,
            0.0,
        ] {
            params.extend(v.to_le_bytes());
        }
        let mut enc = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("RemedyUI projection") });
        let src = picture.create_view(&wgpu::TextureViewDescriptor::default());
        let target = out.create_view(&wgpu::TextureViewDescriptor::default());
        self.run(ctx, &mut enc, &self.warp, &src, (&params, &[0u8; HALVE_BYTES]), &target);
        // Submitted now: the queue runs it before the scene that samples it.
        ctx.queue.submit([enc.finish()]);
        out
    }
}

/// A kept picture.
struct Picture {
    ops: Vec<CompositeOp>,
    size: (u32, u32),
    texture: wgpu::Texture,
    /// Levels below the picture.
    levels: u32,
    present: u64,
}

/// One window's projected pictures, kept while what draws each is unchanged.
#[derive(Default)]
pub(crate) struct Kept {
    pictures: HashMap<LayerId, Picture>,
    present: u64,
    rastered: HashSet<LayerId>,
    /// Pictures the latest present drew, and reused.
    pub(crate) drawn: u32,
    pub(crate) reused: u32,
}

impl Kept {
    /// Starts a present of `plan` (see the CPU's `Kept::begin`).
    pub(crate) fn begin(&mut self, plan: &FramePlan) {
        self.present += 1;
        self.drawn = 0;
        self.reused = 0;
        self.rastered.clear();
        self.rastered.extend(plan.raster.iter().map(|r| r.layer));
        if self.pictures.is_empty() {
            return;
        }
        let live: HashSet<_> = plan
            .ops
            .iter()
            .filter_map(|op| match op {
                CompositeOp::PushProjection { layer, .. } => Some(*layer),
                _ => None,
            })
            .collect();
        self.pictures.retain(|layer, _| live.contains(layer));
    }

    /// Forgets every picture (a new device).
    pub(crate) fn clear(&mut self) {
        self.pictures.clear();
    }

    /// Bytes held on the GPU.
    pub(crate) fn bytes(&self) -> u64 {
        self.pictures
            .values()
            .map(|p| {
                let s = p.texture.size();
                u64::from(s.width) * u64::from(s.height) * 4 * 4 / 3
            })
            .sum()
    }

    fn fresh(&self, group: &ProjectionGroup<'_>) -> bool {
        self.pictures.get(&group.layer).is_some_and(|p| {
            p.size == group.size
                && p.ops == group.ops
                && (p.present == self.present
                    || !group.ops.iter().any(
                        |op| matches!(op, CompositeOp::Tile { layer, .. } if self.rastered.contains(layer)),
                    ))
        })
    }
}

/// Draws `group` into `scene` as the CPU's `projection_group` does: the kept picture when it
/// is fresh, else `render` draws it. Returns the warped texture to bind as `id`.
pub(crate) fn draw(
    pass: &ProjectPass,
    ctx: &GpuContext,
    kept: &mut Kept,
    group: &ProjectionGroup<'_>,
    render: &mut dyn FnMut() -> Result<wgpu::Texture, GpuError>,
) -> Option<wgpu::Texture> {
    let [x, y, w, h] = group.rect;
    let (pw, ph) = group.size;
    let inv = group.matrix.inverse()?;
    if w == 0 || h == 0 || pw == 0 || ph == 0 {
        return None;
    }
    let target = remedy_ui_core::Rect::new(
        f32::from(x),
        f32::from(y),
        f32::from(x) + f32::from(w),
        f32::from(y) + f32::from(h),
    );
    let need = crate::render_cpu::project::levels_needed(&group.matrix, target, pw, ph) as u32;
    if kept.fresh(group) {
        kept.reused += 1;
    } else {
        // A failure here is a lost device, which the frame reports when it is submitted.
        let drawn = render().ok()?;
        let view = drawn.create_view(&wgpu::TextureViewDescriptor::default());
        // A few levels at once: a card turning further needs them soon.
        let levels = need.max(3).min(crate::render_cpu::mip::level_count(pw, ph) as u32);
        let texture = pass.mipmapped(ctx, &view, (pw, ph), levels);
        kept.drawn += 1;
        let p = Picture { ops: group.ops.to_vec(), size: group.size, texture, levels, present: kept.present };
        kept.pictures.insert(group.layer, p);
    }
    let p = kept.pictures.get_mut(&group.layer)?;
    if p.levels < need {
        // More levels than kept: built again from level 0, which is the picture.
        let view = p.texture.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });
        p.texture = pass.mipmapped(ctx, &view, (pw, ph), need);
        p.levels = need;
    }
    Some(pass.warp(ctx, &p.texture, (pw, ph), &inv, need.min(p.levels), group.rect))
}

/// Renders `scene` (a picture's) with `vello` to a texture of its size, transparent around
/// what it draws.
pub(crate) fn render_picture(
    ctx: &GpuContext,
    vello: &mut vello_gpu::Renderer,
    resources: &mut vello_gpu::Resources,
    scene: &Scene,
    format: wgpu::TextureFormat,
    bindings: &vello_gpu::TextureBindings,
) -> Result<wgpu::Texture, GpuError> {
    let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("RemedyUI projected group"),
        size: wgpu::Extent3d {
            width: u32::from(scene.width()),
            height: u32::from(scene.height()),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    crate::render_gpu::renderer::submit_scene(
        ctx,
        vello,
        resources,
        scene,
        remedy_ui_core::Color::TRANSPARENT,
        &view,
        bindings,
    )?;
    Ok(texture)
}
