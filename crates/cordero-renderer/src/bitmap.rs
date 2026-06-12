//! Buffer de píxeles RGBA y operaciones primitivas de rasterización.

use alloc::vec::Vec;
use crate::color::Color;
use crate::math;

/// Bitmap RGBA, 8 bits por canal, row-major, top-left origin.
pub struct Bitmap {
    pub data:   Vec<u8>,
    pub width:  u32,
    pub height: u32,
}

impl Bitmap {
    /// Crea un bitmap con fondo blanco.
    pub fn new(width: u32, height: u32) -> Self {
        let size = (width as usize) * (height as usize) * 4;
        let mut data = Vec::with_capacity(size);
        // Fondo blanco (PDF pages are white by default)
        for _ in 0..(width * height) {
            data.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
        }
        Self { data, width, height }
    }

    /// Dibuja un píxel en coordenadas bitmap (top-left origin).
    #[inline]
    pub fn set_pixel(&mut self, x: i32, y: i32, color: Color) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = (y as usize * self.width as usize + x as usize) * 4;
        let rgba = color.to_rgba_bytes();
        if idx + 3 < self.data.len() {
            self.data[idx]     = rgba[0];
            self.data[idx + 1] = rgba[1];
            self.data[idx + 2] = rgba[2];
            self.data[idx + 3] = rgba[3];
        }
    }

    /// Rellena un rectángulo con un color.
    /// Coordenadas en espacio bitmap (top-left origin).
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color) {
        let rgba = color.to_rgba_bytes();
        let x0 = x.max(0) as usize;
        let y0 = y.max(0) as usize;
        let x1 = (x + w).min(self.width as i32).max(0) as usize;
        let y1 = (y + h).min(self.height as i32).max(0) as usize;

        for row in y0..y1 {
            let row_start = (row * self.width as usize + x0) * 4;
            let row_end   = (row * self.width as usize + x1) * 4;
            if row_end > self.data.len() { break; }
            for px in self.data[row_start..row_end].chunks_mut(4) {
                px.copy_from_slice(&rgba);
            }
        }
    }

    /// Dibuja el borde de un rectángulo.
    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, lw: f64, color: Color) {
        let lw = lw.max(1.0) as i32;
        // Top
        self.fill_rect(x, y, w, lw, color);
        // Bottom
        self.fill_rect(x, y + h - lw, w, lw, color);
        // Left
        self.fill_rect(x, y, lw, h, color);
        // Right
        self.fill_rect(x + w - lw, y, lw, h, color);
    }

    /// Dibuja una línea entre dos puntos (algoritmo de Bresenham).
    pub fn draw_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, lw: f64, color: Color) {
        let lw = lw.max(1.0) as i32;
        let dx = (x1 - x0).abs();
        let dy = (y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx - dy;
        let mut cx = x0;
        let mut cy = y0;

        loop {
            // Dibuja un punto grueso según lw
            let half = lw / 2;
            self.fill_rect(cx - half, cy - half, lw, lw, color);

            if cx == x1 && cy == y1 { break; }
            let e2 = 2 * err;
            if e2 > -dy { err -= dy; cx += sx; }
            if e2 < dx  { err += dx; cy += sy; }
        }
    }

    /// Rellena un polígono con scanline fill.
    /// `points` son pares (x, y) en espacio bitmap.
    pub fn fill_polygon(&mut self, points: &[(i32, i32)], color: Color) {
        if points.len() < 3 { return; }

        let y_min = points.iter().map(|&(_, y)| y).min().unwrap_or(0).max(0);
        let y_max = points.iter().map(|&(_, y)| y).max().unwrap_or(0).min(self.height as i32 - 1);

        for y in y_min..=y_max {
            // Encontrar intersecciones con cada arista
            let mut xs: alloc::vec::Vec<i32> = alloc::vec::Vec::new();
            let n = points.len();
            let mut j = n - 1;
            for i in 0..n {
                let (xi, yi) = points[i];
                let (xj, yj) = points[j];
                if (yi <= y && yj > y) || (yj <= y && yi > y) {
                    let x = xi + (y - yi) * (xj - xi) / (yj - yi);
                    xs.push(x);
                }
                j = i;
            }
            xs.sort_unstable();
            let mut k = 0;
            while k + 1 < xs.len() {
                let x0 = xs[k].max(0);
                let x1 = xs[k+1].min(self.width as i32 - 1);
                if x0 < x1 {
                    self.fill_rect(x0, y, x1 - x0, 1, color);
                }
                k += 2;
            }
        }
    }

    /// Convierte coordenadas PDF (bottom-left, points) a coordenadas bitmap (top-left, pixels).
    /// `page_height` es la altura de la página en puntos PDF.
    /// `scale` es el factor de escala (pixels por punto).
    #[inline]
    pub fn pdf_to_bitmap(&self, px: f64, py: f64, page_height: f64, scale: f64) -> (i32, i32) {
        (
            math::round_i32(px * scale),
            math::round_i32((page_height - py) * scale),
        )
    }
}
