use std::sync::{Arc, Mutex};

use arrayvec::ArrayVec;
use batch::*;
use common::{Color, Rect, RectTexCoords, Size, Vec2, time::PerfTimer};
use target::*;
pub use texture::WgpuTexture;
use texture::*;
use vertex::*;

use super::{
    RenderStats,
    RenderSystemBackend,
    capture::{self, CaptureId, CaptureQueue, CaptureResult, CapturedImage},
    ui_draw::{UiDrawData, UiIndex, UiVertex},
};
use crate::log;

mod batch;
mod pipeline;
mod target;
mod texture;
mod vertex;

// ----------------------------------------------
// ShaderUniforms (struct Uniforms in shaders)
// ----------------------------------------------

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct ShaderUniforms {
    viewport_size: [f32; 2],
    _padding: [f32; 2], // Align to 16 bytes for uniform buffer.
}

// ----------------------------------------------
// Presentation
// ----------------------------------------------

// Where each frame ends up: the window's surface, presented every frame, or (headless) a
// framebuffer-sized texture that nothing shows, which captures read like the surface.
enum Presentation {
    Surface {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },

    #[cfg(feature = "desktop")]
    Offscreen(OffscreenScreen),
}

impl Presentation {
    fn surface(&self) -> Option<&wgpu::Surface<'static>> {
        match self {
            Self::Surface { surface, .. } => Some(surface),

            #[cfg(feature = "desktop")]
            Self::Offscreen(_) => None,
        }
    }
}

// The headless stand-in for the window's surface.
#[cfg(feature = "desktop")]
struct OffscreenScreen {
    texture: wgpu::Texture,
    view: wgpu::TextureView,

    // The last frame's work. Nothing paces a headless run as presenting does, so each frame waits
    // for the one before it to finish, rather than queueing frames on the GPU without limit.
    last_submission: Option<wgpu::SubmissionIndex>,
}

#[cfg(feature = "desktop")]
impl OffscreenScreen {
    fn new(device: &wgpu::Device, size: Size, format: wgpu::TextureFormat) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen_screen"),
            size: wgpu::Extent3d { width: size.width as u32, height: size.height as u32, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self { texture, view, last_submission: None }
    }
}

// The texture a frame is drawn into: the surface's for the frame, or the offscreen screen's.
struct FrameScreen {
    view: wgpu::TextureView,
    surface_texture: Option<wgpu::SurfaceTexture>, // Presented once the frame is submitted.
}

// ----------------------------------------------
// WgpuSystemState
// ----------------------------------------------

// All Wgpu resources, created during initialize().
struct WgpuSystemState {
    // Core wgpu state.
    device: wgpu::Device,
    queue: wgpu::Queue,
    presentation: Presentation,
    screen_format: wgpu::TextureFormat, // The surface's, or the offscreen screen's.

    // Render pipelines.
    sprites_pipeline: wgpu::RenderPipeline,
    lines_pipeline: wgpu::RenderPipeline,
    points_pipeline: wgpu::RenderPipeline,
    ui_pipeline: wgpu::RenderPipeline,
    blit_pipeline: wgpu::RenderPipeline,

    // Shared bind group layouts.
    texture_bind_group_layout: wgpu::BindGroupLayout,
    blit_texture_layout: wgpu::BindGroupLayout,

    // Per-frame uniform buffer + bind group.
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,

    // CPU-side batches.
    sprites_batch: DrawBatch<SpriteVertex2D, SpriteIndex2D>,
    lines_batch: DrawBatch<LineVertex2D, LineIndex2D>,
    points_batch: DrawBatch<PointVertex2D, PointIndex2D>,

    // GPU-side buffers.
    sprites_gpu: GpuVertexIndexBuffers,
    lines_gpu: GpuVertexIndexBuffers,
    points_gpu: GpuVertexIndexBuffers,
    ui_gpu: GpuVertexIndexBuffers,

    // Offscreen render target.
    offscreen_render_target: RenderTarget,

    // Frame captures waiting for their readback buffer to be mapped.
    captures_in_flight: Vec<CaptureReadback>,

    // Frame state.
    frame_started: bool,
    viewport: Rect,
    framebuffer_size: Size,
    clear_color: Color,
    stats: RenderStats,
}

impl WgpuSystemState {
    // The texture to draw this frame into. A surface whose texture is outdated or lost is
    // configured again first. None if there's none to draw to this frame (the window hidden).
    fn acquire_screen(&mut self) -> Option<FrameScreen> {
        match &self.presentation {
            Presentation::Surface { .. } => {
                let surface_texture = self.acquire_surface_texture()?;
                let view = surface_texture.texture.create_view(&wgpu::TextureViewDescriptor::default());
                Some(FrameScreen { view, surface_texture: Some(surface_texture) })
            }

            #[cfg(feature = "desktop")]
            Presentation::Offscreen(screen) => Some(FrameScreen { view: screen.view.clone(), surface_texture: None }),
        }
    }

    // This frame's surface texture, the surface configured again first if it's outdated or lost;
    // None if there's none to draw to this frame.
    fn acquire_surface_texture(&mut self) -> Option<wgpu::SurfaceTexture> {
        let current = match self.presentation.surface()?.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.reconfigure_surface();
                self.presentation.surface()?.get_current_texture()
            }
            current => current,
        };
        match current {
            wgpu::CurrentSurfaceTexture::Success(texture) | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => {
                Some(texture)
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => None,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                log::error!(log::channel!("render"), "Wgpu surface still unusable after reconfiguring: skipping a frame.");
                None
            }
            wgpu::CurrentSurfaceTexture::Validation => panic!("Failed to acquire the Wgpu surface texture!"),
        }
    }

    // Sizes the surface or the offscreen screen to the framebuffer.
    fn reconfigure_surface(&mut self) {
        match &mut self.presentation {
            Presentation::Surface { surface, config } => {
                config.width = self.framebuffer_size.width as u32;
                config.height = self.framebuffer_size.height as u32;
                surface.configure(&self.device, config);
            }

            #[cfg(feature = "desktop")]
            Presentation::Offscreen(screen) => {
                let size = screen.texture.size();
                if size.width != self.framebuffer_size.width as u32 || size.height != self.framebuffer_size.height as u32 {
                    *screen = OffscreenScreen::new(&self.device, self.framebuffer_size, self.screen_format);
                }
            }
        }
    }

    // Presents the frame just submitted, or (headless) waits for the frame before it to finish.
    fn present(&mut self, frame_screen: FrameScreen, submission: wgpu::SubmissionIndex) {
        if let Some(surface_texture) = frame_screen.surface_texture {
            self.queue.present(surface_texture);
        }

        #[cfg(feature = "desktop")]
        if let Presentation::Offscreen(screen) = &mut self.presentation
            && let Some(previous) = screen.last_submission.replace(submission)
            && let Err(err) = self.device.poll(wgpu::PollType::Wait { submission_index: Some(previous), timeout: None })
        {
            log::error!(log::channel!("render"), "Wgpu device poll failed: {err}");
        }

        #[cfg(not(feature = "desktop"))]
        let _ = submission;
    }

    fn set_viewport_size(&mut self, new_size: Size) {
        debug_assert!(new_size.is_valid());
        self.viewport = Rect::from_pos_and_size(Vec2::zero(), new_size.to_vec2());
    }

    fn set_framebuffer_size(&mut self, new_size: Size) {
        debug_assert!(new_size.is_valid());

        if self.framebuffer_size != new_size {
            self.framebuffer_size = new_size;
            self.reconfigure_surface();

            // Resize offscreen RT if the new framebuffer exceeds it.
            let vp = Size::new(self.viewport.width() as i32, self.viewport.height() as i32);
            let rt_size = vp.max(new_size);
            if self.offscreen_render_target.needs_resize(rt_size) {
                self.offscreen_render_target =
                    RenderTarget::new(&self.device, rt_size, self.screen_format, &self.blit_texture_layout);
            }
        }
    }

    // Draws the offscreen RT over all of `target`. Returns the number of draw calls.
    fn encode_blit_pass(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) -> u32 {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("blit_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });

        pass.set_pipeline(&self.blit_pipeline);
        pass.set_bind_group(0, Some(self.offscreen_render_target.bind_group()), &[]);
        pass.draw(0..3, 0..1); // Fullscreen triangle, no vertex buffer.
        1
    }

    // Draws the frame's UI on top of `target`, which must be framebuffer-sized. Its vertices and
    // indices must have been uploaded to ui_gpu. Returns the number of draw calls.
    fn encode_ui_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        tex_cache: &mut super::texture::TextureCache,
        ui_draw_data: &UiDrawData,
    ) -> u32 {
        if ui_draw_data.is_empty() {
            return 0;
        }

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load, // Preserve blit result.
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });

        pass.set_pipeline(&self.ui_pipeline);
        pass.set_bind_group(0, Some(&self.uniform_bind_group), &[]);
        self.ui_gpu.bind_to_render_pass(&mut pass, vertex::size_to_index_format::<UiIndex>());

        let mut last_texture = None;
        let mut draw_calls = 0;

        for command in ui_draw_data.commands() {
            // Top-left origin, like wgpu's scissor. Always inside the framebuffer.
            let clip = command.clip_rect;
            pass.set_scissor_rect(clip.x, clip.y, clip.width, clip.height);

            if last_texture != Some(command.texture) {
                last_texture = Some(command.texture);
                let bg = tex_cache.texture_for_handle(command.texture).as_wgpu().bind_group();
                pass.set_bind_group(1, Some(bg), &[]);
            }

            let indices = command.first_index..command.first_index + command.index_count;
            pass.draw_indexed(indices, command.base_vertex as i32, 0..1);
            draw_calls += 1;
        }

        draw_calls
    }

    // Draws the frame again into a capture texture and copies it into a readback buffer.
    // The surface can't be a copy source: surfaces are configured for RENDER_ATTACHMENT only,
    // which is all that some backends (web among them) allow.
    fn encode_capture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        tex_cache: &mut super::texture::TextureCache,
        ui_draw_data: Option<&UiDrawData>, // None captures the scene only.
        ids: Vec<CaptureId>,
    ) -> CaptureReadback {
        let size = self.framebuffer_size;
        let extent = wgpu::Extent3d { width: size.width as u32, height: size.height as u32, depth_or_array_layers: 1 };

        // Same format as the surface, so the blit and UI pipelines can draw into it unchanged.
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture_target"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.screen_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        self.encode_blit_pass(encoder, &view);
        if let Some(ui_draw_data) = ui_draw_data {
            self.encode_ui_pass(encoder, &view, tex_cache, ui_draw_data);
        }

        // Buffer copy rows must be a multiple of 256 bytes.
        let row_bytes = extent.width * 4;
        let padded_row_bytes = row_bytes.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);

        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture_readback"),
            size: padded_row_bytes as u64 * extent.height as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row_bytes),
                    rows_per_image: Some(extent.height),
                },
            },
            extent,
        );

        CaptureReadback {
            ids,
            size,
            scale: capture::content_scale(size, self.viewport),
            padded_row_bytes: padded_row_bytes as usize,
            swap_red_blue: is_bgra_format(self.screen_format),
            _texture: texture,
            buffer,
            map_result: Arc::new(Mutex::new(None)),
        }
    }

    // Completes the captures whose readback buffers have been mapped.
    fn finish_mapped_captures(&mut self, captures: &mut CaptureQueue) {
        if self.captures_in_flight.is_empty() {
            return;
        }

        // Runs map callbacks on desktop. On web they run from the browser's event loop instead.
        if let Err(err) = self.device.poll(wgpu::PollType::Poll) {
            log::error!(log::channel!("render"), "Wgpu device poll failed: {err}");
        }

        self.captures_in_flight.retain(|readback| match readback.try_read() {
            Some(result) => {
                captures.finish(&readback.ids, result);
                false
            }
            None => true,
        });
    }
}

// ----------------------------------------------
// CaptureReadback
// ----------------------------------------------

// A frame capture copied into a buffer, waiting for the buffer to be mapped.
struct CaptureReadback {
    ids: Vec<CaptureId>, // Requests completed by this capture.
    size: Size,
    scale: Vec2,
    padded_row_bytes: usize,
    swap_red_blue: bool,
    _texture: wgpu::Texture, // Kept until the copy is done.
    buffer: wgpu::Buffer,
    map_result: Arc<Mutex<Option<Result<(), wgpu::BufferAsyncError>>>>, // Set by the map callback.
}

impl CaptureReadback {
    // Call after the copy has been submitted.
    fn start_map(&self) {
        let map_result = self.map_result.clone();
        self.buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
            *map_result.lock().unwrap() = Some(result);
        });
    }

    // The captured image once the buffer is mapped, or None while it's still pending.
    fn try_read(&self) -> Option<CaptureResult> {
        let map_result = self.map_result.lock().unwrap().clone();
        match map_result {
            None => None,
            Some(Err(err)) => Some(Err(format!("Failed to map the Wgpu capture buffer: {err}"))),
            Some(Ok(())) => {
                let row_bytes = self.size.width as usize * 4;
                let mut pixels = {
                    let mapped = match self.buffer.slice(..).get_mapped_range() {
                        Ok(mapped) => mapped,
                        Err(err) => {
                            self.buffer.unmap();
                            return Some(Err(format!("Failed to read the Wgpu capture buffer: {err}")));
                        }
                    };
                    capture::remove_row_padding(&mapped, row_bytes, self.padded_row_bytes, self.size.height as usize)
                };
                self.buffer.unmap();

                if self.swap_red_blue {
                    capture::swap_red_blue(&mut pixels);
                }
                capture::make_opaque(&mut pixels);

                Some(Ok(CapturedImage { size: self.size, scale: self.scale, pixels }))
            }
        }
    }
}

// Captures are read back as 8-bit RGBA or BGRA, so other surface formats aren't supported.
fn capture_format_is_supported(format: wgpu::TextureFormat) -> bool {
    matches!(format.remove_srgb_suffix(), wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm)
}

fn is_bgra_format(format: wgpu::TextureFormat) -> bool {
    format.remove_srgb_suffix() == wgpu::TextureFormat::Bgra8Unorm
}

#[cfg(feature = "desktop")]
fn log_adapter_info(adapter: &wgpu::Adapter) {
    let info = adapter.get_info();
    log::info!(log::channel!("render"), "Wgpu Adapter Info:");
    log::info!(log::channel!("render"), " - Name: {}", info.name);
    log::info!(log::channel!("render"), " - Backend: {:?}", info.backend);
    log::info!(log::channel!("render"), " - Device Type: {:?}", info.device_type);

    if !info.driver.is_empty() || !info.driver_info.is_empty() {
        log::info!(log::channel!("render"), " - Driver: {} {}", info.driver, info.driver_info);
    }
}

// ----------------------------------------------
// WgpuInitResources
// ----------------------------------------------

// Pre-created Wgpu core resources, used to construct
// WgpuRenderSystemBackend when GPU init is async (web).
pub struct WgpuInitResources {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface: wgpu::Surface<'static>,
    pub surface_config: wgpu::SurfaceConfiguration,
    pub surface_format: wgpu::TextureFormat,
}

// ----------------------------------------------
// WgpuRenderSystemBackend
// ----------------------------------------------

pub struct WgpuRenderSystemBackend {
    state: Box<WgpuSystemState>,
}

impl WgpuRenderSystemBackend {
    // ----------------------
    // Initialization:
    // ----------------------

    // Desktop: Create Wgpu resources synchronously from app_context window.
    #[cfg(feature = "desktop")]
    pub fn new(params: &super::RenderSystemInitParams) -> Self {
        debug_assert!(params.render_api == super::RenderApi::Wgpu);
        debug_assert!(params.viewport_size.is_valid());
        debug_assert!(params.framebuffer_size.is_valid());

        log::info!(log::channel!("render"), "--- Render Backend: Wgpu ---");

        use std::sync::Arc;
        let window: Arc<winit::window::Window> = params
            .app_context
            .expect("Wgpu backend requires an app_context!")
            .downcast_ref::<Arc<winit::window::Window>>()
            .expect("app_context must be Arc<winit::window::Window>!")
            .clone();

        // The window is its display's handle too, which GL needs on Wayland.
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..wgpu::InstanceDescriptor::new_with_display_handle(Box::new(window.clone()))
        });

        let surface = instance.create_surface(wgpu::SurfaceTarget::from(window)).expect("Failed to create Wgpu surface!");

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .expect("Failed to find a suitable GPU adapter!");

        log_adapter_info(&adapter);

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("heritage_builder_device"),
            required_features: wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER,
            ..Default::default()
        }))
        .expect("Failed to create Wgpu device!");

        // Configure surface — use a non-sRGB format to match OpenGL behaviour.
        // The game does all color work in sRGB space with no linear-space lighting,
        // so we want raw byte pass-through (no automatic gamma conversion).
        let surface_caps = surface.get_capabilities(&adapter);
        let surface_format = surface_caps.formats.iter().find(|f| !f.is_srgb()).copied().unwrap_or(surface_caps.formats[0]);

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: params.framebuffer_size.width as u32,
            height: params.framebuffer_size.height as u32,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: surface_caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &surface_config);

        let resources = WgpuInitResources { device, queue, surface, surface_config, surface_format };

        Self::from_resources(resources, params.viewport_size, params.framebuffer_size, params.clear_color)
    }

    // Desktop, headless (--headless): no window and no surface. Frames are drawn into a
    // framebuffer-sized texture that nothing shows, which captures read as they read the surface.
    #[cfg(feature = "desktop")]
    pub fn new_headless(params: &super::RenderSystemInitParams) -> Self {
        debug_assert!(params.render_api == super::RenderApi::Wgpu);
        debug_assert!(params.viewport_size.is_valid());
        debug_assert!(params.framebuffer_size.is_valid());

        log::info!(log::channel!("render"), "--- Render Backend: Wgpu (headless) ---");

        // WGPU_BACKEND and the other WGPU_* variables can pick the backend, e.g. a software one.
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor {
                backends: wgpu::Backends::all(),
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            }
            .with_env(),
        );

        let request_adapter = |force_fallback_adapter| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter,
                apply_limit_buckets: false,
            }))
        };

        // A machine without a GPU may still have a software adapter.
        let adapter = request_adapter(false)
            .or_else(|_| request_adapter(true))
            .unwrap_or_else(|err| panic!("Failed to find a GPU adapter for headless rendering: {err}"));

        log_adapter_info(&adapter);

        // A software adapter may lack ADDRESS_MODE_CLAMP_TO_BORDER (textures fall back to ClampToEdge).
        let required_features = adapter.features() & wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER;
        if required_features.is_empty() {
            log::warning!(
                log::channel!("render"),
                "ADDRESS_MODE_CLAMP_TO_BORDER not available, using ClampToEdge fallback."
            );
        }

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("heritage_builder_device"),
            required_features,
            ..Default::default()
        }))
        .expect("Failed to create Wgpu device!");

        // Non-sRGB, as the surface is, and RGBA, so captures need no swizzle.
        let screen_format = wgpu::TextureFormat::Rgba8Unorm;
        let screen = OffscreenScreen::new(&device, params.framebuffer_size, screen_format);

        Self::from_parts(
            device,
            queue,
            Presentation::Offscreen(screen),
            screen_format,
            params.viewport_size,
            params.framebuffer_size,
            params.clear_color,
        )
    }

    // Construct from pre-created Wgpu resources (used on Web/WASM after async GPU init).
    pub fn from_resources(
        wgpu_resources: WgpuInitResources,
        viewport_size: Size,
        framebuffer_size: Size,
        clear_color: Color,
    ) -> Self {
        let WgpuInitResources { device, queue, surface, surface_config, surface_format } = wgpu_resources;
        let presentation = Presentation::Surface { surface, config: surface_config };

        Self::from_parts(device, queue, presentation, surface_format, viewport_size, framebuffer_size, clear_color)
    }

    fn from_parts(
        device: wgpu::Device,
        queue: wgpu::Queue,
        presentation: Presentation,
        screen_format: wgpu::TextureFormat,
        viewport_size: Size,
        framebuffer_size: Size,
        clear_color: Color,
    ) -> Self {
        debug_assert!(viewport_size.is_valid());
        debug_assert!(framebuffer_size.is_valid());

        // Bind group layouts.
        let uniform_bind_group_layout = pipeline::create_uniform_bind_group_layout(&device);
        let texture_bind_group_layout = pipeline::create_texture_bind_group_layout(&device);
        let blit_texture_layout = pipeline::create_texture_bind_group_layout(&device);

        // Pipelines.
        let sprites_pipeline = pipeline::create_sprites_pipeline(
            &device,
            screen_format,
            &uniform_bind_group_layout,
            &texture_bind_group_layout,
        );
        let lines_pipeline = pipeline::create_lines_pipeline(&device, screen_format, &uniform_bind_group_layout);
        let points_pipeline = pipeline::create_points_pipeline(&device, screen_format, &uniform_bind_group_layout);
        let ui_pipeline =
            pipeline::create_ui_pipeline(&device, screen_format, &uniform_bind_group_layout, &texture_bind_group_layout);
        let blit_pipeline = pipeline::create_blit_pipeline(&device, screen_format, &blit_texture_layout);

        // Uniform buffer.
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shader_uniform_vars"),
            size: std::mem::size_of::<ShaderUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let uniform_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shader_uniform_vars_bind_group"),
            layout: &uniform_bind_group_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() }],
        });

        // Offscreen render target.
        let rt_size = viewport_size.max(framebuffer_size);
        let offscreen_render_target = RenderTarget::new(&device, rt_size, screen_format, &blit_texture_layout);

        // GPU buffers.
        let sprites_gpu = GpuVertexIndexBuffers::new(
            &device,
            "sprites",
            512 * std::mem::size_of::<SpriteVertex2D>(),
            512 * std::mem::size_of::<SpriteIndex2D>(),
        );
        let lines_gpu = GpuVertexIndexBuffers::new(
            &device,
            "lines",
            64 * std::mem::size_of::<LineVertex2D>(),
            64 * std::mem::size_of::<LineIndex2D>(),
        );
        let points_gpu = GpuVertexIndexBuffers::new(
            &device,
            "points",
            64 * std::mem::size_of::<PointVertex2D>(),
            64 * std::mem::size_of::<PointIndex2D>(),
        );
        let ui_gpu = GpuVertexIndexBuffers::new(
            &device,
            "ui",
            1024 * std::mem::size_of::<UiVertex>(),
            1024 * std::mem::size_of::<UiIndex>(),
        );

        log::info!(log::channel!("render"), "Wgpu initialized.");
        log::info!(log::channel!("render"), " - Screen format: {:?}", screen_format);
        log::info!(log::channel!("render"), " - Offscreen RT: {}", rt_size);
        log::info!(log::channel!("render"), " - Viewport: {}, Framebuffer: {}", viewport_size, framebuffer_size);

        // Colors are blended as stored, like OpenGL does. An sRGB surface would blend in linear space.
        if screen_format.is_srgb() {
            log::warning!(log::channel!("render"), "No non-sRGB surface format available: colors will blend differently.");
        }

        let s = Box::new(WgpuSystemState {
            device,
            queue,
            presentation,
            screen_format,

            sprites_pipeline,
            lines_pipeline,
            points_pipeline,
            ui_pipeline,
            blit_pipeline,

            texture_bind_group_layout,
            blit_texture_layout,

            uniform_buffer,
            uniform_bind_group,

            sprites_batch: DrawBatch::new(512, 512, 512),
            lines_batch: DrawBatch::new(64, 64, 0),
            points_batch: DrawBatch::new(64, 64, 0),

            sprites_gpu,
            lines_gpu,
            points_gpu,
            ui_gpu,

            offscreen_render_target,

            captures_in_flight: Vec::new(),

            frame_started: false,
            viewport: Rect::from_pos_and_size(Vec2::zero(), viewport_size.to_vec2()),
            framebuffer_size,
            clear_color,
            stats: RenderStats::default(),
        });

        Self { state: s }
    }

    #[inline]
    fn state(&self) -> &WgpuSystemState {
        &self.state
    }

    #[inline]
    fn state_mut(&mut self) -> &mut WgpuSystemState {
        &mut self.state
    }
}

impl RenderSystemBackend for WgpuRenderSystemBackend {
    // ----------------------
    // Begin/End frame:
    // ----------------------

    fn begin_frame(&mut self, viewport_size: Size, framebuffer_size: Size) {
        let s = self.state_mut();
        debug_assert!(!s.frame_started);

        s.set_viewport_size(viewport_size);
        s.set_framebuffer_size(framebuffer_size);

        s.frame_started = true;

        s.stats.triangles_drawn = 0;
        s.stats.lines_drawn = 0;
        s.stats.points_drawn = 0;
        s.stats.texture_changes = 0;
        s.stats.draw_calls = 0;
        s.stats.render_submit_time_ms = 0.0;
    }

    fn end_frame(
        &mut self,
        ui_draw_data: &UiDrawData,
        tex_cache: &mut super::texture::TextureCache,
        captures: &mut CaptureQueue,
    ) -> RenderStats {
        let render_submit_timer = PerfTimer::begin();

        // All batches are now filled — do GPU work.
        let s = self.state_mut();
        debug_assert!(s.frame_started);
        debug_assert!(s.viewport.is_valid());
        debug_assert!(s.framebuffer_size.is_valid());

        // Upload viewport uniform.
        let uniforms = ShaderUniforms { viewport_size: [s.viewport.width(), s.viewport.height()], _padding: [0.0; 2] };
        s.queue.write_buffer(&s.uniform_buffer, 0, bytemuck::bytes_of(&uniforms));

        // Upload batch data to GPU.
        s.sprites_gpu.upload(&s.device, &s.queue, s.sprites_batch.vertices(), s.sprites_batch.indices());
        s.lines_gpu.upload(&s.device, &s.queue, s.lines_batch.vertices(), s.lines_batch.indices());
        s.points_gpu.upload(&s.device, &s.queue, s.points_batch.vertices(), s.points_batch.indices());
        s.ui_gpu.upload(&s.device, &s.queue, ui_draw_data.vertices(), ui_draw_data.indices());

        // Acquire the screen: the surface's texture, or the offscreen screen. Without one (the window
        // hidden, or a timeout) the frame is skipped: nothing is drawn, and pending captures wait
        // for the next frame.
        let Some(frame_screen) = s.acquire_screen() else {
            s.sprites_batch.clear();
            s.lines_batch.clear();
            s.points_batch.clear();
            s.frame_started = false;
            s.stats.render_submit_time_ms = render_submit_timer.end();
            return s.stats;
        };
        let screen_view = frame_screen.view.clone();

        let mut encoder = s.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("frame_encoder") });

        // ---- Pass 1: Render world to offscreen RT ----
        {
            let cc = &s.clear_color;
            let clear_color = wgpu::Color { r: cc.r as f64, g: cc.g as f64, b: cc.b as f64, a: cc.a as f64 };

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("offscreen_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: s.offscreen_render_target.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear_color), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });

            // Draw sprites.
            if !s.sprites_batch.is_empty() {
                pass.set_pipeline(&s.sprites_pipeline);
                pass.set_bind_group(0, Some(&s.uniform_bind_group), &[]);
                s.sprites_gpu.bind_to_render_pass(&mut pass, vertex::size_to_index_format::<SpriteIndex2D>());

                let mut last_texture = super::texture::TextureHandle::invalid();
                for entry in s.sprites_batch.entries() {
                    if entry.texture != last_texture {
                        last_texture = entry.texture;
                        let bg = tex_cache.texture_for_handle(entry.texture).as_wgpu().bind_group();
                        pass.set_bind_group(1, Some(bg), &[]);
                        s.stats.texture_changes += 1;
                    }
                    pass.draw_indexed(entry.first_index..entry.first_index + entry.index_count, 0, 0..1);
                    s.stats.draw_calls += 1;
                }
            }

            // Draw lines.
            if !s.lines_batch.is_empty() {
                pass.set_pipeline(&s.lines_pipeline);
                pass.set_bind_group(0, Some(&s.uniform_bind_group), &[]);
                s.lines_gpu.bind_to_render_pass(&mut pass, vertex::size_to_index_format::<LineIndex2D>());
                pass.draw_indexed(0..s.lines_batch.indices().len() as u32, 0, 0..1);
                s.stats.draw_calls += 1;
            }

            // Draw points (expanded to quads on CPU).
            if !s.points_batch.is_empty() {
                pass.set_pipeline(&s.points_pipeline);
                pass.set_bind_group(0, Some(&s.uniform_bind_group), &[]);
                s.points_gpu.bind_to_render_pass(&mut pass, vertex::size_to_index_format::<PointIndex2D>());
                pass.draw_indexed(0..s.points_batch.indices().len() as u32, 0, 0..1);
                s.stats.draw_calls += 1;
            }
        }

        // ---- Pass 2: Blit offscreen RT to the screen ----
        s.stats.draw_calls += s.encode_blit_pass(&mut encoder, &screen_view);

        // ---- Pass 3: UI on top of the screen ----
        s.stats.draw_calls += s.encode_ui_pass(&mut encoder, &screen_view, tex_cache, ui_draw_data);
        s.stats.triangles_drawn += ui_draw_data.triangle_count();

        // ---- Frame captures: draw passes 2 and 3 again into capture textures ----
        let pending_captures = captures.take_pending();
        let mut readbacks: ArrayVec<CaptureReadback, 2> = ArrayVec::new();

        if !pending_captures.is_empty() {
            if capture_format_is_supported(s.screen_format) {
                if !pending_captures.scene.is_empty() {
                    readbacks.push(s.encode_capture(&mut encoder, tex_cache, None, pending_captures.scene));
                }
                if !pending_captures.with_ui.is_empty() {
                    readbacks.push(s.encode_capture(&mut encoder, tex_cache, Some(ui_draw_data), pending_captures.with_ui));
                }
            } else {
                let error = format!("Frame capture doesn't support the screen format {:?}.", s.screen_format);
                captures.finish(&pending_captures.scene, Err(error.clone()));
                captures.finish(&pending_captures.with_ui, Err(error));
            }
        }

        // Submit and present.
        let submission = s.queue.submit(std::iter::once(encoder.finish()));
        s.present(frame_screen, submission);

        // Buffers can be mapped only once the copies into them are submitted.
        for readback in readbacks {
            readback.start_map();
            s.captures_in_flight.push(readback);
        }

        // Desktop waits for the copies so captures finish this frame. Web can't block,
        // so its captures finish in a later frame, once the browser has mapped the buffers.
        #[cfg(feature = "desktop")]
        if !s.captures_in_flight.is_empty()
            && let Err(err) = s.device.poll(wgpu::PollType::wait_indefinitely())
        {
            log::error!(log::channel!("render"), "Wgpu device poll failed: {err}");
        }

        s.finish_mapped_captures(captures);

        // Clear batches for next frame.
        s.sprites_batch.clear();
        s.lines_batch.clear();
        s.points_batch.clear();

        s.frame_started = false;

        s.stats.render_submit_time_ms = render_submit_timer.end();
        s.stats.peak_triangles_drawn = s.stats.triangles_drawn.max(s.stats.peak_triangles_drawn);
        s.stats.peak_lines_drawn = s.stats.lines_drawn.max(s.stats.peak_lines_drawn);
        s.stats.peak_points_drawn = s.stats.points_drawn.max(s.stats.peak_points_drawn);
        s.stats.peak_texture_changes = s.stats.texture_changes.max(s.stats.peak_texture_changes);
        s.stats.peak_draw_calls = s.stats.draw_calls.max(s.stats.peak_draw_calls);

        s.stats
    }

    // ----------------------
    // Viewport/Framebuffer:
    // ----------------------

    #[inline]
    fn viewport(&self) -> Rect {
        self.state().viewport
    }

    #[inline]
    fn set_viewport_size(&mut self, new_size: Size) {
        self.state_mut().set_viewport_size(new_size);
    }

    #[inline]
    fn set_framebuffer_size(&mut self, new_size: Size) {
        self.state_mut().set_framebuffer_size(new_size);
    }

    // ----------------------
    // Draw commands:
    // ----------------------

    fn draw_colored_indexed_triangles(&mut self, vertices: &[Vec2], indices: &[super::DrawIndex], color: Color) {
        let s = self.state_mut();
        debug_assert!(s.frame_started);
        debug_assert!(!vertices.is_empty() && !indices.is_empty());
        debug_assert!(indices.len().is_multiple_of(3));

        let mut sprite_verts: ArrayVec<SpriteVertex2D, 64> = ArrayVec::new();
        for v in vertices {
            sprite_verts.push(SpriteVertex2D::new(*v, Vec2::default(), color));
        }

        s.sprites_batch.add_entry(&sprite_verts, indices, super::texture::TextureHandle::white());
        s.stats.triangles_drawn += (indices.len() / 3) as u32;
    }

    fn draw_textured_colored_rect(
        &mut self,
        rect: Rect,
        tex_coords: &RectTexCoords,
        texture: super::texture::TextureHandle,
        color: Color,
    ) {
        let s = self.state_mut();
        debug_assert!(s.frame_started);

        if super::is_rect_fully_offscreen(&s.viewport, &rect) {
            return;
        }

        let vertices = [
            SpriteVertex2D::new(rect.bottom_left(), tex_coords.bottom_left(), color),
            SpriteVertex2D::new(rect.top_left(), tex_coords.top_left(), color),
            SpriteVertex2D::new(rect.top_right(), tex_coords.top_right(), color),
            SpriteVertex2D::new(rect.bottom_right(), tex_coords.bottom_right(), color),
        ];

        const INDICES: [SpriteIndex2D; 6] = [0, 1, 2, 2, 3, 0];

        s.sprites_batch.add_entry(&vertices, &INDICES, texture);
        s.stats.triangles_drawn += 2;
    }

    // ----------------------
    // Debug drawing:
    // ----------------------

    fn draw_line(&mut self, from_pos: Vec2, to_pos: Vec2, from_color: Color, to_color: Color) {
        let s = self.state_mut();
        debug_assert!(s.frame_started);

        if super::is_line_fully_offscreen(&s.viewport, &from_pos, &to_pos) {
            return;
        }

        let vertices = [LineVertex2D::new(from_pos, from_color), LineVertex2D::new(to_pos, to_color)];
        const INDICES: [LineIndex2D; 2] = [0, 1];

        s.lines_batch.add_fast(&vertices, &INDICES);
        s.stats.lines_drawn += 1;
    }

    fn draw_point(&mut self, pt: Vec2, color: Color, size: f32) {
        let s = self.state_mut();
        debug_assert!(s.frame_started);

        if super::is_point_fully_offscreen(&s.viewport, &pt) {
            return;
        }

        // wgpu doesn't support variable-size points, so expand to a quad.
        let half = size / 2.0;
        let vertices = [
            PointVertex2D::new(Vec2::new(pt.x - half, pt.y - half), color),
            PointVertex2D::new(Vec2::new(pt.x + half, pt.y - half), color),
            PointVertex2D::new(Vec2::new(pt.x + half, pt.y + half), color),
            PointVertex2D::new(Vec2::new(pt.x - half, pt.y + half), color),
        ];
        const INDICES: [PointIndex2D; 6] = [0, 1, 2, 2, 3, 0];

        s.points_batch.add_fast(&vertices, &INDICES);
        s.stats.points_drawn += 1;
    }

    // ----------------------
    // Texture Allocation:
    // ----------------------

    fn new_texture_from_pixels(
        &mut self,
        name: &str,
        size: Size,
        pixels: &[u8],
        settings: super::texture::TextureSettings,
        allow_settings_change: bool,
    ) -> super::texture::TextureBackendImpl {
        let s = self.state();
        let texture = WgpuTexture::new(&TextureCreationParams {
            name,
            size,
            pixels,
            settings,
            allow_settings_change,
            device: &s.device,
            queue: &s.queue,
            texture_bind_group_layout: &s.texture_bind_group_layout,
        });
        super::texture::TextureBackendImpl::Wgpu(texture)
    }

    fn update_texture_pixels(
        &mut self,
        texture: &mut super::texture::TextureBackendImpl,
        offset_x: u32,
        offset_y: u32,
        size: Size,
        mip_level: u32,
        pixels: &[u8],
    ) {
        let s = self.state();
        texture.as_wgpu().write_pixels(&s.queue, offset_x, offset_y, size, mip_level, pixels);
    }

    fn update_texture_settings(
        &mut self,
        texture: &mut super::texture::TextureBackendImpl,
        settings: super::texture::TextureSettings,
    ) {
        let s = self.state();
        texture.as_wgpu_mut().rebuild_sampler_and_bind_group(&s.device, &s.texture_bind_group_layout, settings);
    }

    fn release_texture(&mut self, texture: &mut super::texture::TextureBackendImpl) {
        texture.as_wgpu_mut().release();
    }
}
