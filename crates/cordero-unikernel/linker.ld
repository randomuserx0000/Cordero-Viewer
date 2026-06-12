/* linker.ld — layout del unikernel en memoria guest
 *
 * El orchestrator carga este binario en KERNEL_BASE = 0x00100000 (1MB).
 * El entry point (_start) debe estar al inicio del segmento .text.
 *
 * Nota: LD no acepta underscores en literales numéricos.
 */

ENTRY(_start)

SECTIONS {
    /* Cargado en 1MB para evitar el área BIOS legacy (0x0 - 0xFFFFF) */
    . = 0x00100000;

    .text : {
        *(.text._start)   /* entry point primero */
        *(.text .text.*)
    }

    .rodata : {
        *(.rodata .rodata.*)
    }

    .data : {
        *(.data .data.*)
    }

    .bss : {
        _bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        _bss_end = .;
    }

    /* El heap viene después de las secciones estáticas.
     * Debe terminar antes de CONTROL_BLOCK_BASE = 0x03000000 (48 MB).
     * Con kernel image ~1 MB, 44 MB de heap dejan ~3 MB de margen.
     * Soporta bitmaps hasta ~3000×3000 RGBA (36 MB) — suficiente para
     * 300 DPI Letter/A4. FlateDecode necesita buffers temporales grandes. */
    _heap_start = .;
    . += 0x2C00000;  /* 44 MB de heap */
    _heap_end = .;

    /DISCARD/ : {
        *(.eh_frame)
        *(.note .note.*)
        *(.comment)
    }
}
