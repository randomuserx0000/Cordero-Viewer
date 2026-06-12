//! Intérprete de content streams PDF.
//!
//! Tokeniza el stream y ejecuta operadores gráficos sobre un Bitmap.
//! Implementa los operadores más comunes del PDF spec §8-9.
//!
//! Operadores soportados:
//!   Path: m l h re S s f F f* B b n
//!   Gráficos: q Q cm w M J j d i ri gs
//!   Color: g G rg RG k K cs CS sc SC
//!   Texto: BT ET Tf Td TD Tm T* Tj TJ ' " Tc Tw Tz TL Tr Ts
//!   Otros: Do (ignorado), BI/EI (inline image, ignorado)

use alloc::vec::Vec;
use crate::bitmap::Bitmap;
use crate::font;
use crate::graphics_state::{GfxMachine, Matrix, PathCmd};
use crate::math;

// ── Tokenizer ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
enum Token<'a> {
    Integer(i64),
    Real(f64),
    Name(&'a [u8]),       // /Name
    LiteralStr(Vec<u8>),  // (string)
    HexStr(Vec<u8>),      // <hex>
    ArrayOpen,            // [
    ArrayClose,           // ]
    Op(&'a [u8]),         // keyword
}

struct Tokenizer<'a> {
    data: &'a [u8],
    pos:  usize,
}

impl<'a> Tokenizer<'a> {
    fn new(data: &'a [u8]) -> Self { Self { data, pos: 0 } }

    fn skip_ws(&mut self) {
        while self.pos < self.data.len() {
            let b = self.data[self.pos];
            if b == b'%' {
                // Comment: skip to EOL
                while self.pos < self.data.len() && self.data[self.pos] != b'\n' && self.data[self.pos] != b'\r' {
                    self.pos += 1;
                }
            } else if b == b' ' || b == b'\t' || b == b'\r' || b == b'\n' || b == 0x0C || b == 0x00 {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn read_literal_string(&mut self) -> Vec<u8> {
        // pos is past '('
        let mut out = Vec::new();
        let mut depth = 1i32;
        while self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            match b {
                b'\\' => {
                    if self.pos < self.data.len() {
                        let esc = self.data[self.pos];
                        self.pos += 1;
                        match esc {
                            b'n'  => out.push(b'\n'),
                            b'r'  => out.push(b'\r'),
                            b't'  => out.push(b'\t'),
                            b'b'  => out.push(0x08),
                            b'f'  => out.push(0x0C),
                            b'('  => out.push(b'('),
                            b')'  => out.push(b')'),
                            b'\\' => out.push(b'\\'),
                            b'0'..=b'7' => {
                                // Octal up to 3 digits
                                let mut val = (esc - b'0') as u32;
                                for _ in 0..2 {
                                    if self.pos < self.data.len() && self.data[self.pos] >= b'0' && self.data[self.pos] <= b'7' {
                                        val = val * 8 + (self.data[self.pos] - b'0') as u32;
                                        self.pos += 1;
                                    } else { break; }
                                }
                                out.push(val as u8);
                            }
                            b'\r' | b'\n' => {
                                // line continuation — skip
                                if esc == b'\r' && self.pos < self.data.len() && self.data[self.pos] == b'\n' {
                                    self.pos += 1;
                                }
                            }
                            _ => out.push(esc),
                        }
                    }
                }
                b'(' => { depth += 1; out.push(b); }
                b')' => {
                    depth -= 1;
                    if depth == 0 { break; }
                    out.push(b);
                }
                _ => out.push(b),
            }
        }
        out
    }

    fn read_hex_string(&mut self) -> Vec<u8> {
        // pos is past '<'
        let mut out = Vec::new();
        let mut hi: Option<u8> = None;
        while self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            if b == b'>' { break; }
            if b.is_ascii_whitespace() { continue; }
            let nib = hex_nibble(b);
            if let Some(h) = hi.take() {
                out.push((h << 4) | nib);
            } else {
                hi = Some(nib);
            }
        }
        if let Some(h) = hi {
            out.push(h << 4);
        }
        out
    }

    fn next(&mut self) -> Option<Token<'a>> {
        self.skip_ws();
        if self.pos >= self.data.len() { return None; }

        let b = self.data[self.pos];

        // Literal string
        if b == b'(' {
            self.pos += 1;
            return Some(Token::LiteralStr(self.read_literal_string()));
        }

        // Hex string or dict start <<
        if b == b'<' {
            self.pos += 1;
            if self.pos < self.data.len() && self.data[self.pos] == b'<' {
                self.pos += 1;
                return Some(Token::Op(b"<<"));
            }
            return Some(Token::HexStr(self.read_hex_string()));
        }

        // Dict end >>
        if b == b'>' && self.pos + 1 < self.data.len() && self.data[self.pos + 1] == b'>' {
            self.pos += 2;
            return Some(Token::Op(b">>"));
        }

        // Array
        if b == b'[' { self.pos += 1; return Some(Token::ArrayOpen); }
        if b == b']' { self.pos += 1; return Some(Token::ArrayClose); }

        // Name
        if b == b'/' {
            self.pos += 1;
            let start = self.pos;
            while self.pos < self.data.len() && !is_delimiter(self.data[self.pos]) {
                self.pos += 1;
            }
            return Some(Token::Name(&self.data[start..self.pos]));
        }

        // Number or keyword
        let start = self.pos;
        while self.pos < self.data.len() && !is_delimiter(self.data[self.pos]) {
            self.pos += 1;
        }
        let word = &self.data[start..self.pos];

        // Try integer
        if let Some(i) = parse_int(word) {
            return Some(Token::Integer(i));
        }
        // Try real
        if let Some(r) = parse_real(word) {
            return Some(Token::Real(r));
        }

        Some(Token::Op(word))
    }
}

#[inline]
fn is_delimiter(b: u8) -> bool {
    matches!(b, b' '|b'\t'|b'\r'|b'\n'|0x0C|0x00|b'('|b')'|b'<'|b'>'|b'['|b']'|b'{'|b'}'|b'/'|b'%')
}

fn hex_nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}

fn parse_int(s: &[u8]) -> Option<i64> {
    if s.is_empty() { return None; }
    let (neg, s) = if s[0] == b'-' { (true, &s[1..]) } else if s[0] == b'+' { (false, &s[1..]) } else { (false, s) };
    if s.is_empty() { return None; }
    let mut val: i64 = 0;
    for &b in s {
        if b < b'0' || b > b'9' { return None; }
        val = val * 10 + (b - b'0') as i64;
    }
    Some(if neg { -val } else { val })
}

fn parse_real(s: &[u8]) -> Option<f64> {
    if s.is_empty() { return None; }
    let (neg, s) = if s[0] == b'-' { (true, &s[1..]) } else if s[0] == b'+' { (false, &s[1..]) } else { (false, s) };
    let mut has_digit = false;
    let mut int_part: i64 = 0;
    let mut frac_part: i64 = 0;
    let mut frac_div: f64 = 1.0;
    let mut in_frac = false;
    for &b in s {
        if b == b'.' {
            if in_frac { return None; }
            in_frac = true;
        } else if b >= b'0' && b <= b'9' {
            has_digit = true;
            if in_frac {
                frac_part = frac_part * 10 + (b - b'0') as i64;
                frac_div *= 10.0;
            } else {
                int_part = int_part * 10 + (b - b'0') as i64;
            }
        } else {
            return None;
        }
    }
    if !has_digit { return None; }
    let val = int_part as f64 + frac_part as f64 / frac_div;
    Some(if neg { -val } else { val })
}

// ── Operand stack ────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
enum Operand {
    Int(i64),
    Real(f64),
    Name(Vec<u8>),
    Str(Vec<u8>),
    Array(Vec<Operand>),
}

impl Operand {
    fn as_f64(&self) -> f64 {
        match self {
            Operand::Int(i)  => *i as f64,
            Operand::Real(r) => *r,
            _ => 0.0,
        }
    }
    fn as_i64(&self) -> i64 {
        match self {
            Operand::Int(i)  => *i,
            Operand::Real(r) => *r as i64,
            _ => 0,
        }
    }
}

fn pop_f(stack: &mut Vec<Operand>) -> f64 {
    stack.pop().map(|o| o.as_f64()).unwrap_or(0.0)
}
fn pop_i(stack: &mut Vec<Operand>) -> i64 {
    stack.pop().map(|o| o.as_i64()).unwrap_or(0)
}

// ── Render ───────────────────────────────────────────────────────────────────

/// Ejecuta un content stream sobre el bitmap dado.
///
/// * `bitmap` — buffer de píxeles RGBA destino
/// * `data`   — bytes del content stream (ya decodificados)
/// * `scale`  — pixels / punto PDF
/// * `page_h` — altura de página en puntos PDF
pub fn execute(bitmap: &mut Bitmap, data: &[u8], scale: f64, page_h: f64) {
    let mut gfx = GfxMachine::new();
    gfx.init_ctm(scale, page_h);

    let mut stack: Vec<Operand> = Vec::new();
    let mut tok = Tokenizer::new(data);

    // Para arrays TJ
    let mut in_array = false;
    let mut array_buf: Vec<Operand> = Vec::new();

    while let Some(token) = tok.next() {
        match token {
            // ── Push operands ──────────────────────────────────────────────
            Token::Integer(i) => {
                if in_array { array_buf.push(Operand::Int(i)); }
                else { stack.push(Operand::Int(i)); }
            }
            Token::Real(r) => {
                if in_array { array_buf.push(Operand::Real(r)); }
                else { stack.push(Operand::Real(r)); }
            }
            Token::Name(n) => {
                let v = n.to_vec();
                if in_array { array_buf.push(Operand::Name(v)); }
                else { stack.push(Operand::Name(v)); }
            }
            Token::LiteralStr(s) | Token::HexStr(s) => {
                if in_array { array_buf.push(Operand::Str(s)); }
                else { stack.push(Operand::Str(s)); }
            }
            Token::ArrayOpen => {
                in_array = true;
                array_buf.clear();
            }
            Token::ArrayClose => {
                in_array = false;
                let arr = core::mem::take(&mut array_buf);
                stack.push(Operand::Array(arr));
            }

            // ── Operators ──────────────────────────────────────────────────
            Token::Op(op) => {
                execute_op(op, &mut stack, bitmap, &mut gfx, scale, page_h);
            }
        }
    }
}

fn execute_op(
    op:     &[u8],
    stack:  &mut Vec<Operand>,
    bitmap: &mut Bitmap,
    gfx:    &mut GfxMachine,
    scale:  f64,
    page_h: f64,
) {
    match op {
        // ── Graphics state ─────────────────────────────────────────────
        b"q"  => gfx.save(),
        b"Q"  => gfx.restore(),
        b"w"  => { let w = pop_f(stack); gfx.set_line_width(w); }
        b"cm" => {
            let f = pop_f(stack); let e = pop_f(stack);
            let d = pop_f(stack); let c = pop_f(stack);
            let b2 = pop_f(stack); let a = pop_f(stack);
            gfx.concat_ctm(Matrix { a, b: b2, c, d, e, f });
        }
        // Ignored but parsed cleanly
        b"M" | b"J" | b"j" | b"d" | b"i" | b"ri" | b"gs" => { stack.clear(); }

        // ── Path construction ──────────────────────────────────────────
        b"m" => { let y = pop_f(stack); let x = pop_f(stack); gfx.move_to(x, y); }
        b"l" => { let y = pop_f(stack); let x = pop_f(stack); gfx.line_to(x, y); }
        b"h" => gfx.close_path(),
        b"re" => {
            let h = pop_f(stack); let w = pop_f(stack);
            let y = pop_f(stack); let x = pop_f(stack);
            gfx.rect(x, y, w, h);
        }
        // Bezier curves: approximate as line to endpoint (good enough for borders)
        b"c" => {
            let _y3 = pop_f(stack); let _x3 = pop_f(stack); // ep ignored in pops
            let _y2 = pop_f(stack); let _x2 = pop_f(stack);
            let _y1 = pop_f(stack); let _x1 = pop_f(stack);
            // endpoint
            let (ex, ey) = (_x3, _y3);
            gfx.line_to(ex, ey);
        }
        b"v" => {
            let _y3 = pop_f(stack); let _x3 = pop_f(stack);
            let _y2 = pop_f(stack); let _x2 = pop_f(stack);
            let (ex, ey) = (_x3, _y3);
            gfx.line_to(ex, ey);
        }
        b"y" => {
            let _y3 = pop_f(stack); let _x3 = pop_f(stack);
            let _y2 = pop_f(stack); let _x2 = pop_f(stack);
            let (ex, ey) = (_x3, _y3);
            gfx.line_to(ex, ey);
        }

        // ── Path painting ──────────────────────────────────────────────
        b"S"  => { paint_stroke(bitmap, gfx, scale); gfx.clear_path(); }
        b"s"  => { gfx.close_path(); paint_stroke(bitmap, gfx, scale); gfx.clear_path(); }
        b"f" | b"F" | b"f*" => { paint_fill(bitmap, gfx); gfx.clear_path(); }
        b"B" | b"B*" => {
            paint_fill(bitmap, gfx);
            paint_stroke(bitmap, gfx, scale);
            gfx.clear_path();
        }
        b"b" | b"b*" => {
            gfx.close_path();
            paint_fill(bitmap, gfx);
            paint_stroke(bitmap, gfx, scale);
            gfx.clear_path();
        }
        b"n" => gfx.clear_path(), // no-op path terminator

        // ── Color ──────────────────────────────────────────────────────
        b"g"  => { let v = pop_f(stack); gfx.set_fill_gray(v); }
        b"G"  => { let v = pop_f(stack); gfx.set_stroke_gray(v); }
        b"rg" => { let b2 = pop_f(stack); let g = pop_f(stack); let r = pop_f(stack); gfx.set_fill_rgb(r, g, b2); }
        b"RG" => { let b2 = pop_f(stack); let g = pop_f(stack); let r = pop_f(stack); gfx.set_stroke_rgb(r, g, b2); }
        b"k"  => { let k = pop_f(stack); let y2 = pop_f(stack); let m = pop_f(stack); let c = pop_f(stack); gfx.set_fill_cmyk(c, m, y2, k); }
        b"K"  => { let k = pop_f(stack); let y2 = pop_f(stack); let m = pop_f(stack); let c = pop_f(stack); gfx.set_stroke_cmyk(c, m, y2, k); }
        // sc/SC/cs/CS: color space + values — simplified: treat as RGB or gray
        b"sc" | b"scn" => {
            match stack.len() {
                1 => { let v = pop_f(stack); gfx.set_fill_gray(v); }
                3 => { let b2 = pop_f(stack); let g = pop_f(stack); let r = pop_f(stack); gfx.set_fill_rgb(r, g, b2); }
                4 => { let k = pop_f(stack); let y2 = pop_f(stack); let m = pop_f(stack); let c = pop_f(stack); gfx.set_fill_cmyk(c, m, y2, k); }
                _ => { stack.clear(); }
            }
        }
        b"SC" | b"SCN" => {
            match stack.len() {
                1 => { let v = pop_f(stack); gfx.set_stroke_gray(v); }
                3 => { let b2 = pop_f(stack); let g = pop_f(stack); let r = pop_f(stack); gfx.set_stroke_rgb(r, g, b2); }
                4 => { let k = pop_f(stack); let y2 = pop_f(stack); let m = pop_f(stack); let c = pop_f(stack); gfx.set_stroke_cmyk(c, m, y2, k); }
                _ => { stack.clear(); }
            }
        }
        b"cs" | b"CS" => { stack.pop(); } // color space name — just consume

        // ── Texto ──────────────────────────────────────────────────────
        b"BT" => gfx.begin_text(),
        b"ET" => {} // end text (noop — state preserved)
        b"Tf" => {
            let size = pop_f(stack);
            let name = stack.pop().and_then(|o| if let Operand::Name(n) = o { Some(n) } else { None }).unwrap_or_default();
            gfx.set_font(&name, size);
        }
        b"Td" => { let ty = pop_f(stack); let tx = pop_f(stack); gfx.text_move(tx, ty); }
        b"TD" => {
            let ty = pop_f(stack); let tx = pop_f(stack);
            gfx.current.text.leading = -ty;
            gfx.text_move(tx, ty);
        }
        b"Tm" => {
            let f2 = pop_f(stack); let e2 = pop_f(stack);
            let d2 = pop_f(stack); let c2 = pop_f(stack);
            let b2 = pop_f(stack); let a2 = pop_f(stack);
            gfx.set_text_matrix(a2, b2, c2, d2, e2, f2);
        }
        b"T*"  => gfx.text_next_line(),
        b"Tc"  => { let v = pop_f(stack); gfx.current.text.char_space = v; }
        b"Tw"  => { let v = pop_f(stack); gfx.current.text.word_space = v; }
        b"Tz"  => { let v = pop_f(stack); gfx.current.text.h_scale = v; }
        b"TL"  => { let v = pop_f(stack); gfx.current.text.leading = v; }
        b"Tr"  => { let v = pop_i(stack); gfx.current.text.render_mode = v as u8; }
        b"Ts"  => { let v = pop_f(stack); gfx.current.text.rise = v; }

        b"Tj" => {
            if let Some(Operand::Str(s)) = stack.pop() {
                draw_text_string(bitmap, gfx, &s, scale);
            }
        }
        b"'" => {
            gfx.text_next_line();
            if let Some(Operand::Str(s)) = stack.pop() {
                draw_text_string(bitmap, gfx, &s, scale);
            }
        }
        b"\"" => {
            let s = stack.pop().and_then(|o| if let Operand::Str(s) = o { Some(s) } else { None }).unwrap_or_default();
            let tw = pop_f(stack);
            let tc = pop_f(stack);
            gfx.current.text.word_space = tw;
            gfx.current.text.char_space = tc;
            gfx.text_next_line();
            draw_text_string(bitmap, gfx, &s, scale);
        }
        b"TJ" => {
            if let Some(Operand::Array(arr)) = stack.pop() {
                for item in arr {
                    match item {
                        Operand::Str(s) => draw_text_string(bitmap, gfx, &s, scale),
                        Operand::Int(n)  => {
                            // Kerning en milésimas de unidad de texto
                            let dx = -(n as f64) / 1000.0;
                            gfx.advance_text(dx);
                        }
                        Operand::Real(r) => {
                            let dx = -r / 1000.0;
                            gfx.advance_text(dx);
                        }
                        _ => {}
                    }
                }
            }
        }

        // ── XObject / Images (ignorados por seguridad) ─────────────────
        b"Do" => { stack.pop(); }

        // ── Inline images ──────────────────────────────────────────────
        b"BI" => {} // el parser skipeará hasta EI automáticamente (tokens)
        b"ID" => {} // inicio de datos inline — ignorar hasta EI
        b"EI" => {}

        // ── Ignorar operadores desconocidos ────────────────────────────
        b"<<" | b">>" => {} // dicts embebidos (ignorar)
        _ => {
            // Operador no soportado: limpiar stack para resincronizar
            stack.clear();
        }
    }
}

// ── Rasterización de paths ───────────────────────────────────────────────────

fn paint_fill(bitmap: &mut Bitmap, gfx: &GfxMachine) {
    if gfx.path.is_empty() { return; }
    let color = gfx.current.fill_color;

    // Convertir path a polígono(s) en espacio bitmap
    let mut poly: Vec<(i32, i32)> = Vec::new();

    for pt in &gfx.path {
        let (bx, by) = gfx.user_to_bitmap(pt.x, pt.y);
        match pt.kind {
            PathCmd::MoveTo | PathCmd::LineTo => {
                poly.push((math::round_i32(bx), math::round_i32(by)));
            }
            PathCmd::Close => {
                // Cerrar y dibujar subpath acumulado
                if !poly.is_empty() {
                    bitmap.fill_polygon(&poly, color);
                    poly.clear();
                }
            }
        }
    }
    if !poly.is_empty() {
        bitmap.fill_polygon(&poly, color);
    }
}

fn paint_stroke(bitmap: &mut Bitmap, gfx: &GfxMachine, _scale: f64) {
    if gfx.path.is_empty() { return; }
    let color  = gfx.current.stroke_color;
    let lw_pts = gfx.current.line_width;
    // Grosor en pixels: aplicar escala del CTM (aproximación: usar elemento a)
    let lw_px  = (lw_pts * gfx.current.ctm.a).abs().max(1.0);

    let mut prev: Option<(i32, i32)> = None;
    let mut subpath_start: Option<(i32, i32)> = None;

    for pt in &gfx.path {
        let (bx, by) = gfx.user_to_bitmap(pt.x, pt.y);
        let bxi = math::round_i32(bx);
        let byi = math::round_i32(by);

        match pt.kind {
            PathCmd::MoveTo => {
                prev = Some((bxi, byi));
                subpath_start = Some((bxi, byi));
            }
            PathCmd::LineTo => {
                if let Some((px, py)) = prev {
                    bitmap.draw_line(px, py, bxi, byi, lw_px, color);
                }
                prev = Some((bxi, byi));
            }
            PathCmd::Close => {
                if let (Some((px, py)), Some((sx, sy))) = (prev, subpath_start) {
                    bitmap.draw_line(px, py, sx, sy, lw_px, color);
                }
                prev = subpath_start;
            }
        }
    }
}

// ── Renderizado de texto ─────────────────────────────────────────────────────

fn draw_text_string(bitmap: &mut Bitmap, gfx: &mut GfxMachine, text: &[u8], scale: f64) {
    let render_mode = gfx.current.text.render_mode;
    if render_mode == 3 { return; } // invisible

    let fs        = gfx.current.text.font_size;
    let char_sp   = gfx.current.text.char_space;
    let word_sp   = gfx.current.text.word_space;

    // Escala final del glyph en pixels
    // El CTM ya incluye la escala page→bitmap.
    // La fuente bitmap es 8×8 pts; font_size escala los glyphs.
    // Tamaño del glyph en puntos PDF = fs * 1.0 (type3-like, unscaled)
    // Tamaño en pixels = fs * scale
    let glyph_px = (fs * scale).abs();
    let glyph_scale = math::round_i32((glyph_px / 8.0).max(1.0));

    let fill_color = gfx.current.fill_color;

    for &b in text {
        // Posición de texto en coordenadas de usuario
        let (tx, ty) = gfx.text_position();
        // Aplicar rise
        let ty = ty + gfx.current.text.rise;

        // Transformar a bitmap
        let (bx, by) = gfx.user_to_bitmap(tx, ty);
        // La fuente 8×8 tiene origen top-left; by ya es top-left tras CTM
        // Pero el CTM invierte y, así que by es la línea base en bitmap.
        // Subir por el alto del glyph para que quede sobre la baseline.
        let bx_i = math::round_i32(bx);
        let by_i = math::round_i32(by) - (8 * glyph_scale);

        if render_mode == 0 || render_mode == 2 {
            // fill
            font::draw_char(bitmap, b, bx_i, by_i, glyph_scale, fill_color);
        }
        if render_mode == 1 || render_mode == 2 {
            // stroke (usar stroke color)
            font::draw_char(bitmap, b, bx_i, by_i, glyph_scale, gfx.current.stroke_color);
        }

        // Avanzar: ancho del glyph en unidades de texto = 1.0 (fuente unitaria)
        // + char_space + word_space (si es espacio)
        let advance = 1.0 + char_sp / fs;
        let advance = if b == b' ' { advance + word_sp / fs } else { advance };
        gfx.advance_text(advance);
    }
}
