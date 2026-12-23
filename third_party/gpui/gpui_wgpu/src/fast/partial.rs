use collections::FxHashMap;
use gpui::{
    AtlasTextureId, AtlasTile, DamageArea, DynamicTextureId, PaintedPath, PrimitiveSignature, Quad,
    Scene, SceneSight, TileCoord, damage_plan, decode_layer_tile, erase_signature,
    primitive_signatures,
};

use crate::fast::frame::FrameTarget;
use crate::wgpu_renderer::{NativeViewHoles, native_view_erases};

fn wanted(adapter: &wgpu::AdapterInfo) -> bool {
    match std::env::var("GPUI_PARTIAL_REDRAW").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => adapter.device_type == wgpu::DeviceType::Cpu,
    }
}

pub(crate) fn surface_usage(
    adapter: &wgpu::AdapterInfo,
    offered: wgpu::TextureUsages,
) -> wgpu::TextureUsages {
    let copied = if wanted(adapter) {
        offered & wgpu::TextureUsages::COPY_DST
    } else {
        wgpu::TextureUsages::empty()
    };
    wgpu::TextureUsages::RENDER_ATTACHMENT | copied
}

#[derive(Default)]
pub(crate) struct Uploads {
    flushes: u64,
    live: FxHashMap<(AtlasTextureId, u32), u64>,
}

impl Uploads {
    pub(crate) fn record(&mut self, tile: &AtlasTile) {
        self.live
            .insert((tile.texture_id, tile.tile_id.0), self.flushes);
    }

    pub(crate) fn remove(&mut self, tile: &AtlasTile) {
        self.live.remove(&(tile.texture_id, tile.tile_id.0));
    }

    pub(crate) fn clear(&mut self) {
        self.live.clear();
    }

    pub(crate) fn flushed(&mut self) {
        self.flushes += 1;
    }

    fn changed(&self, tile: &AtlasTile, seen: u64) -> bool {
        self.live
            .get(&(tile.texture_id, tile.tile_id.0))
            .is_none_or(|flushes| *flushes >= seen)
    }
}

pub(crate) struct FrameInput<'a> {
    pub(crate) scene: &'a Scene,
    pub(crate) view: &'a wgpu::TextureView,
    pub(crate) clear: wgpu::Color,
    pub(crate) rasterized: &'a [(usize, TileCoord)],
    pub(crate) holes: Option<&'a NativeViewHoles>,
    pub(crate) corners: &'a [Quad],
}

pub(crate) struct Canvas {
    pub(crate) view: wgpu::TextureView,
    pub(crate) damage: Option<Vec<DamageArea>>,
    seen: u64,
    signatures: Vec<PrimitiveSignature>,
    _paths_keep_their_addresses: Vec<PaintedPath>,
}

impl Canvas {
    pub(crate) fn copy_to(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        encoder.copy_texture_to_texture(
            self.view.texture().as_image_copy(),
            view.texture().as_image_copy(),
            view.texture().size(),
        );
    }
}

#[derive(Default)]
pub(crate) struct Partial {
    on: bool,
    pub(crate) canvas: Option<Canvas>,
}

impl Partial {
    pub(crate) fn for_adapter(adapter: &wgpu::AdapterInfo) -> Self {
        Self {
            on: wanted(adapter),
            canvas: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn enabled() -> Self {
        Self {
            on: true,
            canvas: None,
        }
    }

    pub(crate) fn forget(&mut self) {
        self.canvas = None;
    }

    pub(crate) fn begin<'a>(
        &mut self,
        target: &FrameTarget,
        frame: &FrameInput,
        paths: impl Iterator<Item = &'a PaintedPath>,
    ) -> Option<Canvas> {
        let last = self.canvas.take();
        let shown = frame.view.texture();
        if !self.on
            || frame.clear != wgpu::Color::TRANSPARENT
            || !shown.usage().contains(wgpu::TextureUsages::COPY_DST)
        {
            return None;
        }
        let last = last.filter(|canvas| {
            let texture = canvas.view.texture();
            texture.size() == shown.size() && texture.format() == shown.format()
        });
        let uploads = target.atlas.fast_uploads();
        let seen = last.as_ref().map_or(0, |canvas| canvas.seen);
        let layers = &frame.scene.layers.frames;
        let fresh = |tile: &AtlasTile| match decode_layer_tile(tile.texture_id, tile.tile_id) {
            Some((key, coord)) => frame
                .rasterized
                .iter()
                .any(|&(layer, tile)| tile == coord && layers[layer].key == key),
            None => {
                DynamicTextureId::from_atlas_texture_id(tile.texture_id).is_some()
                    || uploads.changed(tile, seen)
            }
        };
        let erases = |scene: &Scene| {
            frame
                .holes
                .map(|holes| native_view_erases(&scene.native_views, holes))
                .unwrap_or_default()
        };
        let sight = SceneSight {
            fresh: &fresh,
            erases: Some(&erases),
        };
        let mut signatures = primitive_signatures(frame.scene, &sight)?;
        signatures.extend(frame.corners.iter().map(|corner| {
            erase_signature(&Quad {
                order: u32::MAX,
                ..*corner
            })
        }));
        let window = DamageArea {
            x0: 0.,
            y0: 0.,
            x1: shown.width() as f32,
            y1: shown.height() as f32,
        };
        let damage = last
            .as_ref()
            .and_then(|canvas| damage_plan(&canvas.signatures, &signatures, window))
            .filter(|plan| plan.shift.is_none())
            .map(|plan| plan.damage);
        Some(Canvas {
            damage,
            seen: uploads.flushes,
            signatures,
            _paths_keep_their_addresses: paths.cloned().collect(),
            view: last.map_or_else(|| canvas_view(target.device, shown), |canvas| canvas.view),
        })
    }
}

fn canvas_view(device: &wgpu::Device, shown: &wgpu::Texture) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("partial_redraw_canvas"),
            size: shown.size(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: shown.format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}
