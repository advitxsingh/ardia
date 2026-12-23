use super::first_frame_hold::Hold;
use crate::WgpuRenderer;
use crate::wgpu_renderer::{RendererState, WgpuRendererCore};
use gpui::{DevicePixels, Scene, size};
use std::time::Instant;

#[derive(Default)]
pub(crate) enum FirstFrame {
    #[default]
    Undrawn,
    Drawing {
        hold: Hold,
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
) -> anyhow::Result<Hold> {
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
    let hold = Hold::new(Instant::now());
    core.resources.queue.on_submitted_work_done(hold.on_drawn());
    Ok(hold)
}

impl WgpuRenderer {
    pub fn first_frame_held(&self) -> bool {
        self.fast_first_frame.is_drawing()
    }

    pub fn first_frame_pending(&mut self) -> bool {
        let FirstFrame::Drawing { hold, configured } = &self.fast_first_frame else {
            return false;
        };
        if let RendererState::Ready { surface, core } = &self.state
            && !self.device_lost()
        {
            let polled = core.resources.device.poll(wgpu::PollType::Poll);
            if polled.is_ok() && hold.lasts(Instant::now()) {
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
                    Ok(hold) => {
                        self.fast_first_frame = FirstFrame::Drawing {
                            hold,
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
