// An OpenGL context without a window for headless runs, made current with no surface: the
// renderer draws into framebuffers of its own (render/opengl, ScreenTarget), never the default one.
//
// MacOS only for now, through CGL, which needs no window, no event loop and no NSApplication, so
// nothing shows in the Dock. Linux could do the same with an EGL device display
// (glutin::api::egl::device::Device::query_devices, Display::with_device), which needs no X server.

#[cfg(target_os = "macos")]
pub use cgl_context::HeadlessGlContext;

#[cfg(target_os = "macos")]
mod cgl_context {
    use glutin::{
        api::cgl::{context::PossiblyCurrentContext, display::Display},
        config::{Api, ConfigTemplateBuilder, GlConfig},
        context::{ContextApi, ContextAttributesBuilder, GlProfile, Version},
        display::GlDisplay,
    };
    use winit::raw_window_handle::{AppKitDisplayHandle, RawDisplayHandle};

    use crate::log;

    pub struct HeadlessGlContext {
        // Kept current for the run. Dropped after the renderer's resources (Engine::app drops last).
        _context: PossiblyCurrentContext,
    }

    impl HeadlessGlContext {
        // Creates a GL 3.3+ core context, makes it current on this (the main) thread without a
        // surface and loads the GL functions.
        pub fn new() -> Result<Self, String> {
            // SAFETY: CGL's display is a marker; the AppKit handle carries no pointer.
            let display = unsafe { Display::new(RawDisplayHandle::AppKit(AppKitDisplayHandle::new())) }
                .map_err(|err| format!("Failed to open the CGL display: {err}"))?;

            let template = ConfigTemplateBuilder::new().with_alpha_size(8).with_api(Api::OPENGL).build();

            // SAFETY: the template is a plain value; no window is involved.
            let config = unsafe { display.find_configs(template) }
                .map_err(|err| format!("Failed to find a GL config: {err}"))?
                .next()
                .ok_or("No GL config found.")?;

            log::info!(
                log::channel!("app"),
                "Headless GL config: {} color bits, {} alpha bits, hardware accelerated: {}.",
                config.color_buffer_type().map_or(0, |color| match color {
                    glutin::config::ColorBufferType::Rgb { r_size, g_size, b_size } => r_size + g_size + b_size,
                    glutin::config::ColorBufferType::Luminance(size) => size,
                }),
                config.alpha_size(),
                config.hardware_accelerated()
            );

            let context_attributes = ContextAttributesBuilder::new()
                .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
                .with_profile(GlProfile::Core)
                .build(None);

            // SAFETY: the config comes from this display, and no window handle is given.
            let context = unsafe { display.create_context(&config, &context_attributes) }
                .map_err(|err| format!("Failed to create a GL context: {err}"))?;

            let context = context
                .make_current_surfaceless()
                .map_err(|err| format!("Failed to make the GL context current without a surface: {err}"))?;

            crate::app::gl_loader::load_gl_functions(|symbol| display.get_proc_address(symbol));

            log::info!(log::channel!("app"), "Headless OpenGL context created (CGL, no surface).");

            Ok(Self { _context: context })
        }
    }
}

// Elsewhere there's no headless GL context yet: headless runs render with Wgpu.
#[cfg(not(target_os = "macos"))]
pub struct HeadlessGlContext;

#[cfg(not(target_os = "macos"))]
impl HeadlessGlContext {
    pub fn new() -> Result<Self, String> {
        Err("--headless renders with OpenGL on MacOS only: add --render-api Wgpu.".into())
    }
}
