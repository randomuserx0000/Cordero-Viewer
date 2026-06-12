//! cordero-orchestrator: punto de entrada del visor.
//!
//! Recibe un PDF, crea una VM KVM efímera con el unikernel,
//! obtiene el bitmap renderizado, y lo muestra.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use cordero_orchestrator::render_pdf;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.len() < 3 {
        eprintln!("uso: cordero-orchestrator <unikernel.bin> <documento.pdf> [pagina] [output.ppm] [target_width]");
        std::process::exit(1);
    }

    let kernel_path      = PathBuf::from(&args[1]);
    let pdf_path         = PathBuf::from(&args[2]);
    let page: u32        = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
    let out_ppm          = args.get(4).map(PathBuf::from);
    let target_width: u32 = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(0);

    println!(
        "[orchestrator] renderizando {} página {}",
        pdf_path.display(),
        page
    );

    match render_pdf(&kernel_path, &pdf_path, page, target_width, Duration::from_secs(30)) {
        Ok(result) => {
            println!(
                "[ok] página {} renderizada: {}x{} px, {} bytes, {:.2}s",
                page,
                result.width,
                result.height,
                result.bitmap.len(),
                result.elapsed.as_secs_f32()
            );

            if let Some(path) = out_ppm {
                if let Err(e) = save_ppm(&path, &result.bitmap, result.width, result.height) {
                    eprintln!("[error] no se pudo guardar PPM: {}", e);
                    std::process::exit(1);
                }
                println!("[ok] bitmap guardado en {}", path.display());
            }
        }
        Err(e) => {
            eprintln!("[error] {}", e);
            std::process::exit(1);
        }
    }
}

/// Guarda un bitmap RGBA como PPM (P6, RGB sin alpha).
fn save_ppm(path: &std::path::Path, rgba: &[u8], w: u32, h: u32) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    write!(f, "P6\n{} {}\n255\n", w, h)?;
    for chunk in rgba.chunks_exact(4) {
        f.write_all(&chunk[..3])?;
    }
    Ok(())
}
