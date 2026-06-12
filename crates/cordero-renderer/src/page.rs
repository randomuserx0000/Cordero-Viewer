//! Punto de entrada del renderer: convierte una página PDF en un Bitmap RGBA.

use alloc::vec::Vec;

use cordero_parser::{Document, Limits, PdfError};

use crate::bitmap::Bitmap;
use crate::content;
use crate::decompress;
use crate::math;

/// Error de renderizado.
#[derive(Debug)]
pub enum RenderError {
    /// El parser PDF falló.
    Parse(PdfError),
    /// Un stream no se pudo decodificar.
    StreamDecode(&'static str),
    /// El bitmap resultante excedería el límite de tamaño.
    OutputTooLarge,
}

impl From<PdfError> for RenderError {
    fn from(e: PdfError) -> Self {
        RenderError::Parse(e)
    }
}

/// Máximo de píxeles permitido en el bitmap de salida (seguridad anti-DoS).
const MAX_PIXELS: u32 = 8192 * 8192;

/// DPI por defecto cuando el caller no especifica `target_width`.
///
/// 150 DPI ≈ doble de resolución que el default PDF (72 DPI) y produce
/// bordes/texto suaves en pantallas modernas sin explotar memoria:
/// una página Letter (8.5×11") a 150 DPI → 1275×1650 px ≈ 8.4 MB RGBA.
pub const DEFAULT_DPI: u32 = 150;

/// Renderiza la página `page_index` (0-indexed) del documento como Bitmap RGBA.
///
/// * `target_width` — ancho deseado en píxeles; `0` usa `DEFAULT_DPI` (150 dpi).
/// * `limits`       — límites del parser (se reutilizan para el tamaño máximo de stream).
pub fn render_page(
    doc: &Document<'_>,
    page_index: u32,
    target_width: u32,
    limits: &Limits,
) -> Result<Bitmap, RenderError> {
    let page_info = doc.page_info(page_index)?;

    let page_w_pts = page_info.media_box.width.max(1.0);
    let page_h_pts = page_info.media_box.height.max(1.0);

    // Píxeles por punto PDF
    let scale = if target_width == 0 {
        DEFAULT_DPI as f64 / 72.0
    } else {
        target_width as f64 / page_w_pts
    };

    let bmp_w = math::round_u32(page_w_pts * scale).max(1);
    let bmp_h = math::round_u32(page_h_pts * scale).max(1);

    if bmp_w.saturating_mul(bmp_h) > MAX_PIXELS {
        return Err(RenderError::OutputTooLarge);
    }

    let mut bitmap = Bitmap::new(bmp_w, bmp_h);

    // Obtener content streams crudos y ejecutarlos sobre el bitmap
    let raw_streams = doc.page_raw_streams(page_index)?;

    for stream in &raw_streams {
        let filter_refs: Vec<&[u8]> = stream.filters.iter().map(|v| v.as_slice()).collect();

        let decoded = if filter_refs.is_empty() {
            stream.data.to_vec()
        } else {
            decompress::decode_stream(&filter_refs, stream.data, limits.max_stream_size)
                .map_err(RenderError::StreamDecode)?
        };

        content::execute(&mut bitmap, &decoded, scale, page_h_pts);
    }

    Ok(bitmap)
}
