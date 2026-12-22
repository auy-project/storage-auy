//! Container de objeto do backend de disco: cabeçalho canônico e payload único.

#![allow(
    clippy::redundant_pub_crate,
    reason = "módulo interno; pub(crate) preserva a fronteira contra unreachable_pub"
)]
use crate::contract::{Error, MAX_PATH_BYTES, MediaType, Metadata, ObjectPath, Sha256};

/// Assinatura do container v1.
pub(crate) const MAGIC: &[u8; 8] = b"AUYSTOR1";
/// Versão do container.
const VERSION: u8 = 1;
/// Tamanho do prefixo fixo do cabeçalho.
pub(crate) const FIXED_HEADER: usize = 66;
/// Limite defensivo de mídia no cabeçalho.
const MAX_MEDIA_BYTES: usize = 128;
/// Limite defensivo de metadata serializada no cabeçalho.
const MAX_METADATA_BYTES: usize = 4096;
/// Limite defensivo de entradas de metadata no cabeçalho.
const MAX_ENTRIES: usize = 32;

/// Prefixo fixo já decodificado; o restante depende dos tamanhos declarados.
#[derive(Clone, Debug)]
pub(crate) struct HeaderPrefix {
    /// Tamanho do payload.
    pub(crate) payload_size: u64,
    /// Digest forte do payload.
    pub(crate) digest: Sha256,
    /// Bytes de mídia.
    pub(crate) media_len: usize,
    /// Bytes de metadata serializada.
    pub(crate) metadata_len: usize,
    /// Bytes do path canônico.
    pub(crate) path_len: usize,
    /// Tamanho total do cabeçalho.
    pub(crate) header_len: usize,
}

/// Cabeçalho completo validado.
#[derive(Clone, Debug)]
pub(crate) struct DecodedHeader {
    /// Tamanho do payload.
    pub(crate) payload_size: u64,
    /// Digest forte do payload.
    pub(crate) digest: Sha256,
    /// Dica de mídia.
    pub(crate) media_type: Option<MediaType>,
    /// Metadata persistida.
    pub(crate) metadata: Metadata,
    /// Path lógico persistido no container.
    pub(crate) path: ObjectPath,
    /// Offset inicial do payload.
    pub(crate) header_len: usize,
}

/// Decodifica o prefixo fixo e valida tamanhos contra os limites do contrato.
pub(crate) fn parse_prefix(fixed: &[u8]) -> Result<HeaderPrefix, Error> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.disk.container.parse_prefix",
        { parse_prefix_inner(fixed) }
    )
}

fn parse_prefix_inner(fixed: &[u8]) -> Result<HeaderPrefix, Error> {
    if fixed.len() != FIXED_HEADER {
        return Err(Error::IntegrityMismatch);
    }
    let magic = fixed.get(0..8).ok_or(Error::IntegrityMismatch)?;
    if magic != MAGIC {
        return Err(Error::IntegrityMismatch);
    }
    let version = *fixed.get(8).ok_or(Error::IntegrityMismatch)?;
    let flags = *fixed.get(9).ok_or(Error::IntegrityMismatch)?;
    if version != VERSION || flags != 0 {
        return Err(Error::IntegrityMismatch);
    }
    let header_len = read_u32(fixed, 10)?;
    let payload_size = read_u64(fixed, 14)?;
    let digest_bytes: [u8; 32] = fixed
        .get(22..54)
        .ok_or(Error::IntegrityMismatch)?
        .try_into()
        .map_err(|_| Error::IntegrityMismatch)?;
    let media_len = usize::try_from(read_u32(fixed, 54)?).map_err(|_| Error::IntegrityMismatch)?;
    let metadata_len =
        usize::try_from(read_u32(fixed, 58)?).map_err(|_| Error::IntegrityMismatch)?;
    let path_len = usize::try_from(read_u32(fixed, 62)?).map_err(|_| Error::IntegrityMismatch)?;
    if media_len > MAX_MEDIA_BYTES
        || metadata_len > MAX_METADATA_BYTES
        || path_len == 0
        || path_len > MAX_PATH_BYTES
    {
        return Err(Error::IntegrityMismatch);
    }
    let expected_header = FIXED_HEADER
        .checked_add(path_len)
        .and_then(|value| value.checked_add(media_len))
        .and_then(|value| value.checked_add(metadata_len))
        .ok_or(Error::IntegrityMismatch)?;
    if usize::try_from(header_len).map_err(|_| Error::IntegrityMismatch)? != expected_header {
        return Err(Error::IntegrityMismatch);
    }
    Ok(HeaderPrefix {
        payload_size,
        digest: Sha256::from_bytes(digest_bytes),
        media_len,
        metadata_len,
        path_len,
        header_len: expected_header,
    })
}

/// Decodifica mídia/metadata e confere o tamanho do arquivo contra o cabeçalho.
pub(crate) fn parse_rest(
    prefix: &HeaderPrefix,
    rest: &[u8],
    file_size: u64,
) -> Result<DecodedHeader, Error> {
    commons_auy::auy_trace_result!(internal, "storage", "storage.disk.container.parse_rest", {
        parse_rest_inner(prefix, rest, file_size)
    })
}

fn parse_rest_inner(
    prefix: &HeaderPrefix,
    rest: &[u8],
    file_size: u64,
) -> Result<DecodedHeader, Error> {
    let expected_rest = prefix
        .path_len
        .checked_add(prefix.media_len)
        .and_then(|value| value.checked_add(prefix.metadata_len))
        .ok_or(Error::IntegrityMismatch)?;
    if rest.len() != expected_rest {
        return Err(Error::IntegrityMismatch);
    }
    let file_header = u64::try_from(prefix.header_len).map_err(|_| Error::IntegrityMismatch)?;
    if file_size < file_header || prefix.payload_size != file_size.saturating_sub(file_header) {
        return Err(Error::IntegrityMismatch);
    }
    let path_bytes = rest
        .get(0..prefix.path_len)
        .ok_or(Error::IntegrityMismatch)?;
    let media_start = prefix.path_len;
    let media_end = media_start
        .checked_add(prefix.media_len)
        .ok_or(Error::IntegrityMismatch)?;
    let media_bytes = rest
        .get(media_start..media_end)
        .ok_or(Error::IntegrityMismatch)?;
    let metadata_bytes = rest
        .get(media_end..expected_rest)
        .ok_or(Error::IntegrityMismatch)?;
    let path_text = std::str::from_utf8(path_bytes).map_err(|_| Error::IntegrityMismatch)?;
    let path = ObjectPath::parse(path_text).map_err(|_| Error::IntegrityMismatch)?;
    let media_type = if prefix.media_len == 0 {
        None
    } else {
        let text = std::str::from_utf8(media_bytes).map_err(|_| Error::IntegrityMismatch)?;
        Some(MediaType::try_new(text).map_err(|_| Error::IntegrityMismatch)?)
    };
    let metadata = parse_metadata(metadata_bytes)?;
    Ok(DecodedHeader {
        payload_size: prefix.payload_size,
        digest: prefix.digest,
        media_type,
        metadata,
        path,
        header_len: prefix.header_len,
    })
}

/// Codifica o cabeçalho completo em ordem determinística.
pub(crate) fn encode_header(
    payload_size: u64,
    digest: &Sha256,
    path: &ObjectPath,
    media_type: Option<&MediaType>,
    metadata: &Metadata,
) -> Result<Vec<u8>, Error> {
    commons_auy::auy_trace_result!(
        internal,
        "storage",
        "storage.disk.container.encode_header",
        { encode_header_inner(payload_size, digest, path, media_type, metadata) }
    )
}

fn encode_header_inner(
    payload_size: u64,
    digest: &Sha256,
    path: &ObjectPath,
    media_type: Option<&MediaType>,
    metadata: &Metadata,
) -> Result<Vec<u8>, Error> {
    let path_bytes = path.as_str().as_bytes();
    let media_bytes = media_type.map_or(&[][..], |value| value.as_str().as_bytes());
    let metadata_bytes = encode_metadata(metadata)?;
    let path_len = u32::try_from(path_bytes.len()).map_err(|_| Error::TooLarge)?;
    let media_len = u32::try_from(media_bytes.len()).map_err(|_| Error::TooLarge)?;
    let metadata_len = u32::try_from(metadata_bytes.len()).map_err(|_| Error::TooLarge)?;
    let header_len = FIXED_HEADER
        .checked_add(path_bytes.len())
        .and_then(|value| value.checked_add(media_bytes.len()))
        .and_then(|value| value.checked_add(metadata_bytes.len()))
        .ok_or(Error::TooLarge)?;
    if media_bytes.len() > MAX_MEDIA_BYTES || metadata_bytes.len() > MAX_METADATA_BYTES {
        return Err(Error::TooLarge);
    }
    let header_len_u32 = u32::try_from(header_len).map_err(|_| Error::TooLarge)?;
    let digest_bytes = digest_bytes(digest);
    let mut out = Vec::with_capacity(header_len);
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.push(0);
    out.extend_from_slice(&header_len_u32.to_be_bytes());
    out.extend_from_slice(&payload_size.to_be_bytes());
    out.extend_from_slice(&digest_bytes);
    out.extend_from_slice(&media_len.to_be_bytes());
    out.extend_from_slice(&metadata_len.to_be_bytes());
    out.extend_from_slice(&path_len.to_be_bytes());
    out.extend_from_slice(path_bytes);
    out.extend_from_slice(media_bytes);
    out.extend_from_slice(&metadata_bytes);
    Ok(out)
}

fn digest_bytes(digest: &Sha256) -> [u8; 32] {
    let text = digest.to_hex();
    let mut out = [0_u8; 32];
    let bytes = text.as_bytes();
    for (index, slot) in out.iter_mut().enumerate() {
        let high_pos = index.saturating_mul(2);
        let low_pos = high_pos.saturating_add(1);
        let high = bytes
            .get(high_pos)
            .and_then(|byte| hex_value(*byte))
            .unwrap_or(0);
        let low = bytes
            .get(low_pos)
            .and_then(|byte| hex_value(*byte))
            .unwrap_or(0);
        *slot = high.saturating_mul(16).saturating_add(low);
    }
    out
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte.saturating_sub(b'0')),
        b'a'..=b'f' => Some(byte.saturating_sub(b'a').saturating_add(10)),
        _ => None,
    }
}

fn encode_metadata(metadata: &Metadata) -> Result<Vec<u8>, Error> {
    let entries = metadata.entries();
    let count = u32::try_from(entries.len()).map_err(|_| Error::TooLarge)?;
    let mut out = Vec::new();
    out.extend_from_slice(&count.to_be_bytes());
    for (key, value) in entries {
        let key_len = u32::try_from(key.len()).map_err(|_| Error::TooLarge)?;
        let value_len = u32::try_from(value.len()).map_err(|_| Error::TooLarge)?;
        out.extend_from_slice(&key_len.to_be_bytes());
        out.extend_from_slice(key.as_bytes());
        out.extend_from_slice(&value_len.to_be_bytes());
        out.extend_from_slice(value.as_bytes());
    }
    Ok(out)
}

fn parse_metadata(bytes: &[u8]) -> Result<Metadata, Error> {
    let count = usize::try_from(read_u32(bytes, 0)?).map_err(|_| Error::IntegrityMismatch)?;
    if count > MAX_ENTRIES {
        return Err(Error::IntegrityMismatch);
    }
    let mut offset = 4_usize;
    let mut map = std::collections::BTreeMap::new();
    for _ in 0..count {
        let key_len =
            usize::try_from(read_u32(bytes, offset)?).map_err(|_| Error::IntegrityMismatch)?;
        offset = offset.checked_add(4).ok_or(Error::IntegrityMismatch)?;
        let key_end = offset
            .checked_add(key_len)
            .ok_or(Error::IntegrityMismatch)?;
        let key_bytes = bytes.get(offset..key_end).ok_or(Error::IntegrityMismatch)?;
        let key = std::str::from_utf8(key_bytes)
            .map_err(|_| Error::IntegrityMismatch)?
            .to_owned();
        offset = key_end;
        let value_len =
            usize::try_from(read_u32(bytes, offset)?).map_err(|_| Error::IntegrityMismatch)?;
        offset = offset.checked_add(4).ok_or(Error::IntegrityMismatch)?;
        let value_end = offset
            .checked_add(value_len)
            .ok_or(Error::IntegrityMismatch)?;
        let value_bytes = bytes
            .get(offset..value_end)
            .ok_or(Error::IntegrityMismatch)?;
        let value = std::str::from_utf8(value_bytes)
            .map_err(|_| Error::IntegrityMismatch)?
            .to_owned();
        offset = value_end;
        if map.insert(key, value).is_some() {
            return Err(Error::IntegrityMismatch);
        }
    }
    if offset != bytes.len() {
        return Err(Error::IntegrityMismatch);
    }
    Metadata::try_new(map).map_err(|_| Error::IntegrityMismatch)
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    let slice = bytes
        .get(offset..offset.saturating_add(4))
        .ok_or(Error::IntegrityMismatch)?;
    let array: [u8; 4] = slice.try_into().map_err(|_| Error::IntegrityMismatch)?;
    Ok(u32::from_be_bytes(array))
}

fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, Error> {
    let slice = bytes
        .get(offset..offset.saturating_add(8))
        .ok_or(Error::IntegrityMismatch)?;
    let array: [u8; 8] = slice.try_into().map_err(|_| Error::IntegrityMismatch)?;
    Ok(u64::from_be_bytes(array))
}
