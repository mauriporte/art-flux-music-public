//! The few libprojectM 4 C calls this app needs (projectM-4.dll / libprojectM-4.so, see build.rs).
#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_void, CString};

type Handle = *mut c_void;
const MONO: i32 = 1;

extern "C" {
    fn projectm_create() -> Handle;
    fn projectm_destroy(h: Handle);
    fn projectm_load_preset_file(h: Handle, filename: *const c_char, smooth: bool);
    fn projectm_set_texture_search_paths(h: Handle, paths: *const *const c_char, count: usize);
    fn projectm_set_hard_cut_enabled(h: Handle, on: bool);
    fn projectm_set_soft_cut_duration(h: Handle, seconds: f64);
    fn projectm_set_preset_duration(h: Handle, seconds: f64);
    fn projectm_set_mesh_size(h: Handle, w: usize, h2: usize);
    fn projectm_set_fps(h: Handle, fps: i32);
    fn projectm_set_preset_locked(h: Handle, lock: bool);
    fn projectm_set_window_size(h: Handle, w: usize, h2: usize);
    fn projectm_pcm_get_max_samples() -> u32;
    fn projectm_pcm_add_float(h: Handle, samples: *const f32, count: u32, channels: i32);
    fn projectm_opengl_render_frame(h: Handle);
}

#[cfg(windows)]
#[link(name = "glew32", kind = "dylib")]
extern "system" {
    fn glewInit() -> u32;
    static mut glewExperimental: u8; // needed for a core-profile context
}

/// Loads OpenGL's functions for libprojectM (GLEW on Windows; elsewhere the system's GL library does it).
pub fn init_gl() -> bool {
    #[cfg(windows)]
    {
        let r = unsafe {
            glewExperimental = 1;
            glewInit()
        };
        if r != 0 {
            log::error!("glewInit failed: {r}");
            return false;
        }
    }
    true
}

/// One projectM instance on the current OpenGL context. Presets change only when this app says so.
pub struct ProjectM(Handle);

impl ProjectM {
    pub fn new(textures: &str) -> Option<Self> {
        let h = unsafe { projectm_create() };
        if h.is_null() {
            return None;
        }
        let t = CString::new(textures).unwrap_or_default();
        unsafe {
            projectm_set_texture_search_paths(h, [t.as_ptr()].as_ptr(), 1);
            projectm_set_fps(h, 60);
            // The Pi 4 evaluates each preset's per-vertex code on its CPU: a quarter of the mesh keeps it smooth.
            if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
                projectm_set_mesh_size(h, 32, 24);
            } else {
                projectm_set_mesh_size(h, 64, 48);
            }
            projectm_set_hard_cut_enabled(h, false); // no sudden jumps
            projectm_set_soft_cut_duration(h, 3.0);
            projectm_set_preset_duration(h, 1e9);
            projectm_set_preset_locked(h, true);
        }
        Some(ProjectM(h))
    }

    pub fn load(&self, path: &str, smooth: bool) {
        if let Ok(p) = CString::new(path) {
            unsafe { projectm_load_preset_file(self.0, p.as_ptr(), smooth) }
        }
    }

    pub fn resize(&self, w: u32, h: u32) {
        unsafe { projectm_set_window_size(self.0, w as usize, h as usize) }
    }

    pub fn add_mono(&self, samples: &[f32]) {
        let max = unsafe { projectm_pcm_get_max_samples() }.max(1) as usize;
        for c in samples.chunks(max) {
            unsafe { projectm_pcm_add_float(self.0, c.as_ptr(), c.len() as u32, MONO) }
        }
    }

    pub fn render(&self) {
        unsafe { projectm_opengl_render_frame(self.0) }
    }
}

impl Drop for ProjectM {
    fn drop(&mut self) {
        unsafe { projectm_destroy(self.0) }
    }
}
