//! cordero-parser: parser PDF de grado militar para no_std.
//!
//! Principios de diseño:
//!   - Cero dependencias externas — código 100% auditable
//!   - no_std compatible (corre dentro del unikernel)
//!   - Todos los límites aplicados (anti-DoS, anti-zip-bomb)
//!   - Sin JavaScript, sin red, sin Launch Actions
//!   - En caso de error: siempre retorna Err, nunca panic con datos

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod error;
pub mod limits;
pub mod lexer;
pub mod objects;
pub mod xref;
pub mod document;

pub use document::{Document, RawStream};
pub use error::PdfError;
pub use limits::Limits;
pub use objects::{PdfObject, Rect};
