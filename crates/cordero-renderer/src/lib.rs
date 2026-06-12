//! cordero-renderer: rasterizador PDF de grado militar para no_std.
//!
//! Convierte páginas PDF en bitmaps RGBA usando solo operaciones en memoria.
//! Sin GPU, sin syscalls de red, sin estado persistente.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod bitmap;
pub mod color;
pub mod decompress;
pub mod font;
pub mod graphics_state;
pub mod math;
pub mod content;
pub mod page;

pub use bitmap::Bitmap;
pub use page::{render_page, RenderError};
