# Headless run mode (`--headless`)

**Status (2026-12-01): done, on the `headless` branch (a child of `claude`).** `--headless` runs the desktop game without a window, sound or real input, for test automation. Every frame is still drawn, into an offscreen screen, so screenshots, `assert.image` and save thumbnails work as in a window. Batches of scenarios no longer open a window each, and they run faster, since no frame waits for the display. AGENTS.md's "Headless runs" section is the user guide. This file records the design, the decisions and what was verified.

## Goals

1. A boot-time run mode, set by a command-line option, in which no window opens and nothing shows in the Dock or takes the focus.
2. No sound: no audio device is opened.
3. The renderers still draw every frame offscreen, so every capture works: `--screenshot-after-frames`, the `screenshot` command, `assert.image`, save thumbnails.
4. The same game state as a window of the same size: the window size is game state, and checksums must match.
5. `hb-ctl launch` and MCP's `game_launch` start the game headless by default.

## Decisions

Taken with the user on 2026-12-01:

- **Q1, how it's chosen:** a command-line option only, `--headless`. There's no config entry: the Settings dialog saves the whole `GameConfigs` as the user configs, and a recording carries them, so a stored switch could make later launches, or a replay, invisible.
- **Q2, hb-ctl and MCP:** headless by default. `hb-ctl launch --window`, or `game_launch` with `window: true`, opens a window.
- **Q3, content scale:** there's no display to take it from, so it's a replay's recorded scale, else the configs' `content_scale` when it's `Custom`, else 1. There's no option of its own. Screenshots are in window points by default, the same on every machine.
- **Q4, CI:** unchanged. CI's scenarios still run in a window under Xvfb, and headless is for local runs on MacOS for now.

Defaults the plan settled:

- **Q5, a run nothing drives:** with no window to close, it would run unseen until killed. `--headless` therefore needs something that drives the run and ends it, else it exits with status 2 before anything starts. Those are `--script`, `--replay`, `--screenshot-after-frames`, `--smoke-test-saves` or `--automation`.
- **Q6, pacing:** a run driven by automation alone is paced at 60 frames a second, so game time under `--fixed-dt` doesn't race ahead between an agent's commands and an idle game doesn't spin a core. Self-driving runs aren't paced.
- **Q7, recordings:** `--headless` isn't recorded, so a recording replays in a window or headless alike. A headless replay of a recording without an end line ends with status 1 after its last frame (there's no one to give the input to), unless `--automation` is given.
- **Q8, not a hidden window:** a hidden window's default framebuffer is undefined, and Wgpu skips frames while its surface is occluded, which would stall captures. The renderers keep a screen of their own instead.

## Design

**App backend.**
- `ApplicationApi::Headless` (desktop only, `#[serde(skip)]` so configs can't pick it) and `HeadlessApplicationBackend` live in [app/headless/mod.rs](../../crates/engine/src/app/headless/mod.rs). The window size is fixed at startup, and the framebuffer is the window size times the content scale.
- `poll_events` returns nothing, except a Quit for Ctrl+C (SIGINT) or SIGTERM: a `sigaction` handler with `SA_RESETHAND` sets an atomic flag, so a second signal kills at once. `present` does nothing.
- `HeadlessInputSystemBackend` reports the cursor parked off the screen (`VirtualInput::PARKED_CURSOR_POS`) and nothing pressed. Input capture isn't forced, since scripts, hb-ctl and replays set it as they want.
- `Application::is_headless`.

**OpenGL context** ([app/headless/gl.rs](../../crates/engine/src/app/headless/gl.rs)). This is MacOS only: glutin's CGL API, which needs no window, no winit event loop and no NSApplication, so the process never registers as an app.
- `cgl::display::Display::new(RawDisplayHandle::AppKit)`, then a 3.3 core context (CGL gives 4.1 core), made current with `make_current_surfaceless`. glutin's cross-platform wrapper has no surfaceless call, so the CGL types are used directly.
- GL functions load through `app::gl_loader::load_gl_functions`, shared with the windowed Winit path. It keeps MacOS's stderr redirect.

**OpenGL renderer** ([render/opengl/](../../crates/engine/src/render/opengl/mod.rs)).
- `ScreenTarget` is `Default` (framebuffer 0) or `Offscreen` (an FBO with an RGBA8 renderbuffer, the framebuffer's size).
- The three places that assumed framebuffer 0 now take it: `RenderTarget::blit_to_screen`, `draw_ui` (through the binding the blit leaves) and `read_screen_pixels`.
- Headless frames end with a fence (`last_frame_fence`) and wait on the previous one.

**Wgpu renderer** ([render/wgpu/mod.rs](../../crates/engine/src/render/wgpu/mod.rs)).
- `Presentation` is `Surface { surface, config }` or `Offscreen` (an `Rgba8Unorm` texture), and `acquire_screen` gives the frame's view. `from_resources` (the web's) and `new_headless` share `from_parts`.
- `new_headless` asks for an adapter with no surface, falling back to a software one, and asks for `ADDRESS_MODE_CLAMP_TO_BORDER` only if the adapter has it. `WGPU_*` environment variables apply.
- Captures keep `encode_capture`. Each offscreen frame waits on the previous submission.

**Engine and runner.**
- [cli.rs](../../crates/engine/src/cli.rs): `--headless`, `CommandLine::headless_run` / `cli::headless_run` (`HeadlessRun::SelfDriving` or `Automation`), and `cli::replay_content_scale`.
- `RunLoop::cli_run_modes`: the game's are `launch::GAME_CLI_RUN_MODES`.
- [runner/desktop.rs](../../crates/engine/src/runner/desktop.rs) picks the headless app backend and the content scale, ignores `--app-api` and refuses OpenGL outside MacOS. It also paces automation-only runs.
- `SoundSystem::silent` keeps the asset registry, so the UI's sound roles keep their WAV lengths.

**Tools.** hb-ctl passes `--headless` unless `--window` is given; MCP's `game_launch` does the same unless `window` is true.

## Verification (2026-12-01, MacOS, Apple M3)

- `--headless` alone exits with status 2 and names the options that drive a run.
- A headless `--automation` game: `lsappinfo` lists no Heritage Builder and System Events has no foreground process for it, so no Dock icon and no window. `version` reports `app_api: Headless`. `screenshot` writes a 1440 × 800 PNG, and `quit` ends it with status 0, its `logs/automation-<pid>.json` removed.
- Pacing: an automation-only game advanced 124 frames in about 2 seconds (60 a second), at 12% of a core.
- Ctrl+C on `--headless --automation=0 --record FILE`: the log says it's quitting, the recording gets its end line, the process exits 0 and the automation file is removed.
- Screenshots of preset 2 at 1280 × 720 headless, with OpenGL and Wgpu: the whole frame (map, HUD, minimap, palette) at 1280 × 720. The same run in a window still works, with Glfw, Winit + OpenGL and Winit + Wgpu (2560 × 1440 on Retina).
- Every scenario but `ui_snapshot` (golden images) and `ui_menus` (it refuses to run beside the player's `saves/autosave.json`) passes headless in a release build: 34 of 34 with OpenGL in 94 s, and 34 of 34 with Wgpu in 68 s.
- Speed: `trade.jsonl` takes 7.9 s headless against 76 s in a window, where every frame waits for vsync; `ui_build.jsonl` takes 0.9 s against 1.9 s. `--smoke-test-saves` passes headless too, in the same 2 minutes, since it ticks each save for 10 real seconds.
- Determinism: `determinism.jsonl` at `--seed 7 --window-size 1280x720` prints the same results and writes the same `saves/determinism.json`, byte for byte, in a window (Glfw, at 2×) and headless with OpenGL and with Wgpu (at 1×).
- Replays: `ui_build.jsonl` recorded headless and recorded in a window each replay in both modes with the same checksum. A window replaying the headless recording warns of the other scale, as it should; headless replaying the windowed one takes its 2× and doesn't.
- Images: a script's screenshots recorded in a window at 2×, against the same recording replayed headless (so also at 2×), with the UI and without:
  - the scene alone is identical, pixel for pixel, with OpenGL and Wgpu;
  - with the UI, Wgpu's is identical, and OpenGL's differs in 25 of 3.7 million pixels by 1 in one channel (blending into the RGBA8 renderbuffer rounds differently from the window's framebuffer).
  So goldens made in a window match headless runs at the same scale, within `assert.image`'s tolerance.
- `cargo test -p engine --lib` (with `cli::tests::test_headless_run` and `test_headless_is_not_recorded`), clippy on desktop and web, and `cargo +nightly fmt --all`.

## Follow-ups

- **OpenGL headless on Linux** without an X server: an EGL device display (`glutin::api::egl::device::Device::query_devices`, `egl::display::Display::with_device`, a config with `ConfigSurfaceTypes::empty()`, `make_current_surfaceless`), with Mesa's software device (llvmpipe) on CI runners. CI could then drop Xvfb.
- **CI:** run the scenarios headless, keeping one windowed run, once Linux has headless OpenGL (or with `--render-api Wgpu` and lavapipe).
- **Skip drawing:** most of a headless run's time is rendering. A mode that draws only the frames a capture asks for would be faster still.
- **Orphaned games:** a headless game started by hand with `--automation` and forgotten runs until `hb-ctl quit` or Ctrl+C. An idle timeout, or `hb-ctl list`, would help.
