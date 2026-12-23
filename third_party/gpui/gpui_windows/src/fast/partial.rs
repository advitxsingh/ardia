//! Partial redraw on software adapters: a frame that differs little from
//! the last one is made from it, not drawn whole.
//!
//! GPUI draws every frame whole. On a GPU that is cheap; on WARP (a machine
//! without a GPU) the cost of a frame is the pixels it shades, and a
//! scrolled frame shades the whole window although almost all of it only
//! moved. Measured on a 1440x900 window on two cores, after overdraw
//! culling: ~100 ms a scrolled frame drawn whole, ~19 ms made from the
//! last one.
//!
//! The frames are drawn into two canvases, in turn, and the canvas is
//! copied to the swap chain's buffer. Each frame's primitives are reduced
//! to *signatures* ([`Sig`]: what a primitive looks like apart from where it
//! is, its bounds, its mask, what it may touch) and compared with the last
//! frame's ([`plan`]):
//!
//! - Nothing changed: the last canvas is shown again.
//! - Otherwise the last canvas is copied, and the scene is drawn again only
//!   inside the *damage*: the rectangles of the primitives that came, went
//!   or changed, scissored.
//! - A scroll: when the changed primitives are the same ones moved by one
//!   whole number of pixels vertically inside one clip, that clip's pixels
//!   are copied moved, and the damage is the strip the scroll exposed, what
//!   did not move with it, and what else changed.
//!
//! What keeps this exact:
//!
//! - A pixel outside the damage is covered by the same primitives as its
//!   source pixel in the last frame: moved pairs (same look, same clip where
//!   the copy lands), or *plain* quads that did not move (a solid, square,
//!   borderless quad is the same colour everywhere; only the bands at its
//!   top and bottom that the copy moved are damaged). Everything else over
//!   the scrolled clip is damaged.
//! - The primitives a kept pixel is made of are painted in the same order
//!   as before: the draw orders of kept primitives must rise together in
//!   both frames, else the frame is drawn whole.
//! - A tile uploaded since the last frame (an image replaced in its atlas
//!   slot, a glyph evicted and rasterized again) makes its sprites changed,
//!   whatever their bytes say ([`Uploads`]); a dynamic texture's sprites
//!   always are.
//! - A sprite drawn through a transformation (a rotating icon) reaches
//!   wherever its matrix takes its bounds, and is never a moved pair.
//! - A change of the clear colour (the window's background appearance)
//!   draws the frame whole.
//! - A rounded clip (a sprite standing for a scene drawn through its
//!   rounded bounds) looks like that scene seen from the sprite: its
//!   signature is the scene's, relative to it, so it stays or moves as one.
//! - Nothing is copied for a fractional scroll offset or a clip off the
//!   pixel grid: what moved is damage, or the frame is drawn whole. Frames
//!   with scroll layers or surfaces, or with damage over [`MAX_DAMAGE`] of
//!   the window, are drawn whole.
//!
//! One difference remains: an image drawn scaled samples its texture at
//! positions computed in floating point from where it is, so the same image
//! drawn 48 pixels higher can differ by 1/255 in a few pixels. A moved pixel
//! was drawn once, wherever it was first drawn, and copied since; a copy
//! adds nothing, so the difference never grows. Images drawn at their own
//! size, glyphs and quads move exactly.
//!
//! On software adapters only ([`wanted`]): on a GPU a whole frame costs
//! less than the comparison saves.

use std::collections::HashSet;

use anyhow::{Context as _, Result};
use gpui::{
    AtlasTextureId, AtlasTextureKind, AtlasTile, DamageArea as Area, DamagePlan as Plan,
    PrimitiveSignature as Sig, Scene, SceneSight, damage_plan as plan,
    primitive_signatures as signatures,
};
use windows::Win32::{
    Foundation::RECT,
    Graphics::{
        Direct3D11::{
            D3D11_BIND_RENDER_TARGET, D3D11_BOX, D3D11_CULL_BACK, D3D11_FILL_SOLID,
            D3D11_RASTERIZER_DESC, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
            ID3D11DeviceContext, ID3D11DeviceContext1, ID3D11RasterizerState,
            ID3D11RenderTargetView, ID3D11Texture2D, ID3D11View,
        },
        Dxgi::{Common::DXGI_SAMPLE_DESC, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1},
    },
};
use windows_core::Interface;

use crate::DirectXAtlas;
use crate::directx_renderer::RENDER_TARGET_FORMAT;

/// Whether frames on `adapter` are made from the last one: on a software
/// adapter (WARP, the Microsoft Basic Render Driver, which Windows also
/// lists without the software flag). `GPUI_PARTIAL_REDRAW=1` turns it on
/// everywhere, `=0` off.
pub(crate) fn wanted(adapter: &IDXGIAdapter1) -> bool {
    match std::env::var("GPUI_PARTIAL_REDRAW").as_deref() {
        Ok("1") => return true,
        Ok("0") => return false,
        _ => {}
    }
    // SAFETY: a query on a live adapter.
    unsafe { adapter.GetDesc1() }.is_ok_and(|desc| {
        desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
            || (desc.VendorId, desc.DeviceId) == (0x1414, 0x8c)
    })
}

// --- Tiles uploaded since the last frame -------------------------------------

/// The atlas tiles uploaded since the last frame was drawn: their sprites
/// show something new even when their primitives are byte for byte the
/// last frame's (the atlas gives a freed tile's place and id out again).
#[derive(Default)]
pub(crate) struct Uploads {
    tiles: HashSet<(AtlasTextureId, u32)>,
    /// More uploads than are worth keeping (nothing takes them: the window
    /// is drawn another way): the next frame is drawn whole.
    lost: bool,
}

impl Uploads {
    /// The most tiles kept between two frames.
    const MOST: usize = 4096;

    pub(crate) fn record(&mut self, tile: &AtlasTile) {
        if self.tiles.len() >= Self::MOST {
            self.tiles.clear();
            self.lost = true;
        }
        self.tiles.insert((tile.texture_id, tile.tile_id.0));
    }

    pub(crate) fn clear(&mut self) {
        self.tiles.clear();
        self.lost = true;
    }
}

impl DirectXAtlas {
    /// The tiles uploaded since this was last called; `None` when they are
    /// not all known.
    pub(crate) fn take_uploads(&self) -> Option<HashSet<(AtlasTextureId, u32)>> {
        let mut state = self.0.lock();
        let uploads = &mut state.backend.fast_partial_uploads;
        let tiles = std::mem::take(&mut uploads.tiles);
        (!std::mem::take(&mut uploads.lost)).then_some(tiles)
    }
}

// --- Drawing -----------------------------------------------------------------

/// What draws a scene for [`Partial::frame`].
pub(crate) trait Drawer {
    /// The colour a frame is cleared to.
    fn clear(&self) -> [f32; 4];
    /// What a frame needs before anything is drawn (the tile cache's and
    /// the rounded clips' frame), drawn or not.
    fn prepare(&mut self) -> Result<()>;
    /// Makes `target` the render target, cleared, with the frame's state bound.
    fn begin(&mut self, target: &Option<ID3D11RenderTargetView>) -> Result<()>;
    /// Uploads the scene's primitives.
    fn upload(&mut self) -> Result<()>;
    /// Draws the uploaded scene into the target; `false` when it could not.
    fn draw(&mut self) -> Result<bool>;
}

/// The scissor test turned on in the rasterizer state that is bound, until
/// dropped: whatever happens meanwhile, the state that was bound is back.
struct Scissor<'a> {
    context: &'a ID3D11DeviceContext,
    bound: Option<ID3D11RasterizerState>,
}

impl<'a> Scissor<'a> {
    fn on(device: &ID3D11Device, context: &'a ID3D11DeviceContext) -> Result<Scissor<'a>> {
        // SAFETY: queries on the device's thread; out-pointers to locals.
        unsafe {
            let bound = context.RSGetState().ok();
            // Direct3D's state when none is bound.
            let mut desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_BACK,
                DepthClipEnable: true.into(),
                ..Default::default()
            };
            if let Some(bound) = &bound {
                bound.GetDesc(&mut desc);
            }
            desc.ScissorEnable = true.into();
            let mut scissored = None;
            device.CreateRasterizerState(&desc, Some(&mut scissored))?;
            context.RSSetState(scissored.as_ref());
            Ok(Scissor { context, bound })
        }
    }
}

impl Drop for Scissor<'_> {
    fn drop(&mut self) {
        // SAFETY: the state that was bound, on the device's thread.
        unsafe { self.context.RSSetState(self.bound.as_ref()) };
    }
}

fn rect(area: &Area) -> RECT {
    RECT {
        left: area.x0 as i32,
        top: area.y0 as i32,
        right: area.x1 as i32,
        bottom: area.y1 as i32,
    }
}

struct Canvas {
    size: (u32, u32),
    textures: [ID3D11Texture2D; 2],
    views: [Option<ID3D11RenderTargetView>; 2],
    current: usize,
    last: Vec<Sig>,
    /// What the last frame was cleared to.
    clear: [f32; 4],
}

/// A window's partial redraw.
#[derive(Default)]
pub(crate) struct Partial {
    on: bool,
    canvas: Option<Canvas>,
    /// How the last frame was made (tests).
    pub(crate) last_plan: Option<Plan>,
}

impl Partial {
    pub(crate) fn for_adapter(adapter: &IDXGIAdapter1) -> Partial {
        Partial {
            on: wanted(adapter),
            ..Default::default()
        }
    }

    #[cfg(test)]
    pub(crate) fn enabled() -> Partial {
        Partial {
            on: true,
            ..Default::default()
        }
    }

    /// Forgets the last frame (the device is new, or the frame was drawn
    /// another way).
    pub(crate) fn reset(&mut self) {
        self.canvas = None;
        self.last_plan = None;
    }

    /// Draws `scene` with `drawer` into a canvas, from the last frame where
    /// it can, and returns the canvas; `None` when the frame is the
    /// caller's to draw (off, or the scene cannot be compared).
    pub(crate) fn frame(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        size: (u32, u32),
        scene: &Scene,
        uploaded: &HashSet<(AtlasTextureId, u32)>,
        drawer: &mut dyn Drawer,
    ) -> Result<Option<ID3D11Texture2D>> {
        self.last_plan = None;
        if !self.on {
            return Ok(None);
        }
        let dynamic = |id: AtlasTextureId| {
            id.kind == AtlasTextureKind::Polychrome
                && crate::fast::dynamic_textures::view(id).is_some()
        };
        let fresh = |tile: &AtlasTile| {
            uploaded.contains(&(tile.texture_id, tile.tile_id.0)) || dynamic(tile.texture_id)
        };
        let sight = SceneSight {
            fresh: &fresh,
            erases: None,
        };
        let Some(sigs) = signatures(scene, &sight) else {
            self.canvas = None;
            return Ok(None);
        };
        // `ClearView` clears the damage alone.
        let Ok(context1) = context.cast::<ID3D11DeviceContext1>() else {
            self.canvas = None;
            return Ok(None);
        };
        if self.canvas.as_ref().is_none_or(|c| c.size != size) {
            self.canvas = Some(Canvas::new(device, size)?);
        }
        let canvas = self.canvas.as_mut().context("canvas")?;
        let view = Area {
            x0: 0.0,
            y0: 0.0,
            x1: size.0 as f32,
            y1: size.1 as f32,
        };
        let clear = drawer.clear();
        // Another clear colour (the window's background appearance changed)
        // shows wherever nothing is drawn: the frame is drawn whole.
        let plan = if canvas.last.is_empty() || canvas.clear != clear {
            None
        } else {
            plan(&canvas.last, &sigs, view)
        };
        let drawn = match canvas.make(
            device,
            context,
            &context1,
            scene,
            plan.as_ref(),
            clear,
            drawer,
        ) {
            Ok(true) => true,
            Ok(false) => {
                self.canvas = None;
                return Ok(None);
            }
            Err(error) => {
                // The canvas is half drawn.
                self.canvas = None;
                return Err(error);
            }
        };
        debug_assert!(drawn);
        canvas.last = sigs;
        canvas.clear = clear;
        let texture = canvas.textures[canvas.current].clone();
        self.last_plan = plan;
        Ok(Some(texture))
    }
}

impl Canvas {
    /// Makes the next frame by `plan` (`None`: whole); `false` when the
    /// scene could not be drawn.
    #[allow(clippy::too_many_arguments)]
    fn make(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        context1: &ID3D11DeviceContext1,
        scene: &Scene,
        plan: Option<&Plan>,
        clear: [f32; 4],
        drawer: &mut dyn Drawer,
    ) -> Result<bool> {
        drawer.prepare()?;
        let next = 1 - self.current;
        let Some(plan) = plan else {
            drawer.begin(&self.views[next])?;
            drawer.upload()?;
            self.current = next;
            return drawer.draw();
        };
        // Nothing changed: the last canvas again.
        if plan.shift.is_none() && plan.damage.is_empty() {
            return Ok(true);
        }
        drawer.begin(&self.views[next])?;
        // SAFETY: Direct3D calls on the device's thread with live objects;
        // the boxes lie within the canvases.
        unsafe {
            context.CopyResource(&self.textures[next], &self.textures[self.current]);
            if let Some((from, to)) = &plan.shift {
                let from_box = D3D11_BOX {
                    left: from.x0 as u32,
                    top: from.y0 as u32,
                    front: 0,
                    right: from.x1 as u32,
                    bottom: from.y1 as u32,
                    back: 1,
                };
                context.CopySubresourceRegion(
                    &self.textures[next],
                    0,
                    to.x0 as u32,
                    to.y0 as u32,
                    0,
                    &self.textures[self.current],
                    0,
                    Some(&from_box),
                );
            }
        }
        let rects: Vec<RECT> = plan.damage.iter().map(rect).collect();
        let mut drawn = true;
        if !rects.is_empty() {
            if let Some(target) = self.views[next].as_ref() {
                // SAFETY: as above.
                unsafe { context1.ClearView(&target.cast::<ID3D11View>()?, &clear, Some(&rects)) };
            }
            let _scissor = Scissor::on(device, context)?;
            // Drawing a rounded clip uploads its content over the scene's.
            let upload_each = !scene.layers.frames.is_empty();
            drawer.upload()?;
            for (n, rect) in rects.iter().enumerate() {
                if n > 0 && upload_each {
                    drawer.upload()?;
                }
                // SAFETY: as above.
                unsafe { context.RSSetScissorRects(Some(std::slice::from_ref(rect))) };
                drawn = drawn && drawer.draw()?;
            }
        }
        self.current = next;
        Ok(drawn)
    }

    fn new(device: &ID3D11Device, (width, height): (u32, u32)) -> Result<Canvas> {
        let make = || -> Result<(ID3D11Texture2D, Option<ID3D11RenderTargetView>)> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: RENDER_TARGET_FORMAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut texture = None;
            let mut view = None;
            // SAFETY: a valid description; out-pointers to locals.
            unsafe {
                device.CreateTexture2D(&desc, None, Some(&mut texture))?;
                let texture = texture.context("canvas texture")?;
                device.CreateRenderTargetView(&texture, None, Some(&mut view))?;
                Ok((texture, view))
            }
        };
        let (a, a_view) = make()?;
        let (b, b_view) = make()?;
        Ok(Canvas {
            size: (width, height),
            textures: [a, b],
            views: [a_view, b_view],
            current: 0,
            last: Vec::new(),
            clear: [0.0; 4],
        })
    }
}

// --- The renderer ------------------------------------------------------------

struct RendererDrawer<'a> {
    renderer: &'a mut crate::DirectXRenderer,
    scene: &'a Scene,
    clear: [f32; 4],
    /// The window's own render target view, while a canvas's is in its place.
    window: Option<Option<ID3D11RenderTargetView>>,
}

impl RendererDrawer<'_> {
    fn depth_scale(&self) -> f32 {
        gpui::quad_depth_scale(self.scene.quads.len())
    }
}

impl Drawer for RendererDrawer<'_> {
    fn clear(&self) -> [f32; 4] {
        self.clear
    }

    fn prepare(&mut self) -> Result<()> {
        // As `render` begins: the tile cache's frame (tiles of layers that
        // are gone age out) and the rounded clips'.
        crate::fast::layers::raster::rasterize_tiles(self.renderer, self.scene)
    }

    fn begin(&mut self, target: &Option<ID3D11RenderTargetView>) -> Result<()> {
        // The renderer draws into its resources' view (paths composite
        // through it): the canvas's takes its place for the frame.
        let resources = self
            .renderer
            .resources
            .as_mut()
            .context("resources missing")?;
        let window = std::mem::replace(&mut resources.render_target_view, target.clone());
        self.window.get_or_insert(window);
        self.renderer.pre_draw(&self.clear, self.depth_scale())
    }

    fn upload(&mut self) -> Result<()> {
        self.renderer.upload_scene_buffers(self.scene)
    }

    fn draw(&mut self) -> Result<bool> {
        crate::fast::frame::draw_batches(self.renderer, self.scene)
    }
}

impl Drop for RendererDrawer<'_> {
    fn drop(&mut self) {
        if let (Some(window), Some(resources)) =
            (self.window.take(), self.renderer.resources.as_mut())
        {
            resources.render_target_view = window;
        }
    }
}

/// Draws `scene` into the window's buffer from the last frame, in place of
/// `DirectXRenderer::render`; `false` when the frame is `render`'s to draw.
pub(crate) fn draw(
    renderer: &mut crate::DirectXRenderer,
    scene: &Scene,
    background: gpui::WindowBackgroundAppearance,
) -> Result<bool> {
    // As `render` clears.
    let clear = match background {
        gpui::WindowBackgroundAppearance::Opaque => [1.0f32; 4],
        _ => [0.0f32; 4],
    };
    let mut partial = std::mem::take(&mut renderer.fast_partial);
    let drawn = (|| -> Result<bool> {
        let Some(uploaded) = renderer.atlas.take_uploads() else {
            partial.reset();
            return Ok(false);
        };
        let devices = renderer.devices.as_ref().context("devices missing")?;
        let (device, context) = (devices.device.clone(), devices.device_context.clone());
        let size = (renderer.width, renderer.height);
        let canvas = {
            let mut drawer = RendererDrawer {
                renderer,
                scene,
                clear,
                window: None,
            };
            partial.frame(&device, &context, size, scene, &uploaded, &mut drawer)?
        };
        let Some(canvas) = canvas else {
            return Ok(false);
        };
        let resources = renderer.resources.as_ref().context("resources missing")?;
        let buffer = resources
            .render_target
            .as_ref()
            .context("render target missing")?;
        // SAFETY: two live textures of the window's size and format.
        unsafe { context.CopyResource(buffer, &canvas) };
        Ok(true)
    })();
    if !matches!(drawn, Ok(true)) {
        partial.reset();
    }
    renderer.fast_partial = partial;
    drawn
}
