//! Límites de seguridad del parser (anti-DoS, anti-zip-bomb).
//!
//! Todos los límites están aplicados en el parser.
//! Un PDF que exceda cualquier límite resulta en PdfError::ResourceLimit.

/// Límites configurables del parser.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Tamaño máximo del archivo PDF en bytes.
    pub max_file_size: usize,
    /// Número máximo de objetos indirectos en la xref table.
    pub max_objects: u32,
    /// Profundidad máxima del árbol de páginas.
    pub max_page_tree_depth: u32,
    /// Número máximo de páginas.
    pub max_pages: u32,
    /// Profundidad máxima de objetos anidados (arrays/dicts dentro de otros).
    pub max_object_depth: u32,
    /// Tamaño máximo de un stream descomprimido en bytes.
    pub max_stream_size: usize,
    /// Número máximo de entradas en un array.
    pub max_array_len: usize,
    /// Número máximo de entradas en un diccionario.
    pub max_dict_len: usize,
    /// Número máximo de revisiones xref (incremental updates).
    pub max_xref_revisions: u32,
}

impl Limits {
    /// Límites seguros para documentos de grado militar.
    pub const fn secure() -> Self {
        Self {
            max_file_size:      64 * 1024 * 1024,  // 64 MB
            max_objects:        1_000_000,
            max_page_tree_depth: 32,
            max_pages:          10_000,
            max_object_depth:   32,
            max_stream_size:    64 * 1024 * 1024,  // 64 MB
            max_array_len:      65536,
            max_dict_len:       4096,
            max_xref_revisions: 128,
        }
    }

    /// Límites mínimos para testing.
    pub const fn minimal() -> Self {
        Self {
            max_file_size:      1024 * 1024,  // 1 MB
            max_objects:        10_000,
            max_page_tree_depth: 8,
            max_pages:          100,
            max_object_depth:   8,
            max_stream_size:    1024 * 1024,
            max_array_len:      1024,
            max_dict_len:       256,
            max_xref_revisions: 16,
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::secure()
    }
}
