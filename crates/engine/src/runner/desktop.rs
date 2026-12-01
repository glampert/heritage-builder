use std::time::{Duration, Instant};

use common::time::PerfTimer;

use super::*;
use crate::{
    app::{Application, ApplicationApi, ApplicationContentScale, ApplicationInitParams},
    cli::{self, HeadlessRun},
    engine::Engine,
    file_sys::paths,
    log,
    platform,
    render::{RenderApi, RenderSystem, RenderSystemInitParams},
};

// A run without a window that only automation clients drive draws as often as a 60 Hz window would.
const HEADLESS_AUTOMATION_FRAME_TIME: Duration = Duration::from_nanos(1_000_000_000 / 60);

// ----------------------------------------------
// DesktopRunner
// ----------------------------------------------

pub struct DesktopRunner;

impl Runner for DesktopRunner {
    fn new() -> Self {
        Self
    }

    fn run<GameLoop: RunLoop + 'static>(&self) {
        let (engine, configs, headless_run) = Self::start::<GameLoop>();
        let game = GameLoop::start(engine, configs);

        // Presenting a frame paces a window (vsync). Without one, frames run as fast as they're
        // drawn, except while only automation clients drive the run.
        let frame_time = (headless_run == Some(HeadlessRun::Automation)).then_some(HEADLESS_AUTOMATION_FRAME_TIME);
        let mut next_frame = Instant::now();

        while game.is_running() {
            game.update();

            if let Some(frame_time) = frame_time {
                next_frame += frame_time;
                let now = Instant::now();
                if next_frame > now {
                    std::thread::sleep(next_frame - now);
                } else {
                    next_frame = now; // Running late: don't rush to catch up.
                }
            }
        }

        game.finish_run();
        Engine::get_mut().finish_run();
        let exit_code = Engine::get().exit_code();

        GameLoop::shutdown();
        Engine::shutdown();

        if exit_code != 0 {
            std::process::exit(exit_code);
        }
    }
}

impl DesktopRunner {
    fn start<GameLoop: RunLoop + 'static>() -> (&'static mut Engine, &'static GameLoop::Configs, Option<HeadlessRun>) {
        let start_engine_timer = PerfTimer::begin();

        // Early initialization:
        GameLoop::on_early_init();
        platform::initialize();

        // After platform::initialize(), which decides where log output goes.
        cli::initialize(GameLoop::cli_options(), GameLoop::cli_options_not_recorded());

        // Before anything opens: a run without a window needs something to drive it.
        let headless_run = cli::headless_run(GameLoop::cli_run_modes());

        paths::set_working_directory(paths::base_path());

        log::info!(log::channel!("engine"), "--- Engine Initialization ---");

        let configs = GameLoop::Configs::load();
        let engine_configs = configs.engine();
        log::info!(log::channel!("engine"), "Configs Loaded.");

        log::set_level(engine_configs.log_level);

        // Wgpu only runs on Winit, so --render-api Wgpu alone picks Winit too.
        let render_api_option = cli::render_api();
        let mut app_api = match (cli::app_api(), render_api_option) {
            (Some(app_api), _) => app_api,
            (None, Some(RenderApi::Wgpu)) => ApplicationApi::Winit,
            (None, _) => engine_configs.app_api,
        };
        let mut render_api = render_api_option.unwrap_or(engine_configs.render_api);
        let mut content_scale = engine_configs.content_scale;

        if headless_run.is_some() {
            if let Some(app_api) = cli::app_api() {
                log::info!(log::channel!("engine"), "--headless: ignoring --app-api {app_api}.");
            }
            app_api = ApplicationApi::Headless;

            // Only CGL makes a GL context without a window so far (see app/headless/gl.rs).
            #[cfg(not(target_os = "macos"))]
            if render_api == RenderApi::OpenGl {
                cli::fail("--headless renders with OpenGL on MacOS only: add --render-api Wgpu.");
            }

            // No display to take the scale from: a replay's recorded scale, else the configs', else 1.
            let scale = cli::replay_content_scale().unwrap_or(match engine_configs.content_scale {
                ApplicationContentScale::Custom(scale) => scale,
                ApplicationContentScale::System => 1.0,
            });
            content_scale = ApplicationContentScale::Custom(scale);

            log::info!(log::channel!("engine"), "Running headless: no window and no sound, rendering with {render_api}.");
        } else if app_api == ApplicationApi::Glfw && render_api != RenderApi::OpenGl {
            log::warning!(log::channel!("engine"), "Glfw is only compatible OpenGl. Setting render backend to OpenGl.");
            render_api = RenderApi::OpenGl;
        }

        // Initialize Application:
        let app = Application::new(ApplicationInitParams {
            app_api,
            render_api,
            window_title: &engine_configs.window_title,
            window_size: cli::window_size().unwrap_or(engine_configs.window_size),
            window_mode: engine_configs.window_mode,
            content_scale,
            resizable_window: engine_configs.resizable_window,
            confine_cursor: engine_configs.confine_cursor_to_window,
        });
        log::info!(log::channel!("engine"), "Application initialized.");

        // Initialize Render System:
        let render_system = RenderSystem::new(RenderSystemInitParams {
            render_api,
            clear_color: engine_configs.window_background_color,
            texture_settings: engine_configs.texture_settings,
            viewport_size: app.window_size(),
            framebuffer_size: app.framebuffer_size(),
            app_context: app.app_context(),
            headless: app.is_headless(),
            ..Default::default()
        });
        log::info!(log::channel!("engine"), "RenderSystem initialized.");

        let engine = Engine::start(engine_configs, app, render_system);

        let start_engine_time_ms = start_engine_timer.end();
        log::info!(log::channel!("engine"), "Engine running. Startup took: {:.1}ms", start_engine_time_ms);

        (engine, configs, headless_run)
    }
}
