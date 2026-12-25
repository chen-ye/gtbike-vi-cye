//! Shared ViceHook 2D overlay FFI wrappers, font constants, and RAII GPU resource registry.

use std::ffi::CString;
use std::sync::Mutex;

use vicehook::sys;

pub const FONT_COND_BOLD: i32 = 2; // Bahnschrift Bold Condensed
pub const FONT_COND_SEMI: i32 = 3; // Bahnschrift SemiBold SemiCondensed

pub const ALIGN_LEFT: i32 = 0;
pub const ALIGN_CENTER: i32 = 1;
pub const ALIGN_RIGHT: i32 = 2;

/// RAII registry tracking allocated ViceHook overlay layers (`> 0`) and textures (`>= 0`).
#[derive(Debug, Default)]
pub struct GpuResourceRegistry {
    layers: Vec<i32>,
    textures: Vec<i32>,
}

impl GpuResourceRegistry {
    pub const fn new() -> Self {
        Self {
            layers: Vec::new(),
            textures: Vec::new(),
        }
    }

    pub fn register_layer(&mut self, id: i32) {
        if id > 0 && !self.layers.contains(&id) {
            self.layers.push(id);
        }
    }

    pub fn register_texture(&mut self, id: i32) {
        if id >= 0 && !self.textures.contains(&id) {
            self.textures.push(id);
        }
    }

    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize) {
        (self.layers.len(), self.textures.len())
    }

    pub fn release_with(
        &mut self,
        mut free_layer: impl FnMut(i32),
        mut free_texture: impl FnMut(i32),
    ) {
        for layer in self.layers.drain(..) {
            if layer > 0 {
                free_layer(layer);
            }
        }
        for tex in self.textures.drain(..) {
            if tex >= 0 {
                free_texture(tex);
            }
        }
    }

    pub fn release_all(&mut self) {
        #[cfg(not(test))]
        self.release_with(
            |layer| unsafe { sys::layerFree(layer) },
            |tex| unsafe { sys::releaseTexture(tex) },
        );
        #[cfg(test)]
        self.release_with(|_| {}, |_| {});
    }
}

impl Drop for GpuResourceRegistry {
    fn drop(&mut self) {
        self.release_all();
    }
}

static GPU_REGISTRY: Mutex<GpuResourceRegistry> = Mutex::new(GpuResourceRegistry::new());

/// Register a ViceHook layer ID for guaranteed teardown in `__gtbikevi_unload`.
pub fn register_layer(id: i32) {
    if id <= 0 {
        return;
    }
    if let Ok(mut reg) = GPU_REGISTRY.lock() {
        reg.register_layer(id);
    }
}

/// Register a ViceHook texture ID for guaranteed teardown in `__gtbikevi_unload`.
pub fn register_texture(id: i32) {
    if id < 0 {
        return;
    }
    if let Ok(mut reg) = GPU_REGISTRY.lock() {
        reg.register_texture(id);
    }
}

/// Release every registered ViceHook overlay layer and texture.
/// Safe to call multiple times during unload/hot-reload.
pub fn release_registered_resources() {
    if let Ok(mut reg) = GPU_REGISTRY.lock() {
        reg.release_all();
    }
}

#[inline]
pub fn draw_rect(x: f32, y: f32, w: f32, h: f32, rgba: u32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    unsafe { sys::drawRect(x, y, w, h, rgba) };
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn draw_rounded(x: f32, y: f32, w: f32, h: f32, from: u32, to: u32, radius: f32, line: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    unsafe { sys::drawGradient(x, y, w, h, from, to, 0, radius, line) };
}

pub fn draw_text_font(text: &str, x: f32, y: f32, size: f32, rgba: u32, align: i32, font: i32) {
    let c = CString::new(text.replace('\0', " ")).unwrap_or_default();
    unsafe { sys::drawTextFont(c.as_ptr(), x, y, size, rgba, align, font) };
}

pub fn measure_text_raw(text: &str, size: f32, font: i32) -> Option<f32> {
    let c = CString::new(text.replace('\0', " ")).unwrap_or_default();
    let w = unsafe { sys::getTextWidthFont(c.as_ptr(), size, font) };
    (w.is_finite() && w > 0.0).then_some(w)
}

pub fn estimate_text_width_hu(text: &str, size: f32) -> f32 {
    let units: f32 = text
        .chars()
        .map(|ch| match ch {
            '.' | ',' | ':' | ';' | '!' | '|' => 0.22,
            'i' | 'l' | 'I' | '1' | ' ' => 0.28,
            '-' | '/' => 0.34,
            'm' | 'w' | 'M' | 'W' | '%' => 0.60,
            _ => 0.45,
        })
        .sum();
    units * size
}

pub fn measure_text(text: &str, size: f32, font: i32, aspect: f32) -> f32 {
    measure_text_raw(text, size, font).unwrap_or_else(|| estimate_text_width_hu(text, size) / aspect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_registry_deduplicates_filters_and_releases_once() {
        let mut reg = GpuResourceRegistry::new();
        reg.register_layer(0);
        reg.register_layer(-1);
        reg.register_layer(3);
        reg.register_layer(3);
        reg.register_layer(7);

        reg.register_texture(-5);
        reg.register_texture(0);
        reg.register_texture(0);
        reg.register_texture(4);
        assert_eq!(reg.counts(), (2, 2));

        let mut freed_layers = Vec::new();
        let mut freed_textures = Vec::new();
        reg.release_with(|l| freed_layers.push(l), |t| freed_textures.push(t));
        assert_eq!(freed_layers, vec![3, 7]);
        assert_eq!(freed_textures, vec![0, 4]);
        assert_eq!(reg.counts(), (0, 0));

        // Second release is a no-op.
        freed_layers.clear();
        freed_textures.clear();
        reg.release_with(|l| freed_layers.push(l), |t| freed_textures.push(t));
        assert!(freed_layers.is_empty());
        assert!(freed_textures.is_empty());
    }
}
