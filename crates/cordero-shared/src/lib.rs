//! cordero-shared: tipos compartidos entre host (orchestrator) y guest (unikernel).
//! Debe compilar en no_std para el unikernel.

#![cfg_attr(not(feature = "std"), no_std)]

/// Layout del espacio de memoria guest (GPA = Guest Physical Address).
///
/// El orchestrator mapea estas regiones al crear la VM.
/// El unikernel las lee directamente como punteros de memoria.
pub mod layout {
    /// Dirección base donde se carga la imagen del unikernel.
    pub const KERNEL_BASE: u64 = 0x0010_0000; // 1 MB — evita BIOS legacy

    /// Tamaño máximo de la imagen ELF del unikernel.
    pub const KERNEL_MAX_SIZE: usize = 16 * 1024 * 1024;

    /// Stack del unikernel (crece hacia abajo desde aquí).
    pub const STACK_TOP: u64 = 0x0008_0000; // 512 KB

    /// Bloque de control compartido. Colocado a 48 MB para dar al kernel
    /// una región amplia (47 MB) donde instalar su heap — necesario para
    /// renderizar bitmaps de alta resolución (hasta ~300 DPI Letter = 33 MB).
    pub const CONTROL_BLOCK_BASE: u64 = 0x0300_0000; // 48 MB
    pub const CONTROL_BLOCK_SIZE: usize = 64;

    /// Región de entrada: el orchestrator copia el PDF aquí.
    pub const INPUT_BASE: u64 = 0x0310_0000; // 49 MB
    pub const INPUT_MAX_SIZE: usize = 64 * 1024 * 1024; // 64 MB

    /// Región de salida: el unikernel escribe el bitmap renderizado aquí.
    /// 128 MB admite bitmaps hasta ~5700×5700 RGBA (≈400 DPI A3).
    pub const OUTPUT_BASE: u64 = 0x0710_0000; // 113 MB
    pub const OUTPUT_MAX_SIZE: usize = 128 * 1024 * 1024; // 128 MB

    /// Memoria total de la VM: 241 MB usados + 15 MB margen = 256 MB.
    pub const VM_MEMORY_SIZE: usize = 256 * 1024 * 1024;
}

/// Bloque de control en memoria compartida.
///
/// Layout en memoria (little-endian, offsets desde CONTROL_BLOCK_BASE):
/// ```text
/// 0x00  u32  pdf_size       — tamaño del PDF en INPUT
/// 0x04  u32  page_number    — página a renderizar (0-indexed)
/// 0x08  u32  target_width   — ancho deseado en píxeles
/// 0x0C  u32  target_height  — alto deseado en píxeles
/// 0x10  u32  status         — VmStatus (escrito por el unikernel)
/// 0x14  u32  bitmap_width   — ancho real del bitmap producido
/// 0x18  u32  bitmap_height  — alto real del bitmap producido
/// 0x1C  u32  bitmap_size    — bytes escritos en OUTPUT
/// 0x20  u32  error_code     — ErrorCode si status == Error
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ControlBlock {
    /// Tamaño en bytes del PDF copiado a INPUT_BASE.
    pub pdf_size: u32,
    /// Número de página a renderizar (0-indexed).
    pub page_number: u32,
    /// Ancho deseado del bitmap de salida (0 = automático).
    pub target_width: u32,
    /// Alto deseado del bitmap de salida (0 = automático).
    pub target_height: u32,
    /// Estado de la VM — el unikernel actualiza este campo.
    pub status: u32,
    /// Ancho real del bitmap producido.
    pub bitmap_width: u32,
    /// Alto real del bitmap producido.
    pub bitmap_height: u32,
    /// Tamaño en bytes del bitmap en OUTPUT_BASE.
    pub bitmap_size: u32,
    /// Código de error si status == VmStatus::Error.
    pub error_code: u32,
    /// Padding para alineación.
    _reserved: [u32; 7],
}

impl ControlBlock {
    pub const fn new(pdf_size: u32, page_number: u32) -> Self {
        Self {
            pdf_size,
            page_number,
            target_width: 0,
            target_height: 0,
            status: VmStatus::BOOTING,
            bitmap_width: 0,
            bitmap_height: 0,
            bitmap_size: 0,
            error_code: 0,
            _reserved: [0u32; 7],
        }
    }
}

/// Estados del ciclo de vida de la VM (escritos por el unikernel en status).
pub struct VmStatus;

impl VmStatus {
    pub const BOOTING: u32 = 0;
    pub const PARSING: u32 = 1;
    pub const RENDERING: u32 = 2;
    pub const DONE: u32 = 3;
    pub const ERROR: u32 = 4;
}

/// Códigos de error del unikernel.
pub struct VmError;

impl VmError {
    pub const NONE: u32 = 0;
    pub const PDF_TOO_LARGE: u32 = 1;
    pub const PDF_INVALID: u32 = 2;
    pub const PAGE_OUT_OF_RANGE: u32 = 3;
    pub const RENDER_FAILED: u32 = 4;
    pub const RESOURCE_LIMIT: u32 = 5;
}

/// Formato del bitmap de salida: RGBA, 8 bits por canal.
pub struct BitmapFormat;

impl BitmapFormat {
    /// Bytes por píxel.
    pub const BPP: usize = 4;

    /// Calcula el tamaño en bytes de un bitmap.
    pub const fn size(width: u32, height: u32) -> usize {
        width as usize * height as usize * Self::BPP
    }
}
