//! Parseo de la tabla de referencias cruzadas (xref).
//!
//! Soporta:
//!   - Tablas xref clásicas (xref + trailer)
//!   - XRef streams (PDF 1.5+, tabla xref en un stream comprimido)
//!     → Sprint 3: se detectan pero se retorna Unsupported
//!   - Actualizaciones incrementales (múltiples startxref)

use alloc::collections::BTreeMap;

use crate::error::PdfError;
use crate::limits::Limits;
use crate::lexer::{Cursor, parse_u64, parse_u32, parse_int};
use crate::objects::{parse_object, PdfObject, Dict};

/// Entrada en la tabla xref.
#[derive(Debug, Clone, Copy)]
pub struct XrefEntry {
    /// Offset en el archivo donde está el objeto.
    pub offset: u64,
    /// Número de generación.
    pub gen: u16,
    /// `true` = en uso, `false` = libre.
    pub in_use: bool,
}

/// Tabla de referencias cruzadas completa.
pub struct XrefTable {
    /// obj_num → XrefEntry
    entries: BTreeMap<u32, XrefEntry>,
    /// Diccionario trailer (contiene /Root, /Info, /Size, etc.)
    pub trailer: Dict,
}

impl XrefTable {
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            trailer: Dict::new(),
        }
    }

    /// Retorna la entrada para un objeto, si existe.
    pub fn get(&self, obj_num: u32) -> Option<&XrefEntry> {
        self.entries.get(&obj_num)
    }

    /// Número total de entradas registradas.
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Punto de entrada: construye la XrefTable leyendo desde el final del archivo.
pub fn build_xref(data: &[u8], limits: &Limits) -> Result<XrefTable, PdfError> {
    let startxref_offset = find_startxref(data)?;
    let mut table = XrefTable::new();
    let mut revisions = 0u32;

    // Seguir la cadena de /Prev para actualizaciones incrementales
    let mut current_offset = Some(startxref_offset);

    while let Some(offset) = current_offset {
        if revisions >= limits.max_xref_revisions {
            return Err(PdfError::ResourceLimit("demasiadas revisiones xref"));
        }
        revisions += 1;

        let offset = offset as usize;
        if offset >= data.len() {
            return Err(PdfError::OffsetOutOfRange(offset));
        }

        let mut cur = Cursor::at(data, offset);
        cur.skip_whitespace();

        if cur.starts_with(b"xref") {
            // Tabla xref clásica
            let prev = parse_classic_xref(&mut cur, &mut table, limits)?;
            current_offset = prev;
        } else {
            // Podría ser un xref stream (PDF 1.5+)
            // Por ahora: intentar parsear como stream object
            // Si tiene /Type /XRef → lo rechazamos elegantemente
            return Err(PdfError::Unsupported("xref streams (PDF 1.5+) — use PDF 1.4 o anterior"));
        }
    }

    // Verificar que tenemos /Root
    if !table.trailer.contains_key(b"Root".as_slice()) {
        return Err(PdfError::InvalidXref);
    }

    Ok(table)
}

/// Encuentra el offset del startxref buscando desde el final del archivo.
fn find_startxref(data: &[u8]) -> Result<u64, PdfError> {
    // Buscar en los últimos 1024 bytes (evitar escanear archivos grandes)
    let search_from = data.len().saturating_sub(1024);
    let window = &data[search_from..];

    // Buscar la ÚLTIMA ocurrencia de "startxref"
    let keyword = b"startxref";
    let rel_pos = window.windows(keyword.len())
        .rposition(|w| w == keyword)
        .ok_or(PdfError::NoStartXref)?;

    let abs_pos = search_from + rel_pos;
    let mut cur = Cursor::at(data, abs_pos + keyword.len());
    cur.skip_whitespace();

    let word = cur.read_word();
    parse_u64(word).ok_or(PdfError::NoStartXref)
}

/// Parsea una tabla xref clásica. Retorna el offset /Prev si existe.
fn parse_classic_xref(
    cur:    &mut Cursor<'_>,
    table:  &mut XrefTable,
    limits: &Limits,
) -> Result<Option<u64>, PdfError> {
    // Consumir "xref"
    if !cur.consume(b"xref") {
        return Err(PdfError::InvalidXref);
    }
    cur.skip_whitespace();

    // Parsear subsecciones: "first_obj count\n" seguido de 'count' entradas
    loop {
        cur.skip_whitespace();

        // ¿Llegamos al "trailer"?
        if cur.starts_with(b"trailer") {
            break;
        }

        // Leer "first_obj count"
        let first_word = cur.read_word();
        let first_obj = parse_u32(first_word).ok_or(PdfError::InvalidXref)?;
        cur.skip_whitespace();
        let count_word = cur.read_word();
        let count = parse_u32(count_word).ok_or(PdfError::InvalidXref)?;

        if table.entries.len() as u64 + count as u64 > limits.max_objects as u64 {
            return Err(PdfError::ResourceLimit("demasiados objetos en xref"));
        }

        // Cada entrada tiene 20 bytes exactos: "OOOOOOOOOO GGGGG X \n"
        cur.skip_whitespace();

        for i in 0..count {
            let obj_num = first_obj.checked_add(i).ok_or(PdfError::InvalidXref)?;
            let entry = parse_xref_entry(cur)?;

            // Solo insertamos si no existe ya (las actualizaciones incrementales
            // tienen precedencia: la primera revisión que leemos es la más reciente)
            table.entries.entry(obj_num).or_insert(entry);
        }
    }

    // Parsear "trailer << ... >>"
    if !cur.consume(b"trailer") {
        return Err(PdfError::InvalidXref);
    }
    cur.skip_whitespace();
    if !cur.consume(b"<<") {
        return Err(PdfError::InvalidXref);
    }

    let trailer_dict = crate::objects::parse_dict(cur, limits, 0)?;

    // Mergear en la tabla (solo las claves que no existen — la más reciente gana)
    for (k, v) in trailer_dict {
        table.trailer.entry(k).or_insert(v);
    }

    // Leer /Prev para seguir la cadena
    let prev = table.trailer.get(b"Prev".as_slice())
        .and_then(|o| o.as_integer())
        .map(|n| n as u64);

    Ok(prev)
}

/// Parsea una única entrada xref de 20 bytes.
fn parse_xref_entry(cur: &mut Cursor<'_>) -> Result<XrefEntry, PdfError> {
    // Formato: "0000000000 00000 n \n" o "0000000000 00000 f \n"
    // Toleramos variaciones de whitespace
    let offset_word = cur.read_word();
    let offset = parse_u64(offset_word).ok_or(PdfError::InvalidXref)?;

    cur.skip_whitespace();
    let gen_word = cur.read_word();
    let gen = parse_u32(gen_word).ok_or(PdfError::InvalidXref)? as u16;

    cur.skip_whitespace();
    let flag = cur.read_word();
    let in_use = match flag {
        b"n" => true,
        b"f" => false,
        _    => return Err(PdfError::InvalidXref),
    };

    Ok(XrefEntry { offset, gen, in_use })
}
