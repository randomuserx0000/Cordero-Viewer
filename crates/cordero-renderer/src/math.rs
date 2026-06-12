//! Helpers matemáticos compatibles con no_std.
//!
//! `f64::round()` vive en `std`, no en `core`. Como el renderer corre dentro
//! del unikernel, implementamos aquí las operaciones que necesitamos sin
//! depender de `libm` ni de intrínsecos FP.

/// Redondea `x` al entero más cercano como `i32` (banker-agnóstico: half-away-from-zero).
#[inline]
pub fn round_i32(x: f64) -> i32 {
    if x >= 0.0 {
        (x + 0.5) as i32
    } else {
        -((-x + 0.5) as i32)
    }
}

/// Redondea `x` al entero más cercano como `u32`. Valores negativos → 0.
#[inline]
pub fn round_u32(x: f64) -> u32 {
    if x <= 0.0 {
        0
    } else {
        (x + 0.5) as u32
    }
}
