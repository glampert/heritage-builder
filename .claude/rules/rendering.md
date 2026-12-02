---
paths:
  - "crates/engine/src/render/**"
---

# Renderer notes

Last verified against the code on 2026-10-18.

## Backends

- Frontend: `crates/engine/src/render/mod.rs` (`RenderSystem`), dispatching via `#[enum_dispatch]` to `RenderSystemBackendImpl`.
- `render/wgpu/` builds on every target; `render/opengl/` is `#[cfg(feature = "desktop")]` only.
- `RenderApi` defaults to `Wgpu`. On desktop it comes from `engine.render_api` in `assets/configs/game/configs.json`, which ships as `OpenGl`. The GLFW app backend (`engine.app_api = "Glfw"`) forces OpenGL with a warning (`engine/src/runner/desktop.rs`). Web always uses Wgpu, built from GPU resources that `WebRunner` creates asynchronously.

## Frame structure

- Draw calls are batched per primitive in `DrawBatch`es: sprites (triangles), lines, points. Both backends have sprite, line and point pipelines.
- The scene renders into an offscreen `RenderTarget` and is then blitted to the screen (OpenGL `RenderTarget::blit_filter`; Wgpu `blit_pipeline` + `blit.wgsl`).
- The UI draws last, over the blitted scene. It arrives whole in `RenderSystem::end_frame(&UiDrawData)` (`render/ui_draw.rs`): one vertex buffer of `UiVertex` (laid out like egui's), `u32` indices, and commands, each with an index range, a base vertex, a `TextureHandle` and a scissor rect in framebuffer pixels (top-left origin, already clamped and never empty). Both backends upload it once a frame and issue one base-vertex draw per command (`glDrawElementsBaseVertex`; Wgpu's `base_vertex`, in a dedicated UI pass). `UiSystem::end_frame` builds it (`ui/renderer.rs`); the render module doesn't depend on `ui`.
- The UI blends with premultiplied alpha (`ONE, ONE_MINUS_SRC_ALPHA`): vertex colors are premultiplied, textures keep straight alpha like every other texture, and the UI shaders premultiply each texel. The scene's sprites, lines and points keep straight-alpha blending. Both surfaces are non-sRGB; Wgpu logs a warning if it has to use an sRGB one.

## Headless (`--headless`)

- A run without a window has no screen to blit to, so each backend keeps one of its own, framebuffer-sized, in place of the window's, and the frame structure above stays the same: the scene's blit, the UI pass and captures all go to it. See AGENTS.md, "Headless runs".
- OpenGL: `ScreenTarget` (`render/opengl/target.rs`) is the window's default framebuffer (`Default`, 0) or an FBO with an RGBA8 renderbuffer (`Offscreen`), resized with the framebuffer (the UI's scissor rects count rows from its height). `RenderTarget::blit_to_screen` binds it for drawing, `draw_ui` draws into what that leaves bound, and `read_screen_pixels` reads from it. The context (CGL, MacOS only: `app/headless/gl.rs`) is current without a surface, so framebuffer 0 has no storage: anything drawn to or read from it fails with `GL_INVALID_FRAMEBUFFER_OPERATION`, which `panic_if_gl_error` reports. Binding 0 (as `RenderContext::end_frame` does) is harmless.
- Wgpu: `Presentation` (`render/wgpu/mod.rs`) is the window's `Surface` or an `Offscreen` texture (`Rgba8Unorm`, `RENDER_ATTACHMENT | COPY_SRC`); `acquire_screen` gives the frame's view, so an offscreen frame is never skipped as an occluded window's is. The device comes from `WgpuRenderSystemBackend::new_headless` (no surface; a software adapter if no GPU; `WGPU_BACKEND` and the other `WGPU_*` variables apply). Captures take the same `encode_capture` path as with a surface.
- Pacing: nothing waits for the display, so each headless frame waits for the frame before it to finish on the GPU (a GL fence, `last_frame_fence`; Wgpu, the previous `SubmissionIndex`), so the CPU never runs more than a frame ahead.

## Frame capture (screenshots)

- `RenderSystem::request_capture` (`render/capture.rs`) captures the frame being drawn, as presented that frame: the final image, or the blitted scene alone for scene-only requests. Results are RGBA8, top row first, opaque, at framebuffer size. Requests are split by kind (with UI, scene only), and each kind is captured at most once per frame. OpenGL completes them inside `end_frame`; Wgpu encodes the copies before present and completes them once the readback buffer is mapped.
- OpenGL reads the back buffer with `glReadPixels`: right after the scene blit for scene-only captures, and after the UI for the rest. Rows are flipped, since GL reads bottom-up.
- Wgpu can't copy from the surface: it's configured for `RENDER_ATTACHMENT` only, the only usage some backends (web) allow. On capture frames, the blit pass and the UI pass are encoded again into a framebuffer-sized capture texture in the surface format, then copied into a `MAP_READ` buffer with rows padded to 256 bytes. Desktop waits on the device so the capture finishes that frame. On web, the buffer is mapped later from the browser's event loop (a couple of frames). BGRA surfaces are swizzled to RGBA. Formats other than 8-bit RGBA/BGRA return an error.
- Web captures fail in Playwright's Chromium headless shell, whose WebGPU rejects `mapAsync` ("A valid external Instance reference no longer exists"). Full Chromium in headless mode maps fine, on Metal and on SwiftShader; the web smoke test uses it. On Linux, headless Chrome also needs Vulkan for WebGPU (`--enable-features=Vulkan --use-vulkan=swiftshader --use-angle=swiftshader` with SwiftShader). Without Vulkan, the canvas stays blank and maps fail with wgpu's generic "Error occurred when trying to async map a buffer".
- The `Engine` drains finished captures every frame (`take_finished_captures`). Use `Engine::request_screenshot`, not the render system directly.

## Texture cache

- `TextureCache` (`render/texture.rs`) is a `Slab` of backend textures plus a pre-hashed name→index lookup. It has no LRU and no eviction. The `tex_cache_initial_capacity: 128` is only a capacity hint.
- Two textures whose names hash to the same value cause a panic ("TextureCache key collision").
- Built-in 8×8 handles: `TextureHandle::Invalid` (dummy) and `TextureHandle::White`.
- Textures the UI library manages itself (its font atlas) go through `UiManagedTextures` (`ui/renderer.rs`): created on their first full update, updated in place by partial ones, recreated under a new name when a full update changes their size or settings. A replaced or freed texture is released a frame later, once the frame that may still draw it has been drawn.

## Culling

- Sprites, lines and points that are fully outside the viewport are dropped. The helpers are `is_rect_fully_offscreen`, `is_line_fully_offscreen` and `is_point_fully_offscreen` in `render/mod.rs`, called from the frontend and from both backends.
- On the game side, the tile map is drawn and animated only over the camera's visible `CellRange` (`GameSession::draw_tile_map` → `TileMapRenderer::draw_map` in `game/src/tile/rendering.rs`; `GameSession::update_anims`). There's no spatial acceleration structure beyond that.
- A building is drawn from its base cell's tile; its other cells hold blockers, which draw nothing. A building whose base cell is off the visible range but one of whose blockers is on it (a large footprint seen close up: an 8 × 8 monument at zoom 6) is added to the objects pass once, from that blocker (`draw_objects_layer`), so it isn't culled while part of it shows.
