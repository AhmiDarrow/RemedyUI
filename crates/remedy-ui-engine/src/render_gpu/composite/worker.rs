//! Worker-owned WebGL compositing of premultiplied tiles sent by the UI.

use super::{GpuCompositor, GpuContext, GpuError, GpuRenderer, LadderOptions, TextureId, Tile};
use crate::compositor::worker_transport::{TileUpload, WorkerFrame};

/// WebGL compositor and canvas, both confined to their dedicated worker.
pub struct WorkerWebGl {
    compositor: GpuCompositor,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    blitter: wgpu::util::TextureBlitter,
}

impl WorkerWebGl {
    /// Opens the device and creates the compositor on the calling worker.
    pub async fn new(canvas: web_sys::OffscreenCanvas) -> Result<Self, GpuError> {
        let (context, surface) = GpuContext::for_worker_webgl(canvas).await?;
        let capabilities = surface.get_capabilities(&context.adapter);
        let mut config = surface
            .get_default_config(&context.adapter, 1, 1)
            .ok_or_else(|| GpuError::Surface("WebGL worker surface has no supported configuration".into()))?;
        if capabilities.formats.contains(&crate::render_gpu::FORMAT) {
            config.format = crate::render_gpu::FORMAT;
        }
        if capabilities.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
            config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
        } else {
            config.alpha_mode = wgpu::CompositeAlphaMode::Auto;
        }
        // Size zero here means that the first frame still needs to configure the surface.
        config.width = 0;
        config.height = 0;
        let blitter = wgpu::util::TextureBlitter::new(&context.device, config.format);
        let renderer = GpuRenderer::new(context, None);
        let compositor = GpuCompositor::new(renderer, LadderOptions::default());
        Ok(Self { compositor, surface, config, blitter })
    }

    /// Applies one frame packet in order and presents the retained composition.
    pub fn present(&mut self, packet: &[u8]) -> Result<(), GpuError> {
        let frame = WorkerFrame::decode(packet).map_err(|error| GpuError::Render(error.to_string()))?;
        let context = self.compositor.renderer.context().clone();
        let limit = context.device.limits().max_texture_dimension_2d;
        if frame.width > limit
            || frame.height > limit
            || frame.uploads.iter().any(|tile| tile.width > limit || tile.height > limit)
        {
            return Err(GpuError::BadSize);
        }
        if context.is_lost() {
            return Err(GpuError::Lost);
        }
        if (self.config.width, self.config.height) != (frame.width, frame.height) {
            self.config.width = frame.width;
            self.config.height = frame.height;
            self.surface.configure(&context.device, &self.config);
        }
        for key in &frame.plan.released {
            self.compositor.tiles.0.remove(key);
        }
        for upload in &frame.uploads {
            self.upload(upload)?;
        }
        let mut plan = frame.plan;
        // A released tile can be uploaded again in this packet.
        plan.released.clear();
        self.compositor.present_to_kept(&plan, frame.width, frame.height, frame.background)?;
        let kept = self.compositor.retained.as_ref().ok_or(GpuError::BadSize)?;
        let current = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            other => {
                return Err(GpuError::Surface(format!("WebGL worker could not acquire a frame: {other:?}")));
            }
        };
        let mut encoder = context.device.create_command_encoder(&Default::default());
        self.blitter.copy(
            &context.device,
            &mut encoder,
            &kept.create_view(&Default::default()),
            &current.texture.create_view(&Default::default()),
        );
        context.queue.submit([encoder.finish()]);
        context.queue.present(current);
        Ok(())
    }

    fn upload(&mut self, upload: &TileUpload) -> Result<(), GpuError> {
        let key = (upload.layer, upload.key);
        let compositor = &mut self.compositor;
        if !compositor.tiles.0.get(&key).is_some_and(|tile| {
            (tile.texture.width(), tile.texture.height()) == (upload.width, upload.height)
        }) {
            let texture = compositor.renderer.create_target(upload.width, upload.height)?;
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let id = TextureId(compositor.next_id);
            compositor.next_id += 1;
            compositor.tiles.0.insert(key, Tile { texture, view, id });
        }
        let tile = compositor.tiles.0.get(&key).ok_or(GpuError::BadSize)?;
        compositor.renderer.context().queue.write_texture(
            tile.texture.as_image_copy(),
            &upload.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(upload.width * 4),
                rows_per_image: Some(upload.height),
            },
            wgpu::Extent3d { width: upload.width, height: upload.height, depth_or_array_layers: 1 },
        );
        Ok(())
    }
}
