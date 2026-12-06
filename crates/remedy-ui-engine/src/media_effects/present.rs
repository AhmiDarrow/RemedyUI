//! A backdrop's present pass: its low-resolution effect frames stretched to the window's
//! pixels with a smooth cubic filter, blended between the two frames around the moment shown
//! (so a 15 or 20 frames-a-second effect moves at the window's ambient rate), and dithered so
//! the 8-bit result shows no bands in slow gradients. One draw of one triangle per present:
//! its picture is the whole of the backdrop's layer, which the compositor samples straight
//! into the frame.

use crate::paint::ExternalTexture;
use crate::render_gpu::{FORMAT, GpuContext, wgpu};

const SHADER: &str = r"
struct P {
    v: vec4<f32>,   // target width, height, blend towards b (0 to 1), -
};
@group(0) @binding(0) var a: texture_2d<f32>;
@group(0) @binding(1) var b: texture_2d<f32>;
@group(0) @binding(2) var s: sampler;
@group(0) @binding(3) var<uniform> p: P;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

// A cubic B-spline through four bilinear taps: smooth, with no blocks or diamonds from a
// small source stretched far.
fn cubic(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    let ts = vec2<f32>(textureDimensions(t));
    let q = uv * ts - 0.5;
    let f = fract(q);
    let i = q - f;
    let f2 = f * f;
    let f3 = f2 * f;
    let w0 = (1.0 - 3.0 * f + 3.0 * f2 - f3) / 6.0;
    let w1 = (4.0 - 6.0 * f2 + 3.0 * f3) / 6.0;
    let w2 = (1.0 + 3.0 * f + 3.0 * f2 - 3.0 * f3) / 6.0;
    let w3 = f3 / 6.0;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    let h0 = (i - 0.5 + w1 / g0) / ts;
    let h1 = (i + 1.5 + w3 / g1) / ts;
    let c00 = textureSampleLevel(t, s, vec2<f32>(h0.x, h0.y), 0.0);
    let c10 = textureSampleLevel(t, s, vec2<f32>(h1.x, h0.y), 0.0);
    let c01 = textureSampleLevel(t, s, vec2<f32>(h0.x, h1.y), 0.0);
    let c11 = textureSampleLevel(t, s, vec2<f32>(h1.x, h1.y), 0.0);
    return g0.y * (g0.x * c00 + g1.x * c10) + g1.y * (g0.x * c01 + g1.x * c11);
}

// Interleaved gradient noise: a cheap, even pattern with no low frequencies.
fn ign(q: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(q, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / p.v.xy;
    var c = cubic(a, uv);
    if (p.v.z > 0.0) {
        c = mix(c, cubic(b, uv), p.v.z);
    }
    // Triangular dither of one 8-bit step, kept inside the premultiplied range.
    let n = (ign(pos.xy) + ign(pos.yx + vec2<f32>(17.0, 59.0)) - 1.0) / 255.0;
    let rgb = clamp(c.rgb + vec3<f32>(n), vec3<f32>(0.0), vec3<f32>(c.a));
    return vec4<f32>(rgb, c.a);
}
";

/// The present pass's pipeline and its two registered window-sized pictures, drawn in turn.
pub(crate) struct Present {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    targets: Vec<(wgpu::Texture, u64)>,
    front: usize,
    frame: u64,
}

impl Present {
    pub(crate) fn new(ctx: &GpuContext) -> Self {
        let device = &ctx.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("RemedyUI backdrop present"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("RemedyUI backdrop present"),
            entries: &[
                tex(0),
                tex(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("RemedyUI backdrop present"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("RemedyUI backdrop present"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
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
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("RemedyUI backdrop present"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("RemedyUI backdrop present"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Present { pipeline, layout, sampler, params, targets: Vec::new(), front: 0, frame: 0 }
    }

    /// Lets go of the registered pictures.
    pub(crate) fn release(&mut self, ctx: &GpuContext) {
        for (_, id) in self.targets.drain(..) {
            ctx.unregister_texture(id);
        }
    }

    /// Draws `a` blended `towards` (0 to 1) `b`, stretched to `width` × `height`, into the
    /// next picture, and returns it. `None` when a picture cannot be made.
    pub(crate) fn draw(
        &mut self,
        ctx: &GpuContext,
        a: &wgpu::Texture,
        b: &wgpu::Texture,
        towards: f32,
        (width, height): (u32, u32),
    ) -> Option<ExternalTexture> {
        if self.targets.len() < 2
            || self.targets.iter().any(|(t, _)| (t.width(), t.height()) != (width, height))
        {
            self.release(ctx);
            for _ in 0..2 {
                let t = ctx.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("RemedyUI backdrop picture"),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                });
                let id = ctx.register_texture(&t).ok()?;
                self.targets.push((t, id));
            }
        }
        let back = 1 - self.front;
        let (target, id) = self.targets.get(back)?;
        let mut params = Vec::with_capacity(16);
        for v in [width as f32, height as f32, towards.clamp(0.0, 1.0), 0.0] {
            params.extend(v.to_le_bytes());
        }
        ctx.queue.write_buffer(&self.params, 0, &params);
        let av = a.create_view(&wgpu::TextureViewDescriptor::default());
        let bv = b.create_view(&wgpu::TextureViewDescriptor::default());
        let group = ctx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("RemedyUI backdrop present"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&av) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&bv) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 3, resource: self.params.as_entire_binding() },
            ],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = ctx.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("RemedyUI backdrop present"),
        });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("RemedyUI backdrop present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        ctx.queue.submit([enc.finish()]);
        self.front = back;
        self.frame += 1;
        Some(ExternalTexture { id: *id, frame: self.frame, width, height })
    }
}
