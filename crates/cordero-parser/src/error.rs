//! Tipos de error del parser PDF.

/// Error del parser PDF.
#[derive(Debug, Clone, PartialEq)]
pub enum PdfError {
    /// El archivo no tiene la cabecera %PDF-
    InvalidHeader,
    /// No se encontró startxref
    NoStartXref,
    /// La tabla xref está malformada
    InvalidXref,
    /// Se encontró un objeto con estructura inválida
    InvalidObject,
    /// Un objeto referenciado no existe en la tabla xref
    ObjectNotFound(u32),
    /// La página solicitada no existe
    PageOutOfRange { requested: u32, total: u32 },
    /// El árbol de páginas tiene un ciclo o es demasiado profundo
    PageTreeDepthExceeded,
    /// Se excedió un límite de seguridad (anti-DoS)
    ResourceLimit(&'static str),
    /// El PDF está cifrado — no soportado
    Encrypted,
    /// Característica no soportada pero no peligrosa
    Unsupported(&'static str),
    /// Offset fuera de rango del archivo
    OffsetOutOfRange(usize),
    /// Decodificación de stream fallida
    StreamDecode,
    /// Error de codificación UTF-8 / bytes
    Encoding,
}

impl core::fmt::Display for PdfError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidHeader           => write!(f, "cabecera %PDF- inválida"),
            Self::NoStartXref             => write!(f, "no se encontró startxref"),
            Self::InvalidXref             => write!(f, "tabla xref inválida"),
            Self::InvalidObject           => write!(f, "objeto PDF inválido"),
            Self::ObjectNotFound(n)       => write!(f, "objeto {} no encontrado", n),
            Self::PageOutOfRange{requested,total}
                                          => write!(f, "página {} fuera de rango (total: {})", requested, total),
            Self::PageTreeDepthExceeded   => write!(f, "árbol de páginas demasiado profundo"),
            Self::ResourceLimit(msg)      => write!(f, "límite de seguridad excedido: {}", msg),
            Self::Encrypted               => write!(f, "PDF cifrado no soportado"),
            Self::Unsupported(msg)        => write!(f, "característica no soportada: {}", msg),
            Self::OffsetOutOfRange(off)   => write!(f, "offset {} fuera del archivo", off),
            Self::StreamDecode            => write!(f, "error decodificando stream"),
            Self::Encoding                => write!(f, "error de codificación"),
        }
    }
}
