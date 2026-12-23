use crate::WgpuRenderer;
use crate::wgpu_renderer::{RendererState, WgpuRendererCore};
use gpui::{DevicePixels, Scene, size};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(crate) enum FirstFrame {
    #[default]
    Undrawn,
    Drawing {
        done: Arc<AtomicBool>,
        configured: wgpu::SurfaceConfiguration,
    },
    Drawn,
}

impl FirstFrame {
    pub(crate) fn is_drawing(&self) -> bool {
        matches!(self, Self::Drawing { .. })
    }
}

fn draw_offscreen(
    core: &mut WgpuRendererCore,
    config: &wgpu::SurfaceConfiguration,
    scene: &Scene,
) -> anyhow::Result<Arc<AtomicBool>> {
    let texture = core
        .resources
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen_first_frame"),
            size: wgpu::Extent3d {
                width: config.width,
                height: config.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
    core.render_frame(
        scene,
        &texture.create_view(&wgpu::TextureViewDescriptor::default()),
        size(
            DevicePixels(config.width as i32),
            DevicePixels(config.height as i32),
        ),
        wgpu::Color::TRANSPARENT,
    )?;
    let done = Arc::new(AtomicBool::new(false));
    core.resources.queue.on_submitted_work_done({
        let done = Arc::clone(&done);
        move || done.store(true, Ordering::Release)
    });
    Ok(done)
}

impl WgpuRenderer {
    pub fn first_frame_held(&self) -> bool {
        self.fast_first_frame.is_drawing()
    }

    pub fn first_frame_pending(&mut self) -> bool {
        let FirstFrame::Drawing { done, configured } = &self.fast_first_frame else {
            return false;
        };
        if let RendererState::Ready { surface, core } = &self.state
            && !self.device_lost()
        {
            let polled = core.resources.device.poll(wgpu::PollType::Poll);
            if polled.is_ok() && !done.load(Ordering::Acquire) {
                return true;
            }
            if *configured != self.surface_config {
                surface.configure(&core.resources.device, &self.surface_config);
            }
        }
        self.fast_first_frame = FirstFrame::Drawn;
        false
    }

    pub fn holds_first_frame(&mut self, scene: &Scene) -> bool {
        if let FirstFrame::Undrawn = self.fast_first_frame
            && let RendererState::Ready { core, .. } = &mut self.state
        {
            self.fast_first_frame = FirstFrame::Drawn;
            if core.adapter_info.device_type == wgpu::DeviceType::Cpu {
                match draw_offscreen(core, &self.surface_config, scene) {
                    Ok(done) => {
                        self.fast_first_frame = FirstFrame::Drawing {
                            done,
                            configured: self.surface_config.clone(),
                        };
                        return true;
                    }
                    Err(error) => log::error!("{error:#}"),
                }
            }
        }
        self.first_frame_pending()
    }
}
