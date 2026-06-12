//! cordero-orchestrator: librería pública para uso desde cordero-display y otros clientes.

pub mod error;
pub mod vm;

use std::path::Path;
use std::time::Duration;

pub use error::OrchestratorError;
pub use vm::{run_vm, RenderResult};

/// Carga el PDF desde disco y ejecuta el unikernel en una VM KVM efímera.
///
/// Wrapper de conveniencia sobre `run_vm` para callers que trabajan con rutas.
///
/// `target_width` = ancho deseado en píxeles; `0` → DPI por defecto del renderer.
pub fn render_pdf(
    kernel_path:  &Path,
    pdf_path:     &Path,
    page:         u32,
    target_width: u32,
    timeout:      Duration,
) -> Result<RenderResult, OrchestratorError> {
    let pdf_bytes = std::fs::read(pdf_path)
        .map_err(|e| OrchestratorError::KernelLoad(e.to_string()))?;
    run_vm(kernel_path, &pdf_bytes, page, target_width, timeout)
}
