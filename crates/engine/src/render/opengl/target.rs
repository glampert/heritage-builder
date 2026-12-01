use common::Size;

use super::{
    buffer::NULL_BUFFER_HANDLE,
    panic_if_gl_error,
    texture::{OpenGlTexture, TextureCreationParams, TextureFilter, TextureSettings, TextureUnit, TextureWrapMode},
};
use crate::{log, render};

// ----------------------------------------------
// RenderTarget
// ----------------------------------------------

pub struct RenderTarget {
    size: Size,
    framebuffer_handle: gl::types::GLuint,
    color_rt_texture: OpenGlTexture, // Mandatory color render target texture.
    blit_filter: gl::types::GLenum,  // Filter used when blitting the color rt to screen.
}

impl RenderTarget {
    pub fn new(size: Size, sampling_filter: TextureFilter) -> Self {
        debug_assert!(size.is_valid());

        let color_rt_texture = OpenGlTexture::new(TextureCreationParams {
            name: "offscreen_render_target",
            size,
            pixels: &[],
            settings: TextureSettings { filter: sampling_filter, wrap_mode: TextureWrapMode::ClampToEdge, mipmaps: false },
            tex_unit: TextureUnit(0),
            allow_settings_change: false,
        });

        let framebuffer_handle = unsafe {
            let mut framebuffer_handle = NULL_BUFFER_HANDLE;

            gl::GenFramebuffers(1, &mut framebuffer_handle);
            if framebuffer_handle == NULL_BUFFER_HANDLE {
                panic!("Failed to create framebuffer handle!");
            }

            gl::BindFramebuffer(gl::FRAMEBUFFER, framebuffer_handle);

            gl::FramebufferTexture2D(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::TEXTURE_2D, color_rt_texture.handle(), 0);

            let framebuffer_status = gl::CheckFramebufferStatus(gl::FRAMEBUFFER);
            if framebuffer_status != gl::FRAMEBUFFER_COMPLETE {
                log::error!(
                    log::channel!("render"),
                    "Invalid framebuffer status for 'offscreen_render_target': 0x{:X}",
                    framebuffer_status
                );
            }

            panic_if_gl_error();

            gl::BindFramebuffer(gl::FRAMEBUFFER, NULL_BUFFER_HANDLE);

            framebuffer_handle
        };

        let blit_filter = match sampling_filter {
            TextureFilter::Nearest | TextureFilter::NearestMipmapNearest | TextureFilter::NearestMipmapLinear => gl::NEAREST,
            TextureFilter::Linear | TextureFilter::LinearMipmapNearest | TextureFilter::LinearMipmapLinear => gl::LINEAR,
        };

        Self { size, framebuffer_handle, color_rt_texture, blit_filter }
    }

    // Draws the target over all of the screen, which stays bound for drawing (the UI goes next).
    pub fn blit_to_screen(&self, screen: &ScreenTarget, dest_size: Size) {
        debug_assert!(dest_size.is_valid());
        debug_assert!(self.is_valid() && self.blit_filter != 0);

        unsafe {
            // Bind source framebuffer for reading:
            gl::BindFramebuffer(gl::READ_FRAMEBUFFER, self.framebuffer_handle);

            // Bind the screen's framebuffer for drawing:
            gl::BindFramebuffer(gl::DRAW_FRAMEBUFFER, screen.handle());

            // Blit color buffer:
            gl::BlitFramebuffer(
                0,
                0,
                self.size.width,
                self.size.height,
                0,
                0,
                dest_size.width,
                dest_size.height,
                gl::COLOR_BUFFER_BIT,
                self.blit_filter,
            );

            gl::BindFramebuffer(gl::READ_FRAMEBUFFER, NULL_BUFFER_HANDLE);
        }
    }

    #[inline]
    pub fn is_valid(&self) -> bool {
        use render::texture::Texture;

        self.framebuffer_handle != NULL_BUFFER_HANDLE && self.color_rt_texture.is_valid() && self.size.is_valid()
    }

    #[inline]
    pub fn handle(&self) -> gl::types::GLuint {
        self.framebuffer_handle
    }

    #[inline]
    pub fn size(&self) -> Size {
        self.size
    }
}

impl Drop for RenderTarget {
    fn drop(&mut self) {
        if self.framebuffer_handle != NULL_BUFFER_HANDLE {
            unsafe {
                gl::DeleteFramebuffers(1, &self.framebuffer_handle);
            }

            self.framebuffer_handle = NULL_BUFFER_HANDLE;
        }
    }
}

// ----------------------------------------------
// ScreenTarget
// ----------------------------------------------

// Where each frame ends up, the scene blitted onto it and the UI drawn over it: the window's
// default framebuffer, or (headless) a framebuffer-sized one of our own that nothing shows, since
// a context without a window has no default framebuffer. Captures read it either way.
pub enum ScreenTarget {
    Default,
    Offscreen { framebuffer_handle: gl::types::GLuint, renderbuffer_handle: gl::types::GLuint, size: Size },
}

impl ScreenTarget {
    pub fn offscreen(size: Size) -> Self {
        debug_assert!(size.is_valid());

        let mut framebuffer_handle = NULL_BUFFER_HANDLE;
        let mut renderbuffer_handle = NULL_BUFFER_HANDLE;

        unsafe {
            gl::GenFramebuffers(1, &mut framebuffer_handle);
            gl::GenRenderbuffers(1, &mut renderbuffer_handle);
            if framebuffer_handle == NULL_BUFFER_HANDLE || renderbuffer_handle == NULL_BUFFER_HANDLE {
                panic!("Failed to create the offscreen screen's framebuffer!");
            }

            gl::BindRenderbuffer(gl::RENDERBUFFER, renderbuffer_handle);
            gl::RenderbufferStorage(gl::RENDERBUFFER, gl::RGBA8, size.width, size.height);

            gl::BindFramebuffer(gl::FRAMEBUFFER, framebuffer_handle);
            gl::FramebufferRenderbuffer(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::RENDERBUFFER, renderbuffer_handle);

            let framebuffer_status = gl::CheckFramebufferStatus(gl::FRAMEBUFFER);
            if framebuffer_status != gl::FRAMEBUFFER_COMPLETE {
                panic!("Invalid framebuffer status for the offscreen screen: 0x{framebuffer_status:X}");
            }

            panic_if_gl_error();

            gl::BindFramebuffer(gl::FRAMEBUFFER, NULL_BUFFER_HANDLE);
            gl::BindRenderbuffer(gl::RENDERBUFFER, 0);
        }

        log::info!(log::channel!("render"), "Offscreen screen: {size}.");

        Self::Offscreen { framebuffer_handle, renderbuffer_handle, size }
    }

    // The framebuffer to draw the frame into and read captures from.
    #[inline]
    pub fn handle(&self) -> gl::types::GLuint {
        match self {
            Self::Default => NULL_BUFFER_HANDLE,
            Self::Offscreen { framebuffer_handle, .. } => *framebuffer_handle,
        }
    }

    // Keeps an offscreen screen the framebuffer's size (the UI's scissor rects count rows from it).
    pub fn resize(&mut self, new_size: Size) {
        debug_assert!(new_size.is_valid());

        if let Self::Offscreen { renderbuffer_handle, size, .. } = self
            && *size != new_size
        {
            unsafe {
                gl::BindRenderbuffer(gl::RENDERBUFFER, *renderbuffer_handle);
                gl::RenderbufferStorage(gl::RENDERBUFFER, gl::RGBA8, new_size.width, new_size.height);
                gl::BindRenderbuffer(gl::RENDERBUFFER, 0);
            }
            *size = new_size;
        }
    }
}

impl Drop for ScreenTarget {
    fn drop(&mut self) {
        if let Self::Offscreen { framebuffer_handle, renderbuffer_handle, .. } = self {
            unsafe {
                gl::DeleteFramebuffers(1, framebuffer_handle);
                gl::DeleteRenderbuffers(1, renderbuffer_handle);
            }
            *framebuffer_handle = NULL_BUFFER_HANDLE;
            *renderbuffer_handle = NULL_BUFFER_HANDLE;
        }
    }
}
