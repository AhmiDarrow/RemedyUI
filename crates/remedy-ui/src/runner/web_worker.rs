use remedy_ui_bridge_web::render_worker::{self, RenderWorker, WorkerState};
use remedy_ui_engine::compositor::{
    FramePlan,
    worker_transport::{TileUpload, WorkerFrame},
};
use remedy_ui_engine::paint::Item;
use remedy_ui_engine::render_cpu::CpuRenderer;
use remedy_ui_engine::render_gpu::GpuError;

use super::{App, Color, Compositor, Host, RendererChoice, RendererKind, Ui, WindowId};

pub(super) struct WorkerPresent {
    pub(super) selected: bool,
    attempted: bool,
    started_frames: bool,
    visible: bool,
    worker: Option<RenderWorker>,
    raster: Option<CpuRenderer>,
}

impl WorkerPresent {
    pub(super) fn new(renderer: RendererChoice) -> Self {
        Self {
            selected: renderer != RendererChoice::Cpu && render_worker::configured_url().is_some(),
            attempted: false,
            started_frames: false,
            visible: false,
            worker: None,
            raster: None,
        }
    }

    pub(super) fn before_frame(
        &mut self,
        window: WindowId,
        ui: &Ui,
        compositor: Option<&mut Compositor>,
        host: &mut dyn Host,
        key: u64,
        app: &App,
    ) -> bool {
        if self.selected && !self.attempted {
            self.attempted = true;
            let wake = ui.clone();
            match render_worker::start_for_window(window, move |_| wake.request_frame()) {
                Ok(worker) => self.worker = worker,
                Err(error) => super::note_graphics_problem(&GpuError::Surface(error.to_string())),
            }
        }
        let Some(worker) = &self.worker else { return false };
        match worker.state() {
            WorkerState::Starting => false,
            WorkerState::Pending(_) => true,
            WorkerState::Failed => {
                self.fall_back(window, host, key, app);
                if let Some(compositor) = compositor {
                    compositor.invalidate_tiles();
                }
                false
            }
            WorkerState::Ready => {
                if !self.started_frames
                    && let Some(compositor) = compositor
                {
                    // CPU and worker do not share their tile caches.
                    compositor.invalidate_tiles();
                    self.started_frames = true;
                }
                if !self.visible && worker.last_ack().is_some() {
                    self.visible = true;
                    app.0.borrow_mut().renderers.insert(key, RendererKind::Gpu);
                    host.renderer_changed(window, true);
                }
                false
            }
        }
    }

    pub(super) fn is_ready(&self) -> bool {
        self.worker.as_ref().is_some_and(|worker| worker.state() == WorkerState::Ready)
    }

    pub(super) fn submit(
        &mut self,
        mut plan: FramePlan,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<(), GpuError> {
        let worker = self.worker.as_mut().ok_or(GpuError::Pending)?;
        let raster = self.raster.get_or_insert_with(CpuRenderer::new);
        let mut uploads = Vec::with_capacity(plan.raster.len());
        for request in std::mem::take(&mut plan.raster) {
            if request.content.items().iter().any(|item| match item {
                Item::Texture { .. } => true,
                Item::Video { frame, .. } => frame.gpu.is_some(),
                _ => false,
            }) {
                return Err(GpuError::Render(
                    "a device-owned texture cannot be sent to the WebGL worker".into(),
                ));
            }
            let frame = raster
                .render_with(
                    &request.content,
                    request.width,
                    request.height,
                    request.raster_transform(),
                    Color::TRANSPARENT,
                )
                .map_err(|error| GpuError::Render(error.to_string()))?;
            uploads.push(TileUpload {
                layer: request.layer,
                key: request.key,
                width: frame.width,
                height: frame.height,
                rgba: frame.pixels,
            });
        }
        let packet = WorkerFrame { width, height, background, plan, uploads }
            .encode()
            .map_err(|error| GpuError::Render(error.to_string()))?;
        worker
            .try_submit_bytes(&packet)
            .map_err(|error| GpuError::Render(error.to_string()))?
            .ok_or(GpuError::Pending)?;
        Ok(())
    }

    pub(super) fn fall_back(&mut self, window: WindowId, host: &mut dyn Host, key: u64, app: &App) {
        self.worker = None;
        self.raster = None;
        self.visible = false;
        app.0.borrow_mut().renderers.insert(key, RendererKind::Cpu);
        host.renderer_changed(window, false);
    }
}
