//! Tipos de objetos PDF y su parser.

use alloc::vec::Vec;
use alloc::collections::BTreeMap;
use alloc::boxed::Box;

use crate::error::PdfError;
use crate::limits::Limits;
use crate::lexer::{Cursor, parse_int, parse_real, parse_u32, is_whitespace, decode_name, decode_hex_string};

/// Tipos de objetos PDF según ISO 32000.
#[derive(Debug, Clone)]
pub enum PdfObject {
    Null,
    Boolean(bool),
    Integer(i64),
    Real(f64),
    Name(Vec<u8>),
    String(Vec<u8>),
    Array(Vec<PdfObject>),
    Dictionary(Dict),
    /// Stream: diccionario + datos sin decodificar (slice del archivo original).
    Stream {
        dict: Dict,
        /// Offset en el archivo donde comienza el stream data (después de "stream\n").
        data_offset: usize,
        /// Longitud en bytes del stream data crudo.
        data_len: usize,
    },
    /// Referencia indirecta: número de objeto, número de generación.
    Reference(u32, u16),
}

/// Diccionario PDF: nombre → objeto, ordenado por nombre.
pub type Dict = BTreeMap<Vec<u8>, PdfObject>;

/// Rectángulo PDF (MediaBox, CropBox, etc.).
#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x:      f64,
    pub y:      f64,
    pub width:  f64,
    pub height: f64,
}

impl Rect {
    /// Construye desde un array PDF [x0, y0, x1, y1].
    pub fn from_array(arr: &[PdfObject]) -> Option<Self> {
        if arr.len() < 4 { return None; }
        let x0 = to_f64(&arr[0])?;
        let y0 = to_f64(&arr[1])?;
        let x1 = to_f64(&arr[2])?;
        let y1 = to_f64(&arr[3])?;
        let (x, w) = if x1 > x0 { (x0, x1 - x0) } else { (x1, x0 - x1) };
        let (y, h) = if y1 > y0 { (y0, y1 - y0) } else { (y1, y0 - y1) };
        Some(Self { x, y, width: w, height: h })
    }
}

fn to_f64(obj: &PdfObject) -> Option<f64> {
    match obj {
        PdfObject::Integer(n) => Some(*n as f64),
        PdfObject::Real(r)    => Some(*r),
        _ => None,
    }
}

/// Parsea un objeto PDF en la posición actual del cursor.
/// `depth` controla la recursión para prevenir stack overflow.
pub fn parse_object(cur: &mut Cursor<'_>, limits: &Limits, depth: u32) -> Result<PdfObject, PdfError> {
    if depth > limits.max_object_depth {
        return Err(PdfError::ResourceLimit("profundidad de objeto excedida"));
    }

    cur.skip_whitespace();

    match cur.peek() {
        None => Err(PdfError::InvalidObject),

        // Boolean / keywords
        Some(b't') => {
            if cur.consume(b"true") { Ok(PdfObject::Boolean(true)) }
            else { Err(PdfError::InvalidObject) }
        }
        Some(b'f') => {
            if cur.consume(b"false") { Ok(PdfObject::Boolean(false)) }
            else { Err(PdfError::InvalidObject) }
        }
        Some(b'n') => {
            if cur.consume(b"null") { Ok(PdfObject::Null) }
            else { Err(PdfError::InvalidObject) }
        }

        // Nombre: /Name
        Some(b'/') => {
            cur.pos += 1; // consume '/'
            let start = cur.pos;
            while let Some(b) = cur.peek() {
                if is_whitespace(b) || is_delimiter_for_name(b) { break; }
                cur.pos += 1;
            }
            let raw = cur.slice(start, cur.pos);
            Ok(PdfObject::Name(decode_name(raw)))
        }

        // String literal: (...)
        Some(b'(') => {
            cur.pos += 1; // consume '('
            parse_literal_string(cur)
        }

        // Hex string o inicio de dict: < o <<
        Some(b'<') => {
            if cur.data.get(cur.pos+1) == Some(&b'<') {
                // Diccionario
                cur.pos += 2;
                let dict = parse_dict(cur, limits, depth + 1)?;

                cur.skip_whitespace();

                // ¿Viene 'stream'?
                if cur.starts_with(b"stream") {
                    cur.pos += 6; // consume "stream"
                    // El stream debe seguir \r\n o \n
                    if cur.peek() == Some(b'\r') { cur.pos += 1; }
                    if cur.peek() == Some(b'\n') { cur.pos += 1; }

                    let data_offset = cur.pos;

                    // Leer /Length del dict. Si es un Integer inline lo usamos
                    // directamente. Si es una Reference (`N 0 R`) o está ausente,
                    // buscamos el delimitador `endstream` — PDFs generados por
                    // la mayoría de las herramientas usan /Length indirecto.
                    let data_len = match dict.get(b"Length".as_slice()) {
                        Some(PdfObject::Integer(n)) if *n >= 0 => {
                            let n = *n as usize;
                            if n > limits.max_stream_size {
                                return Err(PdfError::ResourceLimit("stream demasiado grande"));
                            }
                            // Validar que endstream aparece cerca de la posición esperada;
                            // si no, caer a búsqueda por escaneo.
                            if data_offset + n <= cur.data.len() {
                                n
                            } else {
                                find_endstream(cur.data, data_offset, limits.max_stream_size)
                                    .ok_or(PdfError::Unsupported("stream sin endstream"))?
                            }
                        }
                        _ => {
                            find_endstream(cur.data, data_offset, limits.max_stream_size)
                                .ok_or(PdfError::Unsupported("stream sin endstream"))?
                        }
                    };

                    if data_offset + data_len > cur.data.len() {
                        return Err(PdfError::OffsetOutOfRange(data_offset + data_len));
                    }

                    cur.pos = data_offset + data_len;
                    cur.skip_whitespace();
                    // Consumimos 'endstream' si está presente; si no, el siguiente
                    // parse_object reportará error al no encontrar 'endobj'.
                    let _ = cur.consume(b"endstream");

                    Ok(PdfObject::Stream { dict, data_offset, data_len })
                } else {
                    Ok(PdfObject::Dictionary(dict))
                }
            } else {
                // Hex string
                cur.pos += 1; // consume '<'
                let start = cur.pos;
                while let Some(b) = cur.peek() {
                    if b == b'>' { break; }
                    cur.pos += 1;
                }
                let raw = cur.slice(start, cur.pos);
                let bytes = decode_hex_string(raw);
                if cur.peek() == Some(b'>') { cur.pos += 1; }
                Ok(PdfObject::String(bytes))
            }
        }

        // Array: [...]
        Some(b'[') => {
            cur.pos += 1;
            parse_array(cur, limits, depth + 1)
        }

        // Número o referencia indirecta (n g R)
        Some(b'0'..=b'9') | Some(b'+') | Some(b'-') | Some(b'.') => {
            parse_number_or_reference(cur, limits, depth)
        }

        Some(b) => Err(PdfError::InvalidObject),
    }
}

/// Parsea un array PDF [...].
fn parse_array(cur: &mut Cursor<'_>, limits: &Limits, depth: u32) -> Result<PdfObject, PdfError> {
    let mut arr = Vec::new();
    loop {
        cur.skip_whitespace();
        if cur.peek() == Some(b']') { cur.pos += 1; break; }
        if cur.is_eof() { return Err(PdfError::InvalidObject); }
        if arr.len() >= limits.max_array_len {
            return Err(PdfError::ResourceLimit("array demasiado grande"));
        }
        arr.push(parse_object(cur, limits, depth)?);
    }
    Ok(PdfObject::Array(arr))
}

/// Parsea un diccionario PDF << ... >>.
pub fn parse_dict(cur: &mut Cursor<'_>, limits: &Limits, depth: u32) -> Result<Dict, PdfError> {
    let mut dict = Dict::new();
    loop {
        cur.skip_whitespace();
        if cur.starts_with(b">>") { cur.pos += 2; break; }
        if cur.is_eof() { return Err(PdfError::InvalidObject); }
        if dict.len() >= limits.max_dict_len {
            return Err(PdfError::ResourceLimit("diccionario demasiado grande"));
        }

        // Clave: debe ser un nombre
        let key = match parse_object(cur, limits, depth)? {
            PdfObject::Name(n) => n,
            _ => return Err(PdfError::InvalidObject),
        };

        // Valor: cualquier objeto
        cur.skip_whitespace();
        let value = parse_object(cur, limits, depth)?;

        dict.insert(key, value);
    }
    Ok(dict)
}

/// Parsea un string literal PDF (...)
fn parse_literal_string(cur: &mut Cursor<'_>) -> Result<PdfObject, PdfError> {
    let mut bytes = Vec::new();
    let mut depth = 1i32;
    let max_len = 1024 * 1024; // 1MB máx para un string

    loop {
        if bytes.len() > max_len {
            return Err(PdfError::ResourceLimit("string literal demasiado largo"));
        }
        match cur.next_byte() {
            None => return Err(PdfError::InvalidObject),
            Some(b'\\') => {
                match cur.next_byte() {
                    Some(b'n')  => bytes.push(b'\n'),
                    Some(b'r')  => bytes.push(b'\r'),
                    Some(b't')  => bytes.push(b'\t'),
                    Some(b'b')  => bytes.push(0x08),
                    Some(b'f')  => bytes.push(0x0c),
                    Some(b'(')  => bytes.push(b'('),
                    Some(b')')  => bytes.push(b')'),
                    Some(b'\\') => bytes.push(b'\\'),
                    Some(b'\n') | Some(b'\r') => {} // line continuation
                    // Octal
                    Some(d1 @ b'0'..=b'7') => {
                        let mut val = (d1 - b'0') as u8;
                        for _ in 0..2 {
                            match cur.peek() {
                                Some(d @ b'0'..=b'7') => {
                                    val = val * 8 + (d - b'0');
                                    cur.pos += 1;
                                }
                                _ => break,
                            }
                        }
                        bytes.push(val);
                    }
                    Some(b) => bytes.push(b),
                    None => return Err(PdfError::InvalidObject),
                }
            }
            Some(b'(') => { depth += 1; bytes.push(b'('); }
            Some(b')') => {
                depth -= 1;
                if depth == 0 { break; }
                bytes.push(b')');
            }
            Some(b) => bytes.push(b),
        }
    }
    Ok(PdfObject::String(bytes))
}

/// Parsea un número, o una referencia indirecta (N G R).
fn parse_number_or_reference(cur: &mut Cursor<'_>, limits: &Limits, depth: u32) -> Result<PdfObject, PdfError> {
    let save = cur.pos;
    let word1 = cur.read_number_bytes();

    // Intentar como referencia: necesita un segundo número y 'R'
    let save_after_n1 = cur.pos;
    cur.skip_whitespace();

    // ¿El siguiente token es un número (gen_num)?
    if matches!(cur.peek(), Some(b'0'..=b'9')) {
        let gen_start = cur.pos;
        let word2 = cur.read_number_bytes();
        cur.skip_whitespace();

        if cur.peek() == Some(b'R') {
            cur.pos += 1;
            // Es una referencia
            if let (Some(obj_num), Some(gen_num)) = (parse_u32(word1), parse_u32(word2)) {
                if obj_num > limits.max_objects {
                    return Err(PdfError::ResourceLimit("número de objeto demasiado alto"));
                }
                return Ok(PdfObject::Reference(obj_num, gen_num as u16));
            }
        }

        // No era referencia — restaurar y parsear solo el primer número
        cur.pos = save_after_n1;
    }

    // Parsear como número
    let num_bytes = cur.slice(save, save_after_n1);

    // ¿Es real (tiene punto)?
    if num_bytes.contains(&b'.') {
        parse_real(num_bytes)
            .map(PdfObject::Real)
            .ok_or(PdfError::InvalidObject)
    } else {
        parse_int(num_bytes)
            .map(PdfObject::Integer)
            .ok_or(PdfError::InvalidObject)
    }
}

fn is_delimiter_for_name(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Busca la palabra clave `endstream` en `data` empezando desde `start`.
/// Devuelve la longitud del stream (sin incluir el EOL que precede a `endstream`).
/// Retorna `None` si no se encuentra dentro de `max_len` bytes.
fn find_endstream(data: &[u8], start: usize, max_len: usize) -> Option<usize> {
    const NEEDLE: &[u8] = b"endstream";
    let end_limit = core::cmp::min(data.len(), start.saturating_add(max_len));
    if end_limit < start + NEEDLE.len() {
        return None;
    }

    let mut i = start;
    while i + NEEDLE.len() <= end_limit {
        if &data[i..i + NEEDLE.len()] == NEEDLE {
            // Retroceder sobre el EOL que separa el stream de `endstream`
            // (spec PDF: el EOL inmediatamente antes de `endstream` no es
            // parte del stream).
            let mut trim = i;
            if trim > start && data[trim - 1] == b'\n' { trim -= 1; }
            if trim > start && data[trim - 1] == b'\r' { trim -= 1; }
            return Some(trim - start);
        }
        i += 1;
    }
    None
}

// ── Helpers para acceso a diccionarios ───────────────────────────────────────

impl PdfObject {
    /// Accede como diccionario.
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            PdfObject::Dictionary(d) => Some(d),
            PdfObject::Stream { dict, .. } => Some(dict),
            _ => None,
        }
    }

    /// Accede como nombre (bytes).
    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            PdfObject::Name(n) => Some(n),
            _ => None,
        }
    }

    /// Accede como entero.
    pub fn as_integer(&self) -> Option<i64> {
        match self {
            PdfObject::Integer(n) => Some(*n),
            _ => None,
        }
    }

    /// Accede como array.
    pub fn as_array(&self) -> Option<&[PdfObject]> {
        match self {
            PdfObject::Array(a) => Some(a),
            _ => None,
        }
    }

    /// Accede como referencia.
    pub fn as_reference(&self) -> Option<(u32, u16)> {
        match self {
            PdfObject::Reference(n, g) => Some((*n, *g)),
            _ => None,
        }
    }
}
