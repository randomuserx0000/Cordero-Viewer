//! Decodificación de streams PDF.
//!
//! Soporta: FlateDecode (zlib/deflate), ASCIIHexDecode, ASCII85Decode.
//! No soporta: LZWDecode (patente expirada pero complejo), JBIG2, JPXDecode.

use alloc::vec::Vec;
use miniz_oxide::inflate::decompress_to_vec_zlib;

/// Decodifica un stream según sus filtros.
/// `filters` es la lista de filtros en orden de aplicación (lista /Filter del PDF).
/// `data` son los bytes crudos del stream.
/// `max_size` es el límite de bytes decomprimidos (anti-zip-bomb).
pub fn decode_stream(
    filters: &[&[u8]],
    data:    &[u8],
    max_size: usize,
) -> Result<Vec<u8>, &'static str> {
    let mut current = data.to_vec();

    for filter in filters {
        current = match *filter {
            b"FlateDecode" | b"Fl" => {
                let out = decompress_to_vec_zlib(&current)
                    .map_err(|_| "FlateDecode falló")?;
                if out.len() > max_size {
                    return Err("stream decomprimido excede límite");
                }
                out
            }
            b"ASCIIHexDecode" | b"AHx" => decode_ascii_hex(&current),
            b"ASCII85Decode" | b"A85"  => decode_ascii85(&current)?,
            b"Identity"                 => current, // sin transformación
            _ => {
                // Filtro no soportado — retornar datos sin decodificar
                // El caller debe decidir qué hacer
                return Err("filtro no soportado");
            }
        };
    }

    Ok(current)
}

/// Decodifica ASCIIHexDecode: "4142>" → [0x41, 0x42]
fn decode_ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut i = 0;
    while i < data.len() {
        // Saltar whitespace
        if data[i].is_ascii_whitespace() { i += 1; continue; }
        // '>' es el marcador de fin
        if data[i] == b'>' { break; }
        let hi = hex_val(data[i]);
        i += 1;
        // Saltar whitespace
        while i < data.len() && data[i].is_ascii_whitespace() { i += 1; }
        if i >= data.len() || data[i] == b'>' {
            // Último dígito sin pareja → completar con 0
            out.push(hi << 4);
            break;
        }
        let lo = hex_val(data[i]);
        out.push((hi << 4) | lo);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _           => 0,
    }
}

/// Decodifica ASCII85: codificación base-85 usada en PDFs.
fn decode_ascii85(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::new();
    let mut group = [0u8; 5];
    let mut count = 0;
    let mut i = 0;

    while i < data.len() {
        let b = data[i];
        i += 1;

        if b.is_ascii_whitespace() { continue; }

        if b == b'z' && count == 0 {
            // Grupo especial: cuatro bytes cero
            out.extend_from_slice(&[0u8; 4]);
            continue;
        }

        if b == b'~' {
            // Fin de datos: '~>'
            if i < data.len() && data[i] == b'>' { i += 1; }
            // Flush del grupo parcial
            if count > 0 {
                // Completar con 'u' (85-1=84+33=117='u')
                for j in count..5 {
                    group[j] = b'u';
                }
                let val = decode_ascii85_group(&group)?;
                let bytes_to_take = count - 1;
                out.extend_from_slice(&val[..bytes_to_take]);
            }
            break;
        }

        if b < b'!' || b > b'u' {
            return Err("carácter ASCII85 inválido");
        }

        group[count] = b;
        count += 1;

        if count == 5 {
            let val = decode_ascii85_group(&group)?;
            out.extend_from_slice(&val);
            count = 0;
        }
    }

    Ok(out)
}

fn decode_ascii85_group(g: &[u8; 5]) -> Result<[u8; 4], &'static str> {
    let mut val: u64 = 0;
    for &b in g.iter() {
        let c = (b - b'!') as u64;
        if c > 84 { return Err("valor ASCII85 fuera de rango"); }
        val = val * 85 + c;
    }
    if val > 0xFFFF_FFFF {
        return Err("grupo ASCII85 desborda u32");
    }
    let val = val as u32;
    Ok([
        (val >> 24) as u8,
        (val >> 16) as u8,
        (val >>  8) as u8,
        val as u8,
    ])
}
