fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();

    // Linker script con el layout de memoria del unikernel
    println!("cargo:rustc-link-arg=-T{}/linker.ld", dir);

    // Deshabilitar PIE — el unikernel carga en dirección fija (0x00100000)
    // Un binario PIE necesita relocaciones que no existen en bare-metal
    println!("cargo:rustc-link-arg=-no-pie");
    println!("cargo:rustc-link-arg=-static");

    // Recompilar si el linker script cambia
    println!("cargo:rerun-if-changed=linker.ld");
}
