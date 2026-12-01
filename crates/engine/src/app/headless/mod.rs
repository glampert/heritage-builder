// The app backend of a run without a window (--headless): no window, no real input, nothing to
// present. Its window size and content scale are fixed at startup, as the runner gives them.
// Frames are still drawn, into an offscreen screen that the renderer keeps (see render/), so
// captures and screenshots work as in a window.

use common::{Size, Vec2};

use super::{
    ApplicationApi,
    ApplicationBackend,
    ApplicationContentScale,
    ApplicationEvent,
    ApplicationEventList,
    ApplicationInitParams,
    input::{InputAction, InputKey, InputSystem, InputSystemBackend, InputSystemBackendImpl, MouseButton, VirtualInput},
};
use crate::{log, render::RenderApi};

mod gl;

// ----------------------------------------------
// HeadlessApplicationBackend
// ----------------------------------------------

pub struct HeadlessApplicationBackend {
    should_quit: bool,
    window_size: Size,
    framebuffer_size: Size,
    content_scale: f32,

    // OpenGL's context, current without a surface. None for Wgpu, which needs nothing from us.
    _gl_context: Option<gl::HeadlessGlContext>,
}

impl HeadlessApplicationBackend {
    pub fn new(params: &ApplicationInitParams) -> Self {
        assert!(params.app_api == ApplicationApi::Headless);
        debug_assert!(params.window_size.is_valid());

        log::info!(log::channel!("app"), "--- App Backend: Headless ---");

        let content_scale = match params.content_scale {
            ApplicationContentScale::Custom(scale) if scale > 0.0 && scale.is_finite() => scale,
            _ => 1.0,
        };

        let framebuffer_size = Size::new(
            ((params.window_size.width as f32 * content_scale).round() as i32).max(1),
            ((params.window_size.height as f32 * content_scale).round() as i32).max(1),
        );

        let gl_context = match params.render_api {
            RenderApi::OpenGl => Some(gl::HeadlessGlContext::new().unwrap_or_else(|err| panic!("{err}"))),
            RenderApi::Wgpu => None,
        };

        quit_signal::install();

        Self {
            should_quit: false,
            window_size: params.window_size,
            framebuffer_size,
            content_scale,
            _gl_context: gl_context,
        }
    }
}

impl ApplicationBackend for HeadlessApplicationBackend {
    fn new_input_system(&mut self) -> InputSystem {
        InputSystem::new(InputSystemBackendImpl::Headless(HeadlessInputSystemBackend))
    }

    fn app_context(&self) -> Option<&dyn std::any::Any> {
        None
    }

    fn should_quit(&self) -> bool {
        self.should_quit
    }

    fn request_quit(&mut self) {
        self.should_quit = true;
    }

    // Nothing comes from a window. Ctrl+C (SIGINT) or SIGTERM quits as closing a window does.
    fn poll_events(&mut self) -> ApplicationEventList {
        let mut events = ApplicationEventList::new();

        if quit_signal::take() {
            log::info!(log::channel!("app"), "Quit signal received: quitting. Send it again to stop at once.");
            self.request_quit();
            events.push(ApplicationEvent::Quit);
        }

        events
    }

    fn present(&mut self) {}

    fn window_size(&self) -> Size {
        self.window_size
    }

    fn framebuffer_size(&self) -> Size {
        self.framebuffer_size
    }

    fn content_scale(&self) -> Vec2 {
        Vec2::new(self.content_scale, self.content_scale)
    }

    fn pause_cursor_confinement(&mut self, _paused: bool) {}
}

// ----------------------------------------------
// HeadlessInputSystemBackend
// ----------------------------------------------

// No real mouse or keyboard: the cursor is parked off the screen, so it hovers nothing and
// doesn't scroll the map, and nothing is pressed. Automation's simulated input works as usual.
pub struct HeadlessInputSystemBackend;

impl InputSystemBackend for HeadlessInputSystemBackend {
    #[inline]
    fn cursor_pos(&self) -> Vec2 {
        VirtualInput::PARKED_CURSOR_POS
    }

    #[inline]
    fn mouse_button_state(&self, _button: MouseButton) -> InputAction {
        InputAction::Release
    }

    #[inline]
    fn key_state(&self, _key: InputKey) -> InputAction {
        InputAction::Release
    }
}

// ----------------------------------------------
// quit_signal
// ----------------------------------------------

// Without a window to close, Ctrl+C (SIGINT) and SIGTERM ask the game to quit, so a run ends as
// a closed window ends it: a recording gets its end line, the automation server its cleanup.
// Each handler resets itself as it runs, so the same signal again ends the process at once.
#[cfg(unix)]
mod quit_signal {
    use std::sync::atomic::{AtomicBool, Ordering};

    static RECEIVED: AtomicBool = AtomicBool::new(false);

    extern "C" fn on_signal(_signal: libc::c_int) {
        RECEIVED.store(true, Ordering::Relaxed);
    }

    pub fn install() {
        // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESETHAND;
            libc::sigemptyset(&mut action.sa_mask);

            for signal in [libc::SIGINT, libc::SIGTERM] {
                libc::sigaction(signal, &action, std::ptr::null_mut());
            }
        }
    }

    // Whether a quit signal came since the last call.
    pub fn take() -> bool {
        RECEIVED.swap(false, Ordering::Relaxed)
    }
}

#[cfg(not(unix))]
mod quit_signal {
    pub fn install() {}

    pub fn take() -> bool {
        false
    }
}
