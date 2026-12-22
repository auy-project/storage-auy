//! Formato cifrado, PRF de id físico, cabeçalho autenticado e chunks AEAD.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use commons_auy::auy_trace_result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256 as Sha256Hasher};
use zeroize::{Zeroize, Zeroizing};

use crate::contract::{ByteRange, Error, Etag, MediaType, Metadata, ObjectPath, Sha256, UnixTime};
use crate::port::{BackendInfo, BackendKey, StorageBackend};

use super::stream::{StreamReader, chunk_count};
use super::{EncryptedConfig, EncryptedKeyring, MAX_CHUNK_BYTES};

pub(super) const PREFIX_LEN: usize = 33;
pub(super) const TAG_BYTES: usize = 16;
const NONCE_BYTES: usize = 24;
const HEADER_CIPHER_MAX: usize = 96 * 1024;
const VERSION: u8 = 1;
const MAGIC: [u8; 4] = *b"SAE1";
const ID_LABEL: &[u8] = b"storage.id.v1\0";
const PAYLOAD_LABEL: &[u8] = b"storage.payload.v1\0";
const HEADER_LABEL: &[u8] = b"storage.header.v1\0";
const CHUNK_LABEL: &[u8] = b"storage.chunk.v1\0";

/// Cabeçalho autenticado de um objeto cifrado.
#[derive(Debug, Clone)]
pub(super) struct Header {
    pub(super) path: ObjectPath,
    pub(super) size: u64,
    pub(super) chunk_bytes: u32,
    pub(super) digest: Sha256,
    pub(super) media_type: Option<MediaType>,
    pub(super) metadata: Metadata,
}

/// Cabeçalho aberto com material de decifração dos chunks.
pub(super) struct Opened {
    pub(super) header: Header,
    pub(super) header_cipher_len: usize,
    pub(super) nonce: [u8; NONCE_BYTES],
    pub(super) opaque: ObjectPath,
    pub(super) payload_key: Zeroizing<[u8; 32]>,
}

#[derive(Serialize, Deserialize)]
struct WireHeader {
    version: u8,
    path: String,
    size: u64,
    chunk_bytes: u32,
    digest: [u8; 32],
    media_type: Option<String>,
    metadata: Vec<(String, String)>,
}

struct Prefix {
    kid: u8,
    nonce: [u8; NONCE_BYTES],
    cipher_len: usize,
}

/// Caminho lógico esperado ao abrir o cabeçalho.
#[derive(Clone, Copy)]
pub(super) struct ExpectedPath<'a>(pub(super) Option<&'a ObjectPath>);

/// Id físico opaco determinístico: HMAC-SHA-256 sobre namespace + path lógico.
pub(super) fn opaque_id(config: &EncryptedConfig, path: &ObjectPath) -> Result<ObjectPath, Error> {
    auy_trace_result!(internal, "storage", "storage.encrypt_at_rest.opaque_id", {
        let digest = hmac_sha256(
            &config.layout_key,
            &[
                ID_LABEL,
                config.namespace.as_bytes(),
                path.as_str().as_bytes(),
            ],
        );
        let hex = Sha256::from_bytes(digest).to_hex();
        ObjectPath::parse(&hex).map_err(|_| Error::ConfigInvalid)
    })
}

/// ETag do wrapper derivado do digest forte do plaintext.
pub(super) fn plaintext_etag(digest: &Sha256) -> Result<Etag, Error> {
    auy_trace_result!(internal, "storage", "storage.encrypt_at_rest.etag", {
        let mut text = String::with_capacity(71);
        text.push_str("sha256:");
        text.push_str(&digest.to_hex());
        Etag::try_new(text.into_boxed_str())
    })
}

pub(super) fn info_from_header(
    header: &Header,
    last_modified: Option<UnixTime>,
) -> Result<BackendInfo, Error> {
    Ok(BackendInfo {
        etag: plaintext_etag(&header.digest)?,
        size: header.size,
        digest: Some(header.digest),
        last_modified,
        media_type: header.media_type.clone(),
        metadata: header.metadata.clone(),
    })
}

/// Cifra cabeçalho + chunks num container único, com AAD de tamanho total.
#[allow(
    clippy::too_many_lines,
    reason = "montagem do envelope e chunks permanece numa única rotina para formato auditável"
)]
pub(super) fn encrypt_container(
    keyring: &EncryptedKeyring,
    opaque: &ObjectPath,
    header: &Header,
    plaintext: &[u8],
) -> Result<Vec<u8>, Error> {
    traced_sync!(internal, "storage", "storage.encrypt_at_rest.encrypt", {
        let (kid, key) = keyring.active();
        let mut nonce = [0_u8; NONCE_BYTES];
        getrandom::fill(&mut nonce)
            .map_err(|_| Error::io(std::io::Error::other("entropy source unavailable")))?;
        let header_key = Zeroizing::new(derive_header_key(key, opaque, &nonce));
        let payload_key = Zeroizing::new(derive_payload_key(key, opaque));
        let wire = WireHeader {
            version: VERSION,
            path: header.path.as_str().to_owned(),
            size: header.size,
            chunk_bytes: header.chunk_bytes,
            digest: *header.digest.as_bytes(),
            media_type: header.media_type.as_ref().map(|m| m.as_str().to_owned()),
            metadata: header
                .metadata
                .entries()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        };
        let mut wire_bytes = postcard::to_allocvec(&wire)
            .map_err(|_| Error::io(std::io::Error::other("header encode failed")))?;
        let header_aad = header_aad(opaque, kid);
        let cipher = cipher_for(&header_key);
        let header_cipher = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &wire_bytes,
                    aad: &header_aad,
                },
            )
            .map_err(|_| Error::IntegrityMismatch)?;
        wire_bytes.zeroize();
        let encoded_cipher = URL_SAFE_NO_PAD.encode(&header_cipher);
        let header_len = u32::try_from(encoded_cipher.len()).map_err(|_| Error::TooLarge)?;
        let chunk_bytes_u64 = u64::from(header.chunk_bytes);
        let chunk_count = chunk_count(header.size, chunk_bytes_u64)?;
        let chunks_overhead = chunk_count
            .checked_mul(u64::try_from(TAG_BYTES).map_err(|_| Error::TooLarge)?)
            .ok_or(Error::TooLarge)?;
        let total = u64::try_from(PREFIX_LEN)
            .ok()
            .and_then(|v| v.checked_add(u64::from(header_len)))
            .and_then(|v| v.checked_add(header.size))
            .and_then(|v| v.checked_add(chunks_overhead))
            .ok_or(Error::TooLarge)?;
        let total_usize = usize::try_from(total).map_err(|_| Error::TooLarge)?;
        let mut out = Vec::new();
        out.try_reserve(total_usize).map_err(|_| Error::TooLarge)?;
        out.extend_from_slice(&MAGIC);
        out.push(kid);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&header_len.to_be_bytes());
        out.extend_from_slice(encoded_cipher.as_bytes());
        let chunk_box = cipher_for(&payload_key);
        let chunk_bytes_usize = usize::try_from(header.chunk_bytes).map_err(|_| Error::TooLarge)?;
        if chunk_bytes_usize == 0 {
            return Err(Error::ConfigInvalid);
        }
        let last_index = chunk_count.saturating_sub(1);
        for (position, chunk) in plaintext.chunks(chunk_bytes_usize).enumerate() {
            let index = u64::try_from(position).map_err(|_| Error::TooLarge)?;
            let chunk_nonce = chunk_nonce(&nonce, index);
            let aad = chunk_aad(opaque, index, last_index, header.size);
            let encrypted = chunk_box
                .encrypt(
                    XNonce::from_slice(&chunk_nonce),
                    Payload {
                        msg: chunk,
                        aad: &aad,
                    },
                )
                .map_err(|_| Error::IntegrityMismatch)?;
            out.extend_from_slice(&encrypted);
        }
        Ok(out)
    })
}

/// Lê prefixo + cabeçalho do stream (que continua posicionado nos chunks).
pub(super) async fn open_from_reader(
    reader: &mut StreamReader<'_>,
    config: &EncryptedConfig,
    opaque: &ObjectPath,
    expected: ExpectedPath<'_>,
) -> Result<Opened, Error> {
    traced_async!(internal, "storage", "storage.encrypt_at_rest.open", {
        let prefix_bytes = reader.read_exact(PREFIX_LEN).await?;
        let prefix = parse_prefix(&prefix_bytes)?;
        let cipher = reader.read_exact(prefix.cipher_len).await?;
        decrypt_header(prefix, &cipher, config, opaque, expected)
    })
}

/// Abre cabeçalho usando ranges do backend (ou stream completo em fallback).
pub(super) async fn read_opened_from_backend(
    inner: &dyn StorageBackend,
    key: &BackendKey,
    config: &EncryptedConfig,
    opaque: &ObjectPath,
    expected: ExpectedPath<'_>,
) -> Result<(Opened, BackendInfo), Error> {
    if inner.capabilities().range {
        let prefix_len = u64::try_from(PREFIX_LEN).map_err(|_| Error::IntegrityMismatch)?;
        let prefix_range = ByteRange::new(0, prefix_len).map_err(|_| Error::IntegrityMismatch)?;
        let (prefix_info, prefix_stream) = inner
            .get(key.clone(), Some(prefix_range))
            .await
            .map_err(map_range_error)?;
        let mut prefix_reader = StreamReader::new(prefix_stream);
        let prefix_bytes = prefix_reader.read_exact(PREFIX_LEN).await?;
        let prefix = parse_prefix(&prefix_bytes)?;
        let cipher_len_u64 =
            u64::try_from(prefix.cipher_len).map_err(|_| Error::IntegrityMismatch)?;
        let start = u64::try_from(PREFIX_LEN).map_err(|_| Error::IntegrityMismatch)?;
        let cipher_range =
            ByteRange::new(start, cipher_len_u64).map_err(|_| Error::IntegrityMismatch)?;
        let (info, cipher_stream) = inner
            .get(key.clone(), Some(cipher_range))
            .await
            .map_err(map_range_error)?;
        let mut cipher_reader = StreamReader::new(cipher_stream);
        let cipher = cipher_reader.read_exact(prefix.cipher_len).await?;
        if prefix_info.etag != info.etag {
            return Err(Error::StateConflict);
        }
        let opened = decrypt_header(prefix, &cipher, config, opaque, expected)?;
        return Ok((opened, info));
    }
    let (info, stream) = inner.get(key.clone(), None).await?;
    let mut reader = StreamReader::new(stream);
    let opened = open_from_reader(&mut reader, config, opaque, expected).await?;
    Ok((opened, info))
}

fn map_range_error(error: Error) -> Error {
    match error {
        Error::InvalidRange => Error::IntegrityMismatch,
        other => other,
    }
}

pub(super) fn decrypt_chunk(opened: &Opened, index: u64, cipher: &[u8]) -> Result<Vec<u8>, Error> {
    traced_sync!(
        internal,
        "storage",
        "storage.encrypt_at_rest.decrypt_chunk",
        {
            let nonce = chunk_nonce(&opened.nonce, index);
            let total_chunks =
                chunk_count(opened.header.size, u64::from(opened.header.chunk_bytes))?;
            let last_index = total_chunks.saturating_sub(1);
            let aad = chunk_aad(&opened.opaque, index, last_index, opened.header.size);
            let cipher_box = cipher_for(&opened.payload_key);
            cipher_box
                .decrypt(
                    XNonce::from_slice(&nonce),
                    Payload {
                        msg: cipher,
                        aad: &aad,
                    },
                )
                .map_err(|_| Error::IntegrityMismatch)
        }
    )
}

fn parse_prefix(bytes: &[u8]) -> Result<Prefix, Error> {
    if bytes.len() != PREFIX_LEN {
        return Err(Error::IntegrityMismatch);
    }
    let magic = bytes.get(0..4).ok_or(Error::IntegrityMismatch)?;
    if magic != MAGIC {
        return Err(Error::IntegrityMismatch);
    }
    let kid = bytes.get(4).copied().ok_or(Error::IntegrityMismatch)?;
    let nonce_slice = bytes.get(5..29).ok_or(Error::IntegrityMismatch)?;
    let nonce: [u8; NONCE_BYTES] = nonce_slice
        .try_into()
        .map_err(|_| Error::IntegrityMismatch)?;
    let len_slice = bytes.get(29..33).ok_or(Error::IntegrityMismatch)?;
    let len_arr: [u8; 4] = len_slice.try_into().map_err(|_| Error::IntegrityMismatch)?;
    let cipher_len =
        usize::try_from(u32::from_be_bytes(len_arr)).map_err(|_| Error::IntegrityMismatch)?;
    if cipher_len == 0 || cipher_len > HEADER_CIPHER_MAX {
        return Err(Error::IntegrityMismatch);
    }
    Ok(Prefix {
        kid,
        nonce,
        cipher_len,
    })
}

fn decrypt_header(
    prefix: Prefix,
    cipher: &[u8],
    config: &EncryptedConfig,
    opaque: &ObjectPath,
    expected: ExpectedPath<'_>,
) -> Result<Opened, Error> {
    let raw = URL_SAFE_NO_PAD
        .decode(cipher)
        .map_err(|_| Error::IntegrityMismatch)?;
    if raw.len() < TAG_BYTES {
        return Err(Error::IntegrityMismatch);
    }
    let key = config
        .keyring
        .find(prefix.kid)
        .ok_or(Error::IntegrityMismatch)?;
    let header_key = Zeroizing::new(derive_header_key(key, opaque, &prefix.nonce));
    let aad = header_aad(opaque, prefix.kid);
    let cipher_box = cipher_for(&header_key);
    let mut plain = cipher_box
        .decrypt(
            XNonce::from_slice(&prefix.nonce),
            Payload {
                msg: &raw,
                aad: &aad,
            },
        )
        .map_err(|_| Error::IntegrityMismatch)?;
    let parsed = postcard::take_from_bytes::<WireHeader>(&plain);
    let wire = if let Ok((wire, trailing)) = parsed {
        let exact = trailing.is_empty();
        plain.zeroize();
        if !exact {
            return Err(Error::IntegrityMismatch);
        }
        wire
    } else {
        plain.zeroize();
        return Err(Error::IntegrityMismatch);
    };
    let header = decode_wire(wire, config, expected)?;
    let payload_key = Zeroizing::new(derive_payload_key(key, opaque));
    Ok(Opened {
        header,
        header_cipher_len: prefix.cipher_len,
        nonce: prefix.nonce,
        opaque: opaque.clone(),
        payload_key,
    })
}

fn decode_wire(
    wire: WireHeader,
    config: &EncryptedConfig,
    expected: ExpectedPath<'_>,
) -> Result<Header, Error> {
    if wire.version != VERSION || wire.chunk_bytes == 0 || wire.chunk_bytes > MAX_CHUNK_BYTES {
        return Err(Error::IntegrityMismatch);
    }
    if wire.size > config.max_object_size {
        return Err(Error::TooLarge);
    }
    let path = ObjectPath::parse(&wire.path).map_err(|_| Error::IntegrityMismatch)?;
    if let Some(expected_path) = expected.0
        && path != *expected_path
    {
        return Err(Error::IntegrityMismatch);
    }
    let media_type = wire
        .media_type
        .as_deref()
        .map(MediaType::try_new)
        .transpose()
        .map_err(|_| Error::IntegrityMismatch)?;
    let mut map = BTreeMap::new();
    for (key, value) in wire.metadata {
        if map.insert(key, value).is_some() {
            return Err(Error::IntegrityMismatch);
        }
    }
    let metadata = Metadata::try_new(map).map_err(|_| Error::IntegrityMismatch)?;
    Ok(Header {
        path,
        size: wire.size,
        chunk_bytes: wire.chunk_bytes,
        digest: Sha256::from_bytes(wire.digest),
        media_type,
        metadata,
    })
}

fn derive_payload_key(key: &[u8; 32], opaque: &ObjectPath) -> [u8; 32] {
    hmac_sha256(key, &[PAYLOAD_LABEL, opaque.as_str().as_bytes()])
}

fn derive_header_key(key: &[u8; 32], opaque: &ObjectPath, nonce: &[u8; NONCE_BYTES]) -> [u8; 32] {
    hmac_sha256(key, &[HEADER_LABEL, opaque.as_str().as_bytes(), nonce])
}

fn header_aad(opaque: &ObjectPath, kid: u8) -> Vec<u8> {
    let mut aad = Vec::with_capacity(64);
    aad.extend_from_slice(HEADER_LABEL);
    aad.push(VERSION);
    aad.extend_from_slice(opaque.as_str().as_bytes());
    aad.push(kid);
    aad
}

fn chunk_aad(opaque: &ObjectPath, index: u64, last_index: u64, total_size: u64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(100);
    aad.extend_from_slice(CHUNK_LABEL);
    aad.push(VERSION);
    aad.extend_from_slice(opaque.as_str().as_bytes());
    aad.extend_from_slice(&index.to_be_bytes());
    aad.push(u8::from(index == last_index));
    aad.extend_from_slice(&total_size.to_be_bytes());
    aad
}

fn chunk_nonce(base: &[u8; NONCE_BYTES], index: u64) -> [u8; NONCE_BYTES] {
    let mut nonce = *base;
    let counter = index.to_le_bytes();
    for (slot, byte) in nonce.iter_mut().skip(16).zip(counter.iter()) {
        *slot ^= *byte;
    }
    nonce
}

fn cipher_for(key: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(Key::from_slice(key))
}

const HMAC_BLOCK: usize = 64;

fn hmac_sha256(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut inner_pad = [0x36_u8; HMAC_BLOCK];
    let mut outer_pad = [0x5c_u8; HMAC_BLOCK];
    for (slot, byte) in inner_pad.iter_mut().zip(key.iter()) {
        *slot ^= *byte;
    }
    for (slot, byte) in outer_pad.iter_mut().zip(key.iter()) {
        *slot ^= *byte;
    }
    let mut inner = Sha256Hasher::new();
    inner.update(inner_pad);
    for part in parts {
        inner.update(part);
    }
    let inner_digest: [u8; 32] = inner.finalize().into();
    let mut outer = Sha256Hasher::new();
    outer.update(outer_pad);
    outer.update(inner_digest);
    let result: [u8; 32] = outer.finalize().into();
    inner_pad.zeroize();
    outer_pad.zeroize();
    result
}
