//! Hands our panels to macOS 26, which draws them with its own Liquid Glass (macos/Glass.swift).
use shizuku_glass::Shape;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

#[repr(C)]
struct Pane {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    opacity: f32,
    layer: i32,
}

unsafe extern "C" {
    fn shizuku_glass_show(view: *mut std::ffi::c_void, panes: *const Pane, count: isize, dark: bool,
                          pixels: *const u8, width: isize, height: isize) -> bool;
}

/// Shows the shapes (in logical pixels) with the overlay on top. False when macOS has no such glass.
pub fn show(window: &Window, shapes: &[Shape], overlay: &[u8], size: (u32, u32), dark: bool, accent: [f32; 3]) -> bool {
    let Ok(RawWindowHandle::AppKit(handle)) = window.window_handle().map(|h| h.as_raw()) else { return false };
    let panes: Vec<Pane> = shapes.iter().map(|s| Pane {
        x: s.x, y: s.y, w: s.w, h: s.h, radius: s.radius, opacity: s.opacity, layer: s.layer as i32,
    }).collect();
    let pixels = if panes.is_empty() { Vec::new() } else { crate::ink::colour(overlay, dark, accent) };
    // SAFETY: the view belongs to the open window, this is the main thread, and the buffers outlive the call.
    unsafe {
        shizuku_glass_show(handle.ns_view.as_ptr(), panes.as_ptr(), panes.len() as isize, dark,
                           pixels.as_ptr(), size.0 as isize, size.1 as isize)
    }
}
