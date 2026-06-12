//! Estado gráfico PDF (PDF spec §8.4).
//!
//! Implementa la pila de estados gráficos (q/Q),
//! la matriz de transformación actual (CTM),
//! colores, grosor de línea, y estado de texto.

use alloc::vec::Vec;
use crate::color::Color;

/// Matriz de transformación 2D [a b c d e f] (formato PDF).
/// Representa la transformación afín:
///   x' = a*x + c*y + e
///   y' = b*x + d*y + f
#[derive(Clone, Copy, Debug)]
pub struct Matrix {
    pub a: f64, pub b: f64,
    pub c: f64, pub d: f64,
    pub e: f64, pub f: f64,
}

impl Matrix {
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    /// Multiplica this × other (concatenación de transformaciones).
    pub fn concat(&self, o: &Matrix) -> Matrix {
        Matrix {
            a: self.a * o.a + self.b * o.c,
            b: self.a * o.b + self.b * o.d,
            c: self.c * o.a + self.d * o.c,
            d: self.c * o.b + self.d * o.d,
            e: self.e * o.a + self.f * o.c + o.e,
            f: self.e * o.b + self.f * o.d + o.f,
        }
    }

    /// Aplica la transformación a un punto (x, y).
    #[inline]
    pub fn transform(&self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y + self.e,
         self.b * x + self.d * y + self.f)
    }
}

/// Estado de texto (PDF spec §9.3).
#[derive(Clone, Debug)]
pub struct TextState {
    /// Matriz de texto (Tm).
    pub tm:         Matrix,
    /// Matriz de línea de texto (Tlm, usada por T*, ' y ").
    pub tlm:        Matrix,
    /// Tamaño de fuente en unidades de usuario.
    pub font_size:  f64,
    /// Nombre de la fuente actual (referencia en /Resources).
    pub font_name:  Vec<u8>,
    /// Espaciado entre caracteres (Tc).
    pub char_space: f64,
    /// Espaciado entre palabras (Tw).
    pub word_space: f64,
    /// Escala horizontal de texto en % (Th).
    pub h_scale:    f64,
    /// Espaciado entre líneas (Tl).
    pub leading:    f64,
    /// Modo de renderizado de texto (Tr): 0=fill, 1=stroke, 3=invisible.
    pub render_mode: u8,
    /// Desplazamiento vertical de texto (Ts).
    pub rise:       f64,
}

impl Default for TextState {
    fn default() -> Self {
        Self {
            tm:          Matrix::IDENTITY,
            tlm:         Matrix::IDENTITY,
            font_size:   12.0,
            font_name:   Vec::new(),
            char_space:  0.0,
            word_space:  0.0,
            h_scale:     100.0,
            leading:     0.0,
            render_mode: 0,
            rise:        0.0,
        }
    }
}

/// Un punto en el path actual.
#[derive(Clone, Copy, Debug)]
pub struct PathPoint {
    pub x: f64,
    pub y: f64,
    pub kind: PathCmd,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    MoveTo,
    LineTo,
    /// Inicio de nuevo subpath (después de h/closepath).
    Close,
}

/// Estado gráfico PDF completo (un frame de la pila).
#[derive(Clone, Debug)]
pub struct GraphicsState {
    /// Current Transformation Matrix.
    pub ctm:          Matrix,
    /// Color de relleno.
    pub fill_color:   Color,
    /// Color de trazo.
    pub stroke_color: Color,
    /// Grosor de línea en unidades de usuario.
    pub line_width:   f64,
    /// Miter limit.
    pub miter_limit:  f64,
    /// Estado de texto.
    pub text:         TextState,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self {
            ctm:          Matrix::IDENTITY,
            fill_color:   Color::BLACK,
            stroke_color: Color::BLACK,
            line_width:   1.0,
            miter_limit:  10.0,
            text:         TextState::default(),
        }
    }
}

/// Máquina de estado gráfico con pila save/restore.
pub struct GfxMachine {
    /// Estado actual.
    pub current: GraphicsState,
    /// Pila (q = push, Q = pop). Limitada a 32 niveles.
    stack: Vec<GraphicsState>,
    /// Path actual (borrado después de fill/stroke).
    pub path: Vec<PathPoint>,
    /// Posición actual del path.
    pub current_x: f64,
    pub current_y: f64,
    /// Posición del último moveto (para closepath).
    pub subpath_x: f64,
    pub subpath_y: f64,
}

impl GfxMachine {
    pub fn new() -> Self {
        Self {
            current:   GraphicsState::default(),
            stack:     Vec::new(),
            path:      Vec::new(),
            current_x: 0.0,
            current_y: 0.0,
            subpath_x: 0.0,
            subpath_y: 0.0,
        }
    }

    /// Inicializa el CTM con la escala de renderizado.
    /// `scale` = pixels / punto PDF. `page_height` en puntos PDF.
    pub fn init_ctm(&mut self, scale: f64, page_height: f64) {
        // Transforma de coordenadas PDF (origin bottom-left, y-up)
        // a coordenadas bitmap (origin top-left, y-down):
        //   x' = x * scale
        //   y' = (page_height - y) * scale
        // Equivale a: escala x=scale, espejo y, traslación en y
        self.current.ctm = Matrix {
            a:  scale, b: 0.0,
            c:  0.0,   d: -scale,
            e:  0.0,   f:  page_height * scale,
        };
    }

    /// q — guarda el estado actual.
    pub fn save(&mut self) {
        if self.stack.len() < 32 {
            self.stack.push(self.current.clone());
        }
    }

    /// Q — restaura el estado guardado.
    pub fn restore(&mut self) {
        if let Some(s) = self.stack.pop() {
            self.current = s;
        }
    }

    /// cm — concatena matriz al CTM.
    pub fn concat_ctm(&mut self, m: Matrix) {
        self.current.ctm = self.current.ctm.concat(&m);
    }

    // ── Path construction ───────────────────────────────────────────────

    pub fn move_to(&mut self, x: f64, y: f64) {
        self.path.push(PathPoint { x, y, kind: PathCmd::MoveTo });
        self.current_x = x;
        self.current_y = y;
        self.subpath_x = x;
        self.subpath_y = y;
    }

    pub fn line_to(&mut self, x: f64, y: f64) {
        self.path.push(PathPoint { x, y, kind: PathCmd::LineTo });
        self.current_x = x;
        self.current_y = y;
    }

    /// re — rectángulo como subpath.
    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        self.move_to(x, y);
        self.line_to(x + w, y);
        self.line_to(x + w, y + h);
        self.line_to(x, y + h);
        self.close_path();
    }

    /// h — cierra el subpath actual.
    pub fn close_path(&mut self) {
        let (sx, sy) = (self.subpath_x, self.subpath_y);
        self.path.push(PathPoint { x: sx, y: sy, kind: PathCmd::Close });
        self.current_x = sx;
        self.current_y = sy;
    }

    /// Borra el path actual (después de fill/stroke/n).
    pub fn clear_path(&mut self) {
        self.path.clear();
        self.current_x = 0.0;
        self.current_y = 0.0;
    }

    // ── Color operators ─────────────────────────────────────────────────

    /// g — gray fill.
    pub fn set_fill_gray(&mut self, v: f64) {
        self.current.fill_color = Color::gray(v);
    }

    /// G — gray stroke.
    pub fn set_stroke_gray(&mut self, v: f64) {
        self.current.stroke_color = Color::gray(v);
    }

    /// rg — RGB fill.
    pub fn set_fill_rgb(&mut self, r: f64, g: f64, b: f64) {
        self.current.fill_color = Color::rgb(r, g, b);
    }

    /// RG — RGB stroke.
    pub fn set_stroke_rgb(&mut self, r: f64, g: f64, b: f64) {
        self.current.stroke_color = Color::rgb(r, g, b);
    }

    /// k — CMYK fill.
    pub fn set_fill_cmyk(&mut self, c: f64, m: f64, y: f64, k: f64) {
        self.current.fill_color = Color::cmyk(c, m, y, k);
    }

    /// K — CMYK stroke.
    pub fn set_stroke_cmyk(&mut self, c: f64, m: f64, y: f64, k: f64) {
        self.current.stroke_color = Color::cmyk(c, m, y, k);
    }

    // ── Line width ───────────────────────────────────────────────────────

    pub fn set_line_width(&mut self, w: f64) {
        self.current.line_width = w.max(0.0);
    }

    // ── Texto ────────────────────────────────────────────────────────────

    /// BT — Begin Text: resetea matrices de texto.
    pub fn begin_text(&mut self) {
        self.current.text.tm  = Matrix::IDENTITY;
        self.current.text.tlm = Matrix::IDENTITY;
    }

    /// Td — mueve al inicio de la siguiente línea.
    pub fn text_move(&mut self, tx: f64, ty: f64) {
        let tlm = Matrix {
            a: 1.0, b: 0.0,
            c: 0.0, d: 1.0,
            e: tx,  f: ty,
        };
        self.current.text.tlm = tlm.concat(&self.current.text.tlm);
        self.current.text.tm  = self.current.text.tlm;
    }

    /// Tm — set text matrix and line matrix.
    pub fn set_text_matrix(&mut self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) {
        let m = Matrix { a, b, c, d, e, f };
        self.current.text.tm  = m;
        self.current.text.tlm = m;
    }

    /// T* — move to start of next line using leading.
    pub fn text_next_line(&mut self) {
        let leading = self.current.text.leading;
        self.text_move(0.0, -leading);
    }

    /// Tf — set font and size.
    pub fn set_font(&mut self, name: &[u8], size: f64) {
        self.current.text.font_name.clear();
        self.current.text.font_name.extend_from_slice(name);
        self.current.text.font_size = size;
    }

    /// Avanza el texto horizontalmente en unidades de texto.
    /// Llamado internamente al dibujar cada carácter.
    pub fn advance_text(&mut self, width_in_units: f64) {
        let fs = self.current.text.font_size;
        let hs = self.current.text.h_scale / 100.0;
        let dx = width_in_units * fs * hs;
        let m = Matrix { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: dx, f: 0.0 };
        self.current.text.tm = m.concat(&self.current.text.tm);
    }

    /// Retorna la posición actual del texto en coordenadas de usuario.
    pub fn text_position(&self) -> (f64, f64) {
        (self.current.text.tm.e, self.current.text.tm.f)
    }

    /// Aplica CTM a un punto en coordenadas de usuario → coordenadas bitmap (f64).
    #[inline]
    pub fn user_to_bitmap(&self, x: f64, y: f64) -> (f64, f64) {
        self.current.ctm.transform(x, y)
    }
}
