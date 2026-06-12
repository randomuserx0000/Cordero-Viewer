//! cordero-unikernel: entry point del unikernel.
//!
//! Este código corre en Ring 0 dentro de una VM KVM efímera.
//! No hay sistema operativo debajo — solo hardware virtualizado.
//!
//! Flujo:
//!   1. _start (asm): configura stack y llama a kernel_main
//!   2. kernel_main: inicializa heap, lee ControlBlock, procesa PDF
//!   3. Al terminar: escribe resultado en ControlBlock y ejecuta HLT

#![no_std]
#![no_main]

mod allocator;
mod debug;
mod memory;

use core::panic::PanicInfo;
use linked_list_allocator::LockedHeap;

use cordero_shared::{layout, VmError, VmStatus};
use cordero_parser::{Document, Limits};
use cordero_renderer::render_page;

// Allocator global para el unikernel
#[global_allocator]
static ALLOCATOR: LockedHeap = LockedHeap::empty();

/// Entry point en ensamblador.
///
/// El orchestrator configura el vCPU directamente en Long Mode (64-bit)
/// antes de arrancar la VM. Este stub ya corre en 64-bit.
///
/// Responsabilidades:
///   1. Establecer el stack pointer (el orchestrator lo puso, pero lo reforzamos)
///   2. Llamar a kernel_main
///   3. Si kernel_main retorna (no debería), HLT en bucle
///
/// La sección .bss ya está a cero — la memoria guest se inicializa a 0.
#[unsafe(naked)]
#[no_mangle]
#[link_section = ".text._start"]
unsafe extern "C" fn _start() -> ! {
    core::arch::naked_asm!(
        // Asegurar stack alineado a 16 bytes (ABI x86_64)
        "mov rsp, {stack_top}",
        "and rsp, -16",

        // Llamar a kernel_main
        "call {kernel_main}",

        // HLT en bucle — no debería llegar aquí
        "0:",
        "hlt",
        "jmp 0b",

        stack_top   = const 0x0008_0000u64,  // layout::STACK_TOP
        kernel_main = sym kernel_main,
    )
}

/// Punto de entrada de Rust del unikernel.
///
/// Esta función inicializa el heap, lee el ControlBlock de la memoria
/// compartida, procesa el PDF y escribe el resultado.
#[no_mangle]
extern "C" fn kernel_main() {
    // Inicializar heap
    allocator::init();

    debug::print(b"[unikernel] boot ok\n");

    // Leer ControlBlock de memoria compartida
    let ctrl = memory::read_control_block();

    debug::print(b"[unikernel] ControlBlock leido\n");

    // Validar tamaño del PDF
    if ctrl.pdf_size == 0 || ctrl.pdf_size as usize > layout::INPUT_MAX_SIZE {
        memory::write_error(VmError::PDF_TOO_LARGE);
        halt();
    }

    // En Sprint 1: solo verificamos que podemos leer el PDF y escribir de vuelta.
    // El parser real se implementa en Sprint 3.
    let pdf_slice = memory::input_slice(ctrl.pdf_size as usize);

    // ── Parsear el PDF con el parser real ────────────────────────────────────
    debug::print(b"[unikernel] parseando PDF...\n");

    let limits = Limits::secure();
    let doc = match Document::open(pdf_slice, &limits) {
        Ok(d)  => d,
        Err(e) => {
            debug::print(b"[unikernel] error parseando PDF\n");
            memory::write_error(VmError::PDF_INVALID);
            halt();
        }
    };

    let page_count = match doc.page_count() {
        Ok(n)  => n,
        Err(_) => {
            memory::write_error(VmError::PDF_INVALID);
            halt();
        }
    };

    debug::print(b"[unikernel] paginas: ");
    debug::print_u32(b"", page_count);

    let page_idx = ctrl.page_number;
    if page_idx >= page_count {
        memory::write_error(VmError::PAGE_OUT_OF_RANGE);
        halt();
    }

    // ── Renderizar la página con el renderer real ────────────────────────────
    debug::print(b"[unikernel] renderizando pagina...\n");
    memory::write_status(VmStatus::RENDERING);

    let bitmap = match render_page(&doc, page_idx, ctrl.target_width, &limits) {
        Ok(b)  => b,
        Err(_) => {
            debug::print(b"[unikernel] render_page fallo\n");
            memory::write_error(VmError::RENDER_FAILED);
            halt();
        }
    };

    let bitmap_size = bitmap.data.len();

    debug::print_u32(b"[unikernel] bitmap w", bitmap.width);
    debug::print_u32(b"[unikernel] bitmap h", bitmap.height);

    if bitmap_size > layout::OUTPUT_MAX_SIZE {
        memory::write_error(VmError::RENDER_FAILED);
        halt();
    }

    // Copiar bitmap a la región OUTPUT de memoria compartida
    let output = memory::output_slice(bitmap_size);
    output.copy_from_slice(&bitmap.data);

    memory::write_done(bitmap.width, bitmap.height, bitmap_size as u32);

    debug::print(b"[unikernel] done, halting\n");

    halt();
}

/// Detiene el vCPU. El orchestrator detecta VcpuExit::Hlt y lee los resultados.
fn halt() -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nomem, nostack)) };
    }
}

/// Handler de panic: escribe estado de error y hace HLT.
/// En un unikernel no hay unwinding ni mensajes de error de std.
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    memory::write_error(VmError::RENDER_FAILED);
    halt();
}
