//! API de alto nivel del documento PDF.
//!
//! Proporciona acceso a páginas, dimensiones y referencias a content streams.
//! No ejecuta JavaScript, no hace requests de red, no lanza archivos.

use alloc::vec::Vec;

use crate::error::PdfError;

/// Bytes crudos de un content stream antes de decodificar.
pub struct RawStream<'a> {
    /// Filtros PDF en orden de aplicación (p.ej. `[b"FlateDecode"]`).
    pub filters: Vec<Vec<u8>>,
    /// Bytes crudos (codificados) del stream, apuntando al archivo original.
    pub data: &'a [u8],
}
use crate::limits::Limits;
use crate::lexer::Cursor;
use crate::objects::{parse_object, PdfObject, Dict, Rect};
use crate::xref::{build_xref, XrefTable};

/// Documento PDF abierto y listo para consultas.
pub struct Document<'a> {
    data:  &'a [u8],
    xref:  XrefTable,
    limits: Limits,
}

/// Información de una página.
#[derive(Debug, Clone)]
pub struct PageInfo {
    /// Dimensiones de la página en puntos PDF (1/72 pulgada).
    pub media_box: Rect,
    /// Número de content streams asociados a la página.
    pub content_stream_count: usize,
}

impl<'a> Document<'a> {
    /// Abre y valida un documento PDF.
    pub fn open(data: &'a [u8], limits: &Limits) -> Result<Self, PdfError> {
        // Validar límite de tamaño
        if data.len() > limits.max_file_size {
            return Err(PdfError::ResourceLimit("archivo demasiado grande"));
        }

        // Verificar cabecera %PDF-
        if !data.starts_with(b"%PDF-") {
            return Err(PdfError::InvalidHeader);
        }

        // Construir tabla xref
        let xref = build_xref(data, limits)?;

        // Verificar que no está cifrado
        if let Some(encrypt) = xref.trailer.get(b"Encrypt".as_slice()) {
            if !matches!(encrypt, PdfObject::Null) {
                return Err(PdfError::Encrypted);
            }
        }

        Ok(Self { data, xref, limits: limits.clone() })
    }

    /// Número total de páginas.
    pub fn page_count(&self) -> Result<u32, PdfError> {
        let pages_dict = self.resolve_pages_root()?;
        match pages_dict.get(b"Count".as_slice()) {
            Some(PdfObject::Integer(n)) if *n > 0 => {
                let n = *n as u32;
                if n > self.limits.max_pages {
                    return Err(PdfError::ResourceLimit("demasiadas páginas"));
                }
                Ok(n)
            }
            _ => Err(PdfError::InvalidObject),
        }
    }

    /// Información de la página N (0-indexed).
    pub fn page_info(&self, page_index: u32) -> Result<PageInfo, PdfError> {
        let total = self.page_count()?;
        if page_index >= total {
            return Err(PdfError::PageOutOfRange { requested: page_index, total });
        }

        let page_dict = self.find_page(page_index)?;

        // MediaBox — puede heredarse del árbol de páginas
        let media_box = self.get_media_box(&page_dict)?;

        // Contar content streams
        let content_stream_count = match page_dict.get(b"Contents".as_slice()) {
            Some(PdfObject::Reference(_, _)) => 1,
            Some(PdfObject::Array(arr))      => arr.len(),
            None                              => 0,
            _                                => 0,
        };

        Ok(PageInfo { media_box, content_stream_count })
    }

    // ── Internals ─────────────────────────────────────────────────────────────

    /// Resuelve el diccionario raíz /Pages.
    fn resolve_pages_root(&self) -> Result<Dict, PdfError> {
        // Catalog
        let catalog_ref = self.xref.trailer.get(b"Root".as_slice())
            .and_then(|o| o.as_reference())
            .ok_or(PdfError::InvalidXref)?;

        let catalog = self.resolve_object(catalog_ref.0)?;
        let catalog_dict = catalog.as_dict().ok_or(PdfError::InvalidObject)?.clone();

        // Pages
        let pages_ref = catalog_dict.get(b"Pages".as_slice())
            .and_then(|o| o.as_reference())
            .ok_or(PdfError::InvalidObject)?;

        let pages_obj = self.resolve_object(pages_ref.0)?;
        let pages_dict = pages_obj.as_dict().ok_or(PdfError::InvalidObject)?.clone();

        Ok(pages_dict)
    }

    /// Navega el árbol de páginas para encontrar la página N (0-indexed).
    fn find_page(&self, target: u32) -> Result<Dict, PdfError> {
        let pages_root_ref = {
            let catalog_ref = self.xref.trailer.get(b"Root".as_slice())
                .and_then(|o| o.as_reference())
                .ok_or(PdfError::InvalidXref)?;
            let catalog = self.resolve_object(catalog_ref.0)?;
            let catalog_dict = catalog.as_dict().ok_or(PdfError::InvalidObject)?.clone();
            catalog_dict.get(b"Pages".as_slice())
                .and_then(|o| o.as_reference())
                .ok_or(PdfError::InvalidObject)?
        };

        let mut counter = 0u32;
        self.find_page_in_node(pages_root_ref.0, target, &mut counter, 0)
    }

    fn find_page_in_node(
        &self,
        node_num:  u32,
        target:    u32,
        counter:   &mut u32,
        depth:     u32,
    ) -> Result<Dict, PdfError> {
        if depth > self.limits.max_page_tree_depth {
            return Err(PdfError::PageTreeDepthExceeded);
        }

        let node_obj = self.resolve_object(node_num)?;
        let node = node_obj.as_dict().ok_or(PdfError::InvalidObject)?.clone();

        let node_type = node.get(b"Type".as_slice())
            .and_then(|o| o.as_name())
            .ok_or(PdfError::InvalidObject)?;

        if node_type == b"Page" {
            // Es una página hoja
            if *counter == target {
                return Ok(node);
            }
            *counter += 1;
            return Err(PdfError::PageOutOfRange { requested: target, total: *counter });
        }

        if node_type != b"Pages" {
            return Err(PdfError::InvalidObject);
        }

        // Nodo interno: iterar /Kids
        let count = match node.get(b"Count".as_slice()) {
            Some(PdfObject::Integer(n)) => *n as u32,
            _ => return Err(PdfError::InvalidObject),
        };

        // Optimización: si target está fuera del subtree, saltarlo
        if *counter + count <= target {
            *counter += count;
            return Err(PdfError::PageOutOfRange { requested: target, total: *counter });
        }

        let kids = match node.get(b"Kids".as_slice()) {
            Some(PdfObject::Array(arr)) => arr.clone(),
            _ => return Err(PdfError::InvalidObject),
        };

        for kid in &kids {
            let kid_ref = kid.as_reference().ok_or(PdfError::InvalidObject)?;
            match self.find_page_in_node(kid_ref.0, target, counter, depth + 1) {
                Ok(page)  => return Ok(page),
                Err(PdfError::PageOutOfRange { .. }) => continue,
                Err(e) => return Err(e),
            }
        }

        Err(PdfError::PageOutOfRange { requested: target, total: *counter })
    }

    /// Resuelve un objeto indirecto desde la tabla xref.
    pub fn resolve_object(&self, obj_num: u32) -> Result<PdfObject, PdfError> {
        let entry = self.xref.get(obj_num)
            .ok_or(PdfError::ObjectNotFound(obj_num))?;

        if !entry.in_use {
            return Ok(PdfObject::Null);
        }

        let offset = entry.offset as usize;
        if offset >= self.data.len() {
            return Err(PdfError::OffsetOutOfRange(offset));
        }

        let mut cur = Cursor::at(self.data, offset);
        cur.skip_whitespace();

        // Formato: "obj_num gen obj ... endobj"
        let n_word = cur.read_word();
        let g_word = { cur.skip_whitespace(); cur.read_word() };
        let kw     = { cur.skip_whitespace(); cur.read_word() };

        if kw != b"obj" {
            return Err(PdfError::InvalidObject);
        }

        cur.skip_whitespace();
        let obj = parse_object(&mut cur, &self.limits, 0)?;

        // Resolver referencias anidadas (un nivel — evitar ciclos)
        match obj {
            PdfObject::Reference(n, _) if n != obj_num => self.resolve_object(n),
            other => Ok(other),
        }
    }

    /// Devuelve los content streams crudos (sin decodificar) de la página N.
    ///
    /// Cada `RawStream` contiene los filtros PDF y los bytes del stream tal como
    /// están en el archivo. El caller es responsable de decodificarlos.
    pub fn page_raw_streams(&self, page_index: u32) -> Result<Vec<RawStream<'a>>, PdfError> {
        let page_dict = self.find_page(page_index)?;

        // Recopilar números de objeto de los content streams
        let content_refs: Vec<u32> = match page_dict.get(b"Contents".as_slice()) {
            Some(PdfObject::Reference(n, _)) => {
                let mut v = Vec::new();
                v.push(*n);
                v
            }
            Some(PdfObject::Array(arr)) => {
                arr.iter()
                    .filter_map(|o| o.as_reference().map(|(n, _)| n))
                    .collect()
            }
            _ => Vec::new(),
        };

        let mut streams = Vec::new();
        for obj_num in content_refs {
            let obj = self.resolve_object(obj_num)?;
            if let PdfObject::Stream { dict, data_offset, data_len } = obj {
                let filters = extract_stream_filters(&dict);
                let end = data_offset.saturating_add(data_len);
                let data = self.data.get(data_offset..end)
                    .ok_or(PdfError::OffsetOutOfRange(end))?;
                streams.push(RawStream { filters, data });
            }
        }

        Ok(streams)
    }

    /// Obtiene el MediaBox de un dict de página (con herencia del árbol).
    fn get_media_box(&self, page: &Dict) -> Result<Rect, PdfError> {
        if let Some(PdfObject::Array(arr)) = page.get(b"MediaBox".as_slice()) {
            return Rect::from_array(arr).ok_or(PdfError::InvalidObject);
        }

        // Heredar del /Parent
        if let Some(parent_ref) = page.get(b"Parent".as_slice()).and_then(|o| o.as_reference()) {
            let parent_obj = self.resolve_object(parent_ref.0)?;
            let parent = parent_obj.as_dict().ok_or(PdfError::InvalidObject)?.clone();
            if let Some(PdfObject::Array(arr)) = parent.get(b"MediaBox".as_slice()) {
                return Rect::from_array(arr).ok_or(PdfError::InvalidObject);
            }
        }

        // Fallback: A4 en puntos
        Ok(Rect { x: 0.0, y: 0.0, width: 595.0, height: 842.0 })
    }
}

/// Extrae los nombres de filtros del diccionario de un stream.
fn extract_stream_filters(dict: &Dict) -> Vec<Vec<u8>> {
    match dict.get(b"Filter".as_slice()) {
        Some(PdfObject::Name(n)) => {
            let mut v = Vec::new();
            v.push(n.clone());
            v
        }
        Some(PdfObject::Array(arr)) => {
            arr.iter()
                .filter_map(|o| {
                    if let PdfObject::Name(n) = o { Some(n.clone()) } else { None }
                })
                .collect()
        }
        _ => Vec::new(),
    }
}
