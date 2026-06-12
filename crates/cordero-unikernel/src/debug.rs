//! Salida de debug para el unikernel vía puerto 0xE9.
//!
//! El puerto 0xE9 es un estándar de facto en emuladores y VMs (QEMU, Bochs)
//! para redirigir bytes al stdout del host sin necesidad de driver serial.
//! El orchestrator captura este output en el VcpuExit::IoOut handler.

use core::arch::asm;

/// Escribe un byte al puerto 0xE9 (debug port).
#[inline(always)]
fn outb(port: u16, val: u8) {
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack));
    }
}

/// Imprime un slice de bytes al puerto de debug.
pub fn print(msg: &[u8]) {
    for &byte in msg {
        outb(0xe9, byte);
    }
}

/// Imprime un número u32 en decimal al puerto de debug.
pub fn print_u32(label: &[u8], val: u32) {
    print(label);
    print(b": ");
    let mut buf = [0u8; 10];
    let mut n = val;
    let mut i = 10;
    if n == 0 {
        print(b"0");
    } else {
        while n > 0 && i > 0 {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
        print(&buf[i..]);
    }
    print(b"\n");
}
