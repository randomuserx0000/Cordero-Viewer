//! cordero-display: visor de PDFs con sandboxing KVM.
//!
//! Cada página se renderiza dentro de una VM KVM efímera.
//! El proceso host solo recibe el bitmap RGBA resultante.
//!
//! Uso:
//!   cordero-display <unikernel.bin> <documento.pdf> [opciones]
//!
//! Opciones:
//!   -p, --page N       Página inicial (0-indexed, default 0)
//!   -w, --width PX     Ancho del bitmap en píxeles (default: 150 DPI)
//!   -d, --dpi DPI      Alternativa a --width: calcula ancho desde DPI
//!   -h, --help         Muestra esta ayuda
//!
//! Controles:
//!   → / n   — página siguiente
//!   ← / p   — página anterior
//!   q / Esc — salir

use std::path::PathBuf;
use std::time::Duration;

use minifb::{Key, KeyRepeat, Scale, ScaleMode, Window, WindowOptions};

use cordero_orchestrator::{render_pdf, OrchestratorError};

// Código de error VmError::PAGE_OUT_OF_RANGE (definido en cordero-shared)
const ERR_PAGE_OUT_OF_RANGE: u32 = 3;

// Ancho por defecto en puntos PDF de una página Letter/A4 (≈612-595 pts).
// Usado para convertir DPI → pixels cuando el usuario especifica --dpi.
const ASSUMED_PAGE_WIDTH_PTS: f64 = 612.0;

struct Args {
    kernel:       PathBuf,
    pdf:          PathBuf,
    page:         u32,
    target_width: u32,
}

fn main() {
    let args = parse_args().unwrap_or_else(|msg| {
        eprintln!("{}", msg);
        print_usage();
        std::process::exit(1);
    });

    let filename = args
        .pdf
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("documento.pdf")
        .to_string();

    let mut page = args.page;

    loop {
        eprintln!("[display] renderizando página {}...", page + 1);

        let result = match render_pdf(
            &args.kernel,
            &args.pdf,
            page,
            args.target_width,
            Duration::from_secs(30),
        ) {
            Ok(r) => r,

            Err(OrchestratorError::VmFailed { error_code, .. })
                if error_code == ERR_PAGE_OUT_OF_RANGE =>
            {
                if page > 0 {
                    eprintln!("[display] última página alcanzada, retrocediendo");
                    page = page.saturating_sub(1);
                    continue;
                }
                eprintln!("[display] el PDF no tiene páginas renderizables");
                std::process::exit(1);
            }

            Err(e) => {
                eprintln!("[display] error al renderizar: {}", e);
                std::process::exit(1);
            }
        };

        // Convertir bitmap RGBA → buffer u32 (formato 0x00RRGGBB de minifb)
        let buffer: Vec<u32> = result
            .bitmap
            .chunks_exact(4)
            .map(|c| ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32)
            .collect();

        let w = result.width as usize;
        let h = result.height as usize;

        let title = format!(
            "CorderoViewer  {}  p.{}  ({}×{}  {:.2}s)",
            filename,
            page + 1,
            w,
            h,
            result.elapsed.as_secs_f32()
        );

        // `Scale::FitScreen` + `ScaleMode::AspectRatioStretch` permite que la
        // ventana se adapte a pantallas de alta resolución sin deformar la
        // página: minifb muestrea el bitmap al tamaño de la ventana.
        let mut window = Window::new(
            &title,
            w,
            h,
            WindowOptions {
                resize: true,
                scale: Scale::FitScreen,
                scale_mode: ScaleMode::AspectRatioStretch,
                ..WindowOptions::default()
            },
        )
        .unwrap_or_else(|e| {
            eprintln!("[display] no se pudo crear ventana: {}", e);
            std::process::exit(1);
        });

        window.set_target_fps(20);

        let action = loop {
            if !window.is_open() {
                break Action::Quit;
            }

            window.update_with_buffer(&buffer, w, h).ok();

            if window.is_key_pressed(Key::Escape, KeyRepeat::No)
                || window.is_key_pressed(Key::Q, KeyRepeat::No)
            {
                break Action::Quit;
            }
            if window.is_key_pressed(Key::Right, KeyRepeat::No)
                || window.is_key_pressed(Key::N, KeyRepeat::No)
            {
                break Action::NextPage;
            }
            if window.is_key_pressed(Key::Left, KeyRepeat::No)
                || window.is_key_pressed(Key::P, KeyRepeat::No)
            {
                break Action::PrevPage;
            }
        };

        match action {
            Action::Quit     => return,
            Action::NextPage => page += 1,
            Action::PrevPage => page = page.saturating_sub(1),
        }
    }
}

enum Action { Quit, NextPage, PrevPage }

fn parse_args() -> Result<Args, String> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        std::process::exit(0);
    }

    let mut kernel: Option<PathBuf> = None;
    let mut pdf:    Option<PathBuf> = None;
    let mut page:   u32 = 0;
    let mut target_width: u32 = 0;
    let mut dpi:    Option<u32> = None;

    let mut i = 0;
    while i < raw.len() {
        let a = &raw[i];
        match a.as_str() {
            "-p" | "--page" => {
                i += 1;
                page = raw.get(i).ok_or("--page sin valor")?
                    .parse().map_err(|_| "--page no numérico".to_string())?;
            }
            "-w" | "--width" => {
                i += 1;
                target_width = raw.get(i).ok_or("--width sin valor")?
                    .parse().map_err(|_| "--width no numérico".to_string())?;
            }
            "-d" | "--dpi" => {
                i += 1;
                dpi = Some(raw.get(i).ok_or("--dpi sin valor")?
                    .parse().map_err(|_| "--dpi no numérico".to_string())?);
            }
            _ if a.starts_with('-') => {
                return Err(format!("opción desconocida: {}", a));
            }
            _ if kernel.is_none() => kernel = Some(PathBuf::from(a)),
            _ if pdf.is_none()    => pdf    = Some(PathBuf::from(a)),
            _ => return Err(format!("argumento extra: {}", a)),
        }
        i += 1;
    }

    let kernel = kernel.ok_or("falta <unikernel.bin>")?;
    let pdf    = pdf.ok_or("falta <documento.pdf>")?;

    // --dpi tiene prioridad sobre --width (si ambos se pasan)
    if let Some(d) = dpi {
        target_width = ((ASSUMED_PAGE_WIDTH_PTS * d as f64) / 72.0) as u32;
    }

    Ok(Args { kernel, pdf, page, target_width })
}

fn print_usage() {
    eprintln!("uso: cordero-display <unikernel.bin> <documento.pdf> [opciones]");
    eprintln!();
    eprintln!("opciones:");
    eprintln!("  -p, --page N     página inicial (default 0)");
    eprintln!("  -w, --width PX   ancho del bitmap en píxeles (default: 150 DPI)");
    eprintln!("  -d, --dpi DPI    alternativa a --width (asume página 612pt de ancho)");
    eprintln!("  -h, --help       esta ayuda");
    eprintln!();
    eprintln!("controles:");
    eprintln!("  → / n   página siguiente");
    eprintln!("  ← / p   página anterior");
    eprintln!("  q / Esc salir");
}
