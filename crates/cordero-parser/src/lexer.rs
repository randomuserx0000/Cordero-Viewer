//! Lexer (tokenizador) PDF.
//!
//! Opera sobre un slice de bytes — sin copias, sin allocaciones.
//! Todas las operaciones son O(n) y tienen límites implícitos de tamaño de entrada.

/// Cursor sobre un slice de bytes con posición actual.
pub struct Cursor<'a> {
    pub data: &'a [u8],
    pub pos:  usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    /// Byte actual sin avanzar.
    #[inline]
    pub fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    /// Byte actual, avanza 1.
    #[inline]
    pub fn next_byte(&mut self) -> Option<u8> {
        let b = self.data.get(self.pos).copied()?;
        self.pos += 1;
        Some(b)
    }

    /// Retorna el resto desde pos hasta end.
    #[inline]
    pub fn remaining(&self) -> &'a [u8] {
        &self.data[self.pos..]
    }

    /// Slice entre dos posiciones.
    #[inline]
    pub fn slice(&self, start: usize, end: usize) -> &'a [u8] {
        &self.data[start..end]
    }

    pub fn is_eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// Avanza ignorando whitespace y comentarios PDF.
    pub fn skip_whitespace(&mut self) {
        loop {
            match self.peek() {
                Some(b' ')  | Some(b'\t') | Some(b'\r') |
                Some(b'\n') | Some(b'\x0c') | Some(b'\x00') => { self.pos += 1; }
                Some(b'%') => {
                    // Comentario: avanzar hasta fin de línea
                    self.pos += 1;
                    while let Some(b) = self.peek() {
                        self.pos += 1;
                        if b == b'\n' || b == b'\r' { break; }
                    }
                }
                _ => break,
            }
        }
    }

    /// Lee una palabra hasta el próximo whitespace o delimitador PDF.
    pub fn read_word(&mut self) -> &'a [u8] {
        self.skip_whitespace();
        let start = self.pos;
        while let Some(b) = self.peek() {
            if is_whitespace(b) || is_delimiter(b) { break; }
            self.pos += 1;
        }
        self.slice(start, self.pos)
    }

    /// Lee un número entero o real. Retorna el slice de bytes del número.
    pub fn read_number_bytes(&mut self) -> &'a [u8] {
        self.skip_whitespace();
        let start = self.pos;
        if matches!(self.peek(), Some(b'+') | Some(b'-')) {
            self.pos += 1;
        }
        while matches!(self.peek(), Some(b'0'..=b'9') | Some(b'.')) {
            self.pos += 1;
        }
        self.slice(start, self.pos)
    }

    /// Lee una línea completa (hasta \n o \r\n).
    pub fn read_line(&mut self) -> &'a [u8] {
        let start = self.pos;
        while let Some(b) = self.peek() {
            self.pos += 1;
            if b == b'\n' { break; }
            if b == b'\r' {
                if self.peek() == Some(b'\n') { self.pos += 1; }
                break;
            }
        }
        // Trim trailing \r\n
        let mut end = self.pos;
        while end > start && (self.data[end-1] == b'\r' || self.data[end-1] == b'\n') {
            end -= 1;
        }
        self.slice(start, end)
    }

    /// Verifica si la posición actual comienza con `needle`.
    pub fn starts_with(&self, needle: &[u8]) -> bool {
        self.data.get(self.pos..).map_or(false, |s| s.starts_with(needle))
    }

    /// Avanza pos si los siguientes bytes son `needle`.
    pub fn consume(&mut self, needle: &[u8]) -> bool {
        if self.starts_with(needle) {
            self.pos += needle.len();
            true
        } else {
            false
        }
    }

    /// Busca `needle` en el slice, retorna el offset desde el inicio del slice.
    pub fn find_in_window(data: &[u8], needle: &[u8]) -> Option<usize> {
        if needle.is_empty() || data.len() < needle.len() { return None; }
        data.windows(needle.len()).position(|w| w == needle)
    }
}

/// Parsea un entero i64 desde bytes ASCII.
pub fn parse_int(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() { return None; }
    let (negative, rest) = match bytes[0] {
        b'-' => (true,  &bytes[1..]),
        b'+' => (false, &bytes[1..]),
        _    => (false, bytes),
    };
    if rest.is_empty() { return None; }
    let mut result: i64 = 0;
    for &b in rest {
        if b < b'0' || b > b'9' { return None; }
        result = result.checked_mul(10)?.checked_add((b - b'0') as i64)?;
    }
    if negative { Some(-result) } else { Some(result) }
}

/// Parsea un número real f64 desde bytes ASCII (sin usar std).
pub fn parse_real(bytes: &[u8]) -> Option<f64> {
    if bytes.is_empty() { return None; }
    let (negative, rest) = match bytes[0] {
        b'-' => (true,  &bytes[1..]),
        b'+' => (false, &bytes[1..]),
        _    => (false, bytes),
    };
    let mut result: f64 = 0.0;
    let mut frac_div: f64 = 1.0;
    let mut in_frac = false;
    let mut has_digits = false;

    for &b in rest {
        match b {
            b'0'..=b'9' => {
                has_digits = true;
                let d = (b - b'0') as f64;
                if in_frac {
                    frac_div *= 10.0;
                    result += d / frac_div;
                } else {
                    result = result * 10.0 + d;
                }
            }
            b'.' if !in_frac => { in_frac = true; }
            _ => return None,
        }
    }
    if !has_digits { return None; }
    if negative { Some(-result) } else { Some(result) }
}

/// Parsea un u32 (para obj_num, gen_num, offsets en xref).
pub fn parse_u32(bytes: &[u8]) -> Option<u32> {
    let v = parse_int(bytes)?;
    if v < 0 || v > u32::MAX as i64 { return None; }
    Some(v as u32)
}

/// Parsea un u64 (para offsets de archivo).
pub fn parse_u64(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() { return None; }
    let mut result: u64 = 0;
    for &b in bytes {
        if b < b'0' || b > b'9' { return None; }
        result = result.checked_mul(10)?.checked_add((b - b'0') as u64)?;
    }
    Some(result)
}

#[inline]
pub fn is_whitespace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\x00')
}

#[inline]
pub fn is_delimiter(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Decodifica un nombre PDF (elimina escapes #XX).
pub fn decode_name(raw: &[u8]) -> alloc::vec::Vec<u8> {
    let mut out = alloc::vec::Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'#' && i + 2 < raw.len() {
            if let (Some(hi), Some(lo)) = (hex_digit(raw[i+1]), hex_digit(raw[i+2])) {
                out.push(hi << 4 | lo);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decodifica una hex string PDF `<4142>` → bytes.
pub fn decode_hex_string(raw: &[u8]) -> alloc::vec::Vec<u8> {
    let mut out = alloc::vec::Vec::with_capacity(raw.len() / 2);
    let filtered: alloc::vec::Vec<u8> = raw.iter()
        .filter(|&&b| !is_whitespace(b))
        .copied()
        .collect();
    let mut i = 0;
    while i + 1 < filtered.len() {
        if let (Some(hi), Some(lo)) = (hex_digit(filtered[i]), hex_digit(filtered[i+1])) {
            out.push(hi << 4 | lo);
        }
        i += 2;
    }
    // Si hay dígito impar, el último nibble se completa con 0
    if i < filtered.len() {
        if let Some(hi) = hex_digit(filtered[i]) {
            out.push(hi << 4);
        }
    }
    out
}
