//! Inicialización del heap para el unikernel.
//!
//! El heap está en la región definida por _heap_start/_heap_end en el linker script.

use crate::ALLOCATOR;

extern "C" {
    static _heap_start: u8;
    static _heap_end: u8;
}

/// Inicializa el allocator de heap global.
/// Debe llamarse una sola vez al inicio de kernel_main.
pub fn init() {
    unsafe {
        let start = &_heap_start as *const u8 as usize;
        let end   = &_heap_end   as *const u8 as usize;
        let size  = end - start;
        ALLOCATOR.lock().init(start as *mut u8, size);
    }
}
