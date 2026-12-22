//! Allowlist estrutural de ZIP para planilhas XLSX/ODS, sem extração e sem confiar na extensão.
//!
//! O nome original nunca chega ao workspace (`input.bin`), então o formato é decidido pelos
//! bytes: assinatura ZIP, diretório central, entradas obrigatórias e ausência de partes de
//! macro/ActiveX/embutidos. ODS exige `mimetype` armazenado com o tipo exato.

use crate::digest_error::DigestError;

/// Formato de planilha aceito explicitamente pela receita.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// Planilha OOXML sem macros.
    Xlsx,
    /// Planilha `OpenDocument` sem macros.
    Ods,
}

struct Entry {
    name: String,
    method: u16,
    compressed_size: u32,
    local_offset: u32,
}

const EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
const CD_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;
const ODS_MIME: &[u8] = b"application/vnd.oasis.opendocument.spreadsheet";

/// Classifica os bytes de entrada ou devolve erro nomeado.
pub(super) fn classify(bytes: &[u8]) -> Result<Kind, DigestError> {
    let is_zip = bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06");
    if !is_zip {
        return Err(DigestError::UnsupportedInput);
    }
    if bytes.len() < 22 {
        return Err(DigestError::InputInvalid);
    }
    let entries = parse_entries(bytes)?;
    if has_macro_or_active(&entries) {
        return Err(DigestError::UnsupportedInput);
    }
    let has = |wanted: &str| entries.iter().any(|entry| entry.name == wanted);
    if let Some(mime) = entries.iter().find(|entry| entry.name == "mimetype") {
        let content = entry_bytes(bytes, mime).ok_or(DigestError::InputInvalid)?;
        if content != ODS_MIME {
            return Err(DigestError::UnsupportedInput);
        }
        if !has("content.xml") {
            return Err(DigestError::UnsupportedInput);
        }
        return Ok(Kind::Ods);
    }
    if has("[content_types].xml") && has("xl/workbook.xml") {
        return Ok(Kind::Xlsx);
    }
    Err(DigestError::UnsupportedInput)
}

fn has_macro_or_active(entries: &[Entry]) -> bool {
    entries.iter().any(|entry| {
        let name = entry.name.as_str();
        name.ends_with("vbaproject.bin")
            || name.starts_with("xl/macrosheets/")
            || name.starts_with("xl/activex/")
            || name.starts_with("xl/embeddings/")
            || name.starts_with("basic/")
            || name.starts_with("scripts/")
    })
}

fn parse_entries(bytes: &[u8]) -> Result<Vec<Entry>, DigestError> {
    let eocd = find_eocd(bytes).ok_or(DigestError::InputInvalid)?;
    let count = field_u16(bytes, eocd, 10).ok_or(DigestError::InputInvalid)?;
    let size = field_u32(bytes, eocd, 12).ok_or(DigestError::InputInvalid)?;
    let offset = field_u32(bytes, eocd, 16).ok_or(DigestError::InputInvalid)?;
    if count == u16::MAX || size == u32::MAX || offset == u32::MAX {
        return Err(DigestError::UnsupportedInput);
    }
    let mut cursor = usize::try_from(offset).map_err(|_| DigestError::InputInvalid)?;
    let size = usize::try_from(size).map_err(|_| DigestError::InputInvalid)?;
    let end = cursor.checked_add(size).ok_or(DigestError::InputInvalid)?;
    if end > bytes.len() {
        return Err(DigestError::InputInvalid);
    }
    let mut entries = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        if field_u32(bytes, cursor, 0).ok_or(DigestError::InputInvalid)? != CD_SIG {
            return Err(DigestError::InputInvalid);
        }
        let method = field_u16(bytes, cursor, 10).ok_or(DigestError::InputInvalid)?;
        let compressed_size = field_u32(bytes, cursor, 20).ok_or(DigestError::InputInvalid)?;
        let name_len = field_u16(bytes, cursor, 28).ok_or(DigestError::InputInvalid)?;
        let extra_len = field_u16(bytes, cursor, 30).ok_or(DigestError::InputInvalid)?;
        let comment_len = field_u16(bytes, cursor, 32).ok_or(DigestError::InputInvalid)?;
        let local_offset = field_u32(bytes, cursor, 42).ok_or(DigestError::InputInvalid)?;
        let name_start = cursor.checked_add(46).ok_or(DigestError::InputInvalid)?;
        let name_len_usize = usize::from(name_len);
        let name_end = name_start
            .checked_add(name_len_usize)
            .ok_or(DigestError::InputInvalid)?;
        let raw_name = bytes
            .get(name_start..name_end)
            .ok_or(DigestError::InputInvalid)?;
        let name = std::str::from_utf8(raw_name)
            .map_err(|_| DigestError::InputInvalid)?
            .to_ascii_lowercase();
        entries.push(Entry {
            name,
            method,
            compressed_size,
            local_offset,
        });
        let step = 46usize
            .checked_add(name_len_usize)
            .and_then(|value| value.checked_add(usize::from(extra_len)))
            .and_then(|value| value.checked_add(usize::from(comment_len)))
            .ok_or(DigestError::InputInvalid)?;
        cursor = cursor.checked_add(step).ok_or(DigestError::InputInvalid)?;
    }
    Ok(entries)
}

fn find_eocd(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let start = bytes.len().saturating_sub(65_557);
    let tail = bytes.get(start..)?;
    tail.windows(4)
        .rposition(|window| window == EOCD_SIG)
        .map(|position| start.saturating_add(position))
}

fn entry_bytes<'a>(bytes: &'a [u8], entry: &Entry) -> Option<&'a [u8]> {
    if entry.method != 0 {
        return None;
    }
    let offset = usize::try_from(entry.local_offset).ok()?;
    if field_u32(bytes, offset, 0)? != LFH_SIG {
        return None;
    }
    let name_len = field_u16(bytes, offset, 26)?;
    let extra_len = field_u16(bytes, offset, 28)?;
    let data_start = offset
        .checked_add(30)?
        .checked_add(usize::from(name_len))?
        .checked_add(usize::from(extra_len))?;
    let size = usize::try_from(entry.compressed_size).ok()?;
    bytes.get(data_start..data_start.checked_add(size)?)
}

fn field_u16(bytes: &[u8], base: usize, delta: usize) -> Option<u16> {
    let offset = base.checked_add(delta)?;
    let end = offset.checked_add(2)?;
    let slice = bytes.get(offset..end)?;
    let array: [u8; 2] = slice.try_into().ok()?;
    Some(u16::from_le_bytes(array))
}

fn field_u32(bytes: &[u8], base: usize, delta: usize) -> Option<u32> {
    let offset = base.checked_add(delta)?;
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    let array: [u8; 4] = slice.try_into().ok()?;
    Some(u32::from_le_bytes(array))
}
