//! Acceso directo a la memoria compartida host↔unikernel.
//!
//! El unikernel lee y escribe en GPAs fijas definidas en cordero-shared::layout.
//! No hay syscalls — son accesos directos a memoria física (desde el punto de vista guest).

use core::slice;
use cordero_shared::{layout, ControlBlock, VmStatus, VmError};

/// Lee el ControlBlock de la memoria compartida (GPA CONTROL_BLOCK_BASE).
pub fn read_control_block() -> ControlBlock {
    unsafe {
        let ptr = layout::CONTROL_BLOCK_BASE as *const ControlBlock;
        core::ptr::read_volatile(ptr)
    }
}

/// Escribe el ControlBlock actualizado en memoria compartida.
fn write_control_block(ctrl: &ControlBlock) {
    unsafe {
        let ptr = layout::CONTROL_BLOCK_BASE as *mut ControlBlock;
        core::ptr::write_volatile(ptr, *ctrl);
    }
}

/// Devuelve un slice inmutable sobre la región INPUT (PDF bytes).
pub fn input_slice(size: usize) -> &'static [u8] {
    unsafe {
        slice::from_raw_parts(layout::INPUT_BASE as *const u8, size)
    }
}

/// Devuelve un slice mutable sobre la región OUTPUT (bitmap).
pub fn output_slice(size: usize) -> &'static mut [u8] {
    unsafe {
        slice::from_raw_parts_mut(layout::OUTPUT_BASE as *mut u8, size)
    }
}

/// Actualiza el ControlBlock con resultado exitoso y status DONE.
pub fn write_done(width: u32, height: u32, bitmap_size: u32) {
    let mut ctrl = read_control_block();
    ctrl.status        = VmStatus::DONE;
    ctrl.bitmap_width  = width;
    ctrl.bitmap_height = height;
    ctrl.bitmap_size   = bitmap_size;
    ctrl.error_code    = VmError::NONE;
    write_control_block(&ctrl);
}

/// Actualiza el ControlBlock con error.
pub fn write_error(error_code: u32) {
    let mut ctrl = read_control_block();
    ctrl.status     = VmStatus::ERROR;
    ctrl.error_code = error_code;
    write_control_block(&ctrl);
}

/// Actualiza el status en el ControlBlock (para reportar progreso).
pub fn write_status(status: u32) {
    let mut ctrl = read_control_block();
    ctrl.status = status;
    write_control_block(&ctrl);
}
