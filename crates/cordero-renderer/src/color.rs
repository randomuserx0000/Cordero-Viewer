//! Tipos de color PDF.

/// Color RGBA con componentes en [0.0, 1.0].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Color {
    pub const WHITE: Self = Self { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const BLACK: Self = Self { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

    pub fn rgb(r: f64, g: f64, b: f64) -> Self {
        Self { r: r.clamp(0.0, 1.0), g: g.clamp(0.0, 1.0), b: b.clamp(0.0, 1.0), a: 1.0 }
    }

    pub fn gray(v: f64) -> Self {
        Self::rgb(v, v, v)
    }

    /// Convierte CMYK a RGB (aproximación estándar).
    pub fn cmyk(c: f64, m: f64, y: f64, k: f64) -> Self {
        let k1 = 1.0 - k.clamp(0.0, 1.0);
        Self::rgb(
            (1.0 - c.clamp(0.0, 1.0)) * k1,
            (1.0 - m.clamp(0.0, 1.0)) * k1,
            (1.0 - y.clamp(0.0, 1.0)) * k1,
        )
    }

    /// Convierte a bytes RGBA (0-255).
    pub fn to_rgba_bytes(self) -> [u8; 4] {
        [
            (self.r * 255.0) as u8,
            (self.g * 255.0) as u8,
            (self.b * 255.0) as u8,
            (self.a * 255.0) as u8,
        ]
    }
}
