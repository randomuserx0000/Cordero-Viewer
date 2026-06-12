//! Ciclo de vida de una VM KVM para el unikernel.
//!
//! Cada operación sobre un PDF crea una VM nueva, la ejecuta hasta HLT,
//! y la destruye completamente. No hay estado persistente.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use kvm_ioctls::{Kvm, VmFd, VcpuFd, VcpuExit};
use kvm_bindings::{
    kvm_userspace_memory_region,
    kvm_segment,
};
use vm_memory::{GuestAddress, GuestMemoryMmap, GuestMemory, Bytes};

use cordero_shared::{layout, ControlBlock, VmStatus};

use crate::error::OrchestratorError;

// Direcciones de estructuras de sistema en memoria guest
const PML4_ADDR: u64 = 0x9000;
const PDPT_ADDR: u64 = 0xa000;
const GDT_ADDR:  u64 = 0x5000; // Global Descriptor Table
const TSS_ADDR:  u64 = 0x6000; // Task State Segment

// EFER bits (Extended Feature Enable Register)
const EFER_LME: u64 = 1 << 8;  // Long Mode Enable
const EFER_LMA: u64 = 1 << 10; // Long Mode Active
const EFER_NXE: u64 = 1 << 11; // No-Execute Enable

/// Resultado de ejecutar la VM sobre una página PDF.
pub struct RenderResult {
    pub bitmap:  Vec<u8>,
    pub width:   u32,
    pub height:  u32,
    pub elapsed: Duration,
}

/// Ejecuta el unikernel en una VM KVM efímera.
///
/// `target_width` = ancho objetivo en píxeles; `0` deja al renderer elegir
/// un DPI razonable (150 DPI por defecto).
pub fn run_vm(
    kernel_path:  &Path,
    pdf_bytes:    &[u8],
    page:         u32,
    target_width: u32,
    timeout:      Duration,
) -> Result<RenderResult, OrchestratorError> {
    if pdf_bytes.len() > layout::INPUT_MAX_SIZE {
        return Err(OrchestratorError::PdfTooLarge(pdf_bytes.len()));
    }

    let kernel_bytes = fs::read(kernel_path)
        .map_err(|e| OrchestratorError::KernelLoad(e.to_string()))?;

    if kernel_bytes.len() > layout::KERNEL_MAX_SIZE {
        return Err(OrchestratorError::KernelTooLarge(kernel_bytes.len()));
    }

    // Extraer entry point del ELF
    let entry_point = elf_entry_point(&kernel_bytes)
        .ok_or_else(|| OrchestratorError::KernelLoad("ELF inválido".into()))?;

    eprintln!("[orchestrator] entry point ELF: 0x{:x}", entry_point);

    let start = Instant::now();

    let kvm = Kvm::new().map_err(|e| OrchestratorError::Kvm(e.to_string()))?;

    if kvm.get_api_version() != 12 {
        return Err(OrchestratorError::Kvm("KVM API version inesperada".into()));
    }

    let vm = kvm.create_vm().map_err(|e| OrchestratorError::Kvm(e.to_string()))?;

    let guest_mem = create_guest_memory(&vm)?;

    // Cargar segmentos del ELF en sus GPAs correctas
    load_elf_segments(&kernel_bytes, &guest_mem)?;

    // Copiar PDF a INPUT_BASE
    guest_mem
        .write_slice(pdf_bytes, GuestAddress(layout::INPUT_BASE))
        .map_err(|e| OrchestratorError::Memory(e.to_string()))?;

    // Escribir ControlBlock
    let mut ctrl = ControlBlock::new(pdf_bytes.len() as u32, page);
    ctrl.target_width = target_width;
    let ctrl_bytes = unsafe {
        std::slice::from_raw_parts(
            &ctrl as *const ControlBlock as *const u8,
            std::mem::size_of::<ControlBlock>(),
        )
    };
    guest_mem
        .write_slice(ctrl_bytes, GuestAddress(layout::CONTROL_BLOCK_BASE))
        .map_err(|e| OrchestratorError::Memory(e.to_string()))?;

    // Configurar tablas de sistema (page tables + GDT)
    setup_system_tables(&guest_mem)?;

    // Crear vCPU y configurar long mode
    let mut vcpu = vm.create_vcpu(0).map_err(|e| OrchestratorError::Kvm(e.to_string()))?;
    setup_cpuid(&kvm, &vcpu)?;
    setup_long_mode(&vcpu, entry_point)?;

    // Ejecutar vCPU
    run_vcpu_loop(&mut vcpu, timeout, start)?;

    // Leer resultado
    let mut ctrl_out = [0u8; std::mem::size_of::<ControlBlock>()];
    guest_mem
        .read_slice(&mut ctrl_out, GuestAddress(layout::CONTROL_BLOCK_BASE))
        .map_err(|e| OrchestratorError::Memory(e.to_string()))?;

    let ctrl_result: ControlBlock = unsafe {
        std::ptr::read(ctrl_out.as_ptr() as *const ControlBlock)
    };

    if ctrl_result.status != VmStatus::DONE {
        return Err(OrchestratorError::VmFailed {
            status: ctrl_result.status,
            error_code: ctrl_result.error_code,
        });
    }

    let bitmap_size = ctrl_result.bitmap_size as usize;
    if bitmap_size > layout::OUTPUT_MAX_SIZE {
        return Err(OrchestratorError::Memory(
            format!("bitmap_size demasiado grande: {}", bitmap_size)
        ));
    }

    let mut bitmap = vec![0u8; bitmap_size];
    guest_mem
        .read_slice(&mut bitmap, GuestAddress(layout::OUTPUT_BASE))
        .map_err(|e| OrchestratorError::Memory(e.to_string()))?;

    Ok(RenderResult {
        bitmap,
        width:   ctrl_result.bitmap_width,
        height:  ctrl_result.bitmap_height,
        elapsed: start.elapsed(),
    })
}

// ── Helpers ──────────────────────────────────────────────────────────────────

/// Extrae el entry point (e_entry) de un ELF de 64-bit.
fn elf_entry_point(elf: &[u8]) -> Option<u64> {
    if elf.len() < 64 { return None; }
    if &elf[0..4] != b"\x7fELF" { return None; }
    if elf[4] != 2 { return None; } // EI_CLASS = ELFCLASS64
    // e_entry está en offset 24, 8 bytes, little-endian
    let entry = u64::from_le_bytes(elf[24..32].try_into().ok()?);
    Some(entry)
}

/// Crea la región de memoria guest y la registra en KVM.
fn create_guest_memory(vm: &VmFd) -> Result<GuestMemoryMmap, OrchestratorError> {
    let guest_mem = GuestMemoryMmap::from_ranges(&[
        (GuestAddress(0), layout::VM_MEMORY_SIZE),
    ]).map_err(|e| OrchestratorError::Memory(e.to_string()))?;

    let host_addr = guest_mem
        .get_host_address(GuestAddress(0))
        .map_err(|e| OrchestratorError::Memory(e.to_string()))?;

    unsafe {
        vm.set_user_memory_region(kvm_userspace_memory_region {
            slot: 0,
            flags: 0,
            guest_phys_addr: 0,
            memory_size: layout::VM_MEMORY_SIZE as u64,
            userspace_addr: host_addr as u64,
        }).map_err(|e| OrchestratorError::Kvm(e.to_string()))?;
    }

    Ok(guest_mem)
}

/// Carga los segmentos PT_LOAD del ELF en la GPA correcta.
fn load_elf_segments(elf: &[u8], mem: &GuestMemoryMmap) -> Result<(), OrchestratorError> {
    if elf.len() < 64 { return Err(OrchestratorError::KernelLoad("ELF demasiado corto".into())); }

    let e_phoff    = u64::from_le_bytes(elf[32..40].try_into().unwrap()) as usize;
    let e_phentsize= u16::from_le_bytes(elf[54..56].try_into().unwrap()) as usize;
    let e_phnum    = u16::from_le_bytes(elf[56..58].try_into().unwrap()) as usize;

    for i in 0..e_phnum {
        let ph_off = e_phoff + i * e_phentsize;
        if ph_off + e_phentsize > elf.len() { break; }

        let p_type   = u32::from_le_bytes(elf[ph_off..ph_off+4].try_into().unwrap());
        if p_type != 1 { continue; } // PT_LOAD = 1

        let p_offset = u64::from_le_bytes(elf[ph_off+8 ..ph_off+16].try_into().unwrap()) as usize;
        let p_paddr  = u64::from_le_bytes(elf[ph_off+24..ph_off+32].try_into().unwrap());
        let p_filesz = u64::from_le_bytes(elf[ph_off+32..ph_off+40].try_into().unwrap()) as usize;

        if p_filesz == 0 { continue; }

        let segment = elf.get(p_offset..p_offset + p_filesz)
            .ok_or_else(|| OrchestratorError::KernelLoad("segmento ELF fuera de rango".into()))?;

        eprintln!("[orchestrator] cargando segmento ELF en GPA 0x{:x} ({} bytes)", p_paddr, p_filesz);

        mem.write_slice(segment, GuestAddress(p_paddr))
            .map_err(|e| OrchestratorError::Memory(e.to_string()))?;
    }

    Ok(())
}

/// Escribe page tables de identidad y GDT en la memoria guest.
fn setup_system_tables(mem: &GuestMemoryMmap) -> Result<(), OrchestratorError> {
    // ── Page tables: identidad 0-4GB con páginas de 1GB ─────────────────────
    // PML4[0] → PDPT
    mem.write_obj(PDPT_ADDR | 0x3u64, GuestAddress(PML4_ADDR))
        .map_err(|e| OrchestratorError::Memory(e.to_string()))?;

    // PDPT[0..3]: 4 huge pages de 1GB (P | RW | PS)
    for i in 0u64..4 {
        mem.write_obj((i << 30) | 0x83u64, GuestAddress(PDPT_ADDR + i * 8))
            .map_err(|e| OrchestratorError::Memory(e.to_string()))?;
    }

    // ── GDT ──────────────────────────────────────────────────────────────────
    // Descriptor format (little-endian u64):
    //   [63:56] base[31:24]   [55:52] G|D/B|L|AVL
    //   [51:48] limit[19:16]  [47:40] P|DPL|S|type
    //   [39:32] base[23:16]   [31:16] base[15:0]
    //   [15:0]  limit[15:0]

    let gdt: [u64; 5] = [
        0x0000_0000_0000_0000, // [0] NULL
        0x00AF_9A00_0000_FFFF, // [1] Code64: G=1,L=1,P=1,type=0xA, sel=0x08
        0x00CF_9200_0000_FFFF, // [2] Data64: G=1,D=1,P=1,type=0x2, sel=0x10
        // [3] TSS64 low 8 bytes: base=TSS_ADDR, limit=0x67, type=11 (Busy 64-bit TSS)
        make_tss_descriptor_low(TSS_ADDR, 0x67),
        // [4] TSS64 high 8 bytes: base[63:32] = 0
        0x0000_0000_0000_0000,
    ];

    for (i, &entry) in gdt.iter().enumerate() {
        mem.write_obj(entry, GuestAddress(GDT_ADDR + i as u64 * 8))
            .map_err(|e| OrchestratorError::Memory(e.to_string()))?;
    }

    Ok(())
}

/// Construye los 8 bytes bajos de un descriptor TSS de 64-bit.
fn make_tss_descriptor_low(base: u64, limit: u32) -> u64 {
    let base_lo  = (base & 0xFFFF) as u64;
    let base_mid = ((base >> 16) & 0xFF) as u64;
    let base_hi  = ((base >> 24) & 0xFF) as u64;
    let lim_lo   = (limit & 0xFFFF) as u64;
    let lim_hi   = ((limit >> 16) & 0xF) as u64;
    let access   = 0x8bu64; // P=1, DPL=0, S=0, type=11 (Busy 64-bit TSS)

    (base_hi  << 56) |
    (lim_hi   << 48) |
    (access   << 40) |
    (base_mid << 32) |
    (base_lo  << 16) |
    lim_lo
}

/// Configura CPUID en el vCPU con los valores soportados por KVM.
fn setup_cpuid(kvm: &Kvm, vcpu: &VcpuFd) -> Result<(), OrchestratorError> {
    let mut cpuid = kvm.get_supported_cpuid(kvm_bindings::KVM_MAX_CPUID_ENTRIES)
        .map_err(|e| OrchestratorError::Kvm(e.to_string()))?;

    vcpu.set_cpuid2(&cpuid)
        .map_err(|e| OrchestratorError::Kvm(e.to_string()))?;

    Ok(())
}

/// Configura el vCPU en Long Mode (64-bit) con mapa de identidad.
///
/// KVM valida el campo `sregs.efer` directamente — EFER_LMA debe estar
/// presente cuando CR0.PG=1 y CR4.PAE=1 y EFER_LME=1.
fn setup_long_mode(vcpu: &VcpuFd, entry_point: u64) -> Result<(), OrchestratorError> {
    let mut sregs = vcpu.get_sregs()
        .map_err(|e| OrchestratorError::Kvm(format!("get_sregs: {}", e)))?;

    // ── Segmento de código 64-bit ────────────────────────────────────────────
    sregs.cs = kvm_segment {
        base: 0, limit: 0xffff_ffff, selector: 0x08,
        type_: 0xb, // ejecutable, leíble, accedido
        present: 1, dpl: 0, db: 0, s: 1,
        l: 1,       // 64-bit code
        g: 1, avl: 0, unusable: 0, padding: 0,
    };

    // ── Segmento de datos plano ──────────────────────────────────────────────
    let ds = kvm_segment {
        base: 0, limit: 0xffff_ffff, selector: 0x10,
        type_: 0x3, // leíble, escribible, accedido
        present: 1, dpl: 0, db: 1, s: 1,
        l: 0, g: 1, avl: 0, unusable: 0, padding: 0,
    };
    sregs.ds = ds;
    sregs.es = ds;
    sregs.fs = ds;
    sregs.gs = ds;
    sregs.ss = ds;

    // ── Task State Segment (requerido por long mode) ─────────────────────────
    // KVM valida que TR.type == 3 (Busy 32-bit TSS) o 11 (Busy 64-bit TSS).
    // type=9 (Available) es rechazado por kvm_valid_sregs.
    sregs.tr = kvm_segment {
        base: TSS_ADDR, limit: 0x67, selector: 0x18,
        type_: 0xb,  // Busy 64-bit TSS (requerido por KVM)
        present: 1, dpl: 0, db: 0, s: 0,
        l: 0, g: 0, avl: 0, unusable: 0, padding: 0,
    };

    // ── LDT: no usado, marcado como unusable ─────────────────────────────────
    sregs.ldt = kvm_segment {
        unusable: 1,
        ..Default::default()
    };

    // ── GDT ──────────────────────────────────────────────────────────────────
    sregs.gdt.base  = GDT_ADDR;
    sregs.gdt.limit = 5 * 8 - 1; // 5 descriptores × 8 bytes

    // ── IDT vacía (no hay interrupciones en el unikernel) ────────────────────
    sregs.idt.base  = 0;
    sregs.idt.limit = 0;

    // ── CR0: PE + ET + PG ────────────────────────────────────────────────────
    sregs.cr0 = 0x8000_0031; // PG | NE | ET | MP | PE

    // ── CR3: PML4 ────────────────────────────────────────────────────────────
    sregs.cr3 = PML4_ADDR;

    // ── CR4: PAE + PSE ───────────────────────────────────────────────────────
    sregs.cr4 = 0x30; // PAE (bit5) | PSE (bit4)

    // ── EFER: LME + LMA + NXE ────────────────────────────────────────────────
    // KVM valida sregs.efer directamente — LMA debe ser 1 cuando PG=1
    sregs.efer = EFER_LME | EFER_LMA | EFER_NXE;

    vcpu.set_sregs(&sregs)
        .map_err(|e| OrchestratorError::Kvm(format!("set_sregs: {}", e)))?;

    eprintln!("[orchestrator] sregs OK — long mode activo");

    // ── Registros generales ──────────────────────────────────────────────────
    let mut regs = vcpu.get_regs()
        .map_err(|e| OrchestratorError::Kvm(format!("get_regs: {}", e)))?;

    regs.rip    = entry_point;
    regs.rsp    = layout::STACK_TOP;
    regs.rflags = 0x2;

    vcpu.set_regs(&regs)
        .map_err(|e| OrchestratorError::Kvm(format!("set_regs: {}", e)))?;

    eprintln!("[orchestrator] RIP=0x{:x} RSP=0x{:x}", entry_point, layout::STACK_TOP);

    Ok(())
}

/// Bucle de ejecución del vCPU hasta HLT, shutdown, o timeout.
fn run_vcpu_loop(
    vcpu:    &mut VcpuFd,
    timeout: Duration,
    start:   Instant,
) -> Result<(), OrchestratorError> {
    loop {
        if start.elapsed() > timeout {
            return Err(OrchestratorError::Timeout(timeout));
        }

        match vcpu.run().map_err(|e| OrchestratorError::Kvm(e.to_string()))? {
            VcpuExit::Hlt => return Ok(()),

            VcpuExit::IoOut(port, data) => {
                // Puerto 0xE9: debug del unikernel
                if port == 0xe9 {
                    for &byte in data {
                        eprint!("{}", byte as char);
                    }
                }
            }

            VcpuExit::IoIn(_port, data) => {
                for byte in data.iter_mut() { *byte = 0; }
            }

            VcpuExit::MmioRead(addr, data) => {
                eprintln!("[orchestrator] MMIO read inesperado en 0x{:x}", addr);
                for byte in data.iter_mut() { *byte = 0; }
            }

            VcpuExit::MmioWrite(addr, _data) => {
                eprintln!("[orchestrator] MMIO write inesperado en 0x{:x}", addr);
            }

            VcpuExit::Shutdown => return Err(OrchestratorError::VmShutdown),

            other => return Err(OrchestratorError::UnexpectedExit(format!("{:?}", other))),
        }
    }
}
