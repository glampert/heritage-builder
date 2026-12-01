use std::ffi::{CStr, c_void};

// Loads the OpenGL functions of the context current on this thread, through its display's
// proc address lookup by C name.
//
// On MacOS `gl::load_with` writes a line to stderr for each function it can't find, which we
// don't need or care about. The lines go to a log file instead, kept for inspection.
pub(super) fn load_gl_functions<F>(get_proc_address: F)
where
    F: Fn(&CStr) -> *const c_void,
{
    let load_gl = || {
        gl::load_with(|symbol| {
            // Avoid a heap allocation per symbol: copy the name + null terminator
            // onto the stack. No GL function name exceeds 64 bytes.
            let bytes = symbol.as_bytes();
            debug_assert!(bytes.len() < 128, "GL symbol too long: {symbol}");

            let mut buf = [0u8; 128];
            buf[..bytes.len()].copy_from_slice(bytes);

            // SAFETY: buf ends with a null byte and `symbol` is a valid C
            // identifier (no interior nulls).
            let c_str = unsafe { CStr::from_bytes_with_nul_unchecked(&buf[..=bytes.len()]) };
            get_proc_address(c_str).cast()
        });
    };

    #[cfg(target_os = "macos")]
    super::platform::redirect_stderr(load_gl, "stderr_gl_load_app.log");

    #[cfg(not(target_os = "macos"))]
    load_gl();
}
