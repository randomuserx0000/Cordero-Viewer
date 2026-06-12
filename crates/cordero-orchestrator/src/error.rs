//! Errores del orchestrator.

use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum OrchestratorError {
    #[error("KVM error: {0}")]
    Kvm(String),

    #[error("Error de memoria guest: {0}")]
    Memory(String),

    #[error("No se pudo cargar el kernel del unikernel: {0}")]
    KernelLoad(String),

    #[error("Imagen del kernel demasiado grande: {0} bytes")]
    KernelTooLarge(usize),

    #[error("PDF demasiado grande: {0} bytes (máx 64MB)")]
    PdfTooLarge(usize),

    #[error("La VM excedió el timeout de {0:?}")]
    Timeout(Duration),

    #[error("La VM terminó con shutdown inesperado")]
    VmShutdown,

    #[error("La VM falló: status={status}, error_code={error_code}")]
    VmFailed { status: u32, error_code: u32 },

    #[error("VcpuExit inesperado: {0}")]
    UnexpectedExit(String),
}
