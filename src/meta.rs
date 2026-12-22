//! Metadados, identidade de conteúdo e estado observável do objeto.

use std::collections::BTreeMap;
use std::fmt;

use crate::error::Error;
use crate::path::ObjectPath;

/// Máximo de entradas de metadata no contrato.
pub const MAX_METADATA_ENTRIES: usize = 32;
/// Máximo de bytes de uma chave de metadata.
pub const MAX_METADATA_KEY_BYTES: usize = 64;
/// Máximo de bytes de um valor de metadata.
pub const MAX_METADATA_VALUE_BYTES: usize = 256;
/// Máximo de bytes somados de chaves e valores.
pub const MAX_METADATA_TOTAL_BYTES: usize = 2048;

/// ETag opaco do backend; não é sinônimo de MD5 nem de SHA-256.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Etag(Box<str>);

impl Etag {
    /// Valida um ETag não vazio, limitado e sem caracteres de controle.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para valor vazio, longo demais ou com controle.
    pub fn try_new(raw: Box<str>) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.etag.try_new", {
            if raw.is_empty() || raw.len() > 256 || raw.chars().any(char::is_control) {
                return Err(Error::ConfigInvalid);
            }
            Ok(Self(raw))
        })
    }

    /// Texto opaco do ETag.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Etag {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// SHA-256 forte do conteúdo, em bytes binários fixos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256([u8; 32]);

impl Sha256 {
    /// Constrói a partir de bytes binários já calculados.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Decodifica 64 dígitos hexadecimais minúsculos.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para tamanho ou dígito inválido.
    pub fn parse_hex(raw: &str) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.sha256.parse_hex", {
            if raw.len() != 64 {
                return Err(Error::ConfigInvalid);
            }
            decode_hex(raw).map(Self).ok_or(Error::ConfigInvalid)
        })
    }

    /// Bytes binários do digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Representação hexadecimais minúsculas de 64 caracteres.
    #[must_use]
    pub fn to_hex(&self) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::with_capacity(64);
        for byte in self.0 {
            let high = DIGITS.get(usize::from(byte >> 4)).copied().unwrap_or(b'0');
            let low = DIGITS
                .get(usize::from(byte & 0x0f))
                .copied()
                .unwrap_or(b'0');
            text.push(char::from(high));
            text.push(char::from(low));
        }
        text
    }
}

impl fmt::Display for Sha256 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte.saturating_sub(b'0')),
        b'a'..=b'f' => Some(byte.saturating_sub(b'a').saturating_add(10)),
        _ => None,
    }
}

fn decode_hex(raw: &str) -> Option<[u8; 32]> {
    let bytes = raw.as_bytes();
    let mut out = [0_u8; 32];
    for (index, slot) in out.iter_mut().enumerate() {
        let high_pos = index.saturating_mul(2);
        let low_pos = high_pos.saturating_add(1);
        let high = bytes.get(high_pos).copied().and_then(hex_value)?;
        let low = bytes.get(low_pos).copied().and_then(hex_value)?;
        *slot = high.saturating_mul(16).saturating_add(low);
    }
    Some(out)
}

/// Tipo de mídia sintaticamente válido; dica declarada, nunca autoridade de resposta HTTP.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaType(Box<str>);

impl MediaType {
    /// Valida `type/subtype` ASCII, sem parâmetros nem espaços.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para sintaxe inválida ou tamanho excessivo.
    pub fn try_new(raw: &str) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.media_type.try_new", {
            validate_media_type(raw)?;
            Ok(Self(raw.into()))
        })
    }

    /// Texto canônico do tipo de mídia.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MediaType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

fn validate_media_type(raw: &str) -> Result<(), Error> {
    if raw.is_empty() || raw.len() > 128 || !raw.is_ascii() {
        return Err(Error::ConfigInvalid);
    }
    let mut parts = raw.split('/');
    let Some(kind) = parts.next() else {
        return Err(Error::ConfigInvalid);
    };
    let Some(subtype) = parts.next() else {
        return Err(Error::ConfigInvalid);
    };
    if parts.next().is_some() || !valid_media_token(kind) || !valid_media_token(subtype) {
        return Err(Error::ConfigInvalid);
    }
    Ok(())
}

fn valid_media_token(token: &str) -> bool {
    !token.is_empty()
        && token.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

/// Mapa ordenado e limitado de metadata declarada no upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata(BTreeMap<String, String>);

impl Metadata {
    /// Valida o mapa: chaves ASCII canônicas, valores sem controle e tetos do contrato.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para chave/valor inválido ou excesso de tamanho.
    pub fn try_new(map: BTreeMap<String, String>) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.metadata.try_new", {
            validate_metadata(&map)?;
            Ok(Self(map))
        })
    }

    /// Metadata vazia, forma explícita para campos obrigatórios.
    #[must_use]
    pub const fn empty() -> Self {
        Self(BTreeMap::new())
    }

    /// Valor associado a uma chave, se existir.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// Entradas em ordem determinística.
    #[must_use]
    pub const fn entries(&self) -> &BTreeMap<String, String> {
        &self.0
    }

    /// Quantidade de entradas.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Se não há entradas.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn validate_metadata(map: &BTreeMap<String, String>) -> Result<(), Error> {
    traced_sync!(internal, "storage", "storage.metadata.validate", {
        if map.len() > MAX_METADATA_ENTRIES {
            return Err(Error::ConfigInvalid);
        }
        let mut total = 0_usize;
        for (key, value) in map {
            if !valid_metadata_key(key) || !valid_metadata_value(value) {
                return Err(Error::ConfigInvalid);
            }
            let key_len = key.len();
            let value_len = value.len();
            if key_len > MAX_METADATA_KEY_BYTES || value_len > MAX_METADATA_VALUE_BYTES {
                return Err(Error::ConfigInvalid);
            }
            let Some(next) = total
                .checked_add(key_len)
                .and_then(|sum| sum.checked_add(value_len))
            else {
                return Err(Error::ConfigInvalid);
            };
            total = next;
            if total > MAX_METADATA_TOTAL_BYTES {
                return Err(Error::ConfigInvalid);
            }
        }
        Ok(())
    })
}

fn valid_metadata_key(key: &str) -> bool {
    let Some(first) = key.as_bytes().first() else {
        return false;
    };
    if key.len() > MAX_METADATA_KEY_BYTES || !first.is_ascii_alphabetic() {
        return false;
    }
    key.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn valid_metadata_value(value: &str) -> bool {
    value.len() <= MAX_METADATA_VALUE_BYTES && !value.chars().any(char::is_control)
}

/// Instante Unix em segundos, base de expiração de URL e observação de backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnixTime(u64);

impl UnixTime {
    /// Constrói um instante Unix a partir de segundos.
    #[must_use]
    pub const fn from_unix_seconds(seconds: u64) -> Self {
        Self(seconds)
    }

    /// Segundos Unix desde a época.
    #[must_use]
    pub const fn seconds(self) -> u64 {
        self.0
    }

    /// Soma checada de segundos; `None` em overflow.
    #[must_use]
    pub const fn checked_add(self, seconds: u64) -> Option<Self> {
        match self.0.checked_add(seconds) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }
}

/// Estado observável do objeto lógico; quarentena sombreia ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectState {
    /// Objeto aguardando veredito do scanner/política.
    Quarantined,
    /// Objeto liberado para entrega.
    Ready,
}

/// Recursos declarados explicitamente por um backend; sem `Default` nem inferência.
#[allow(
    clippy::struct_excessive_bools,
    reason = "o contrato público exige um literal nomeado com três capacidades independentes"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Suporta leitura parcial por `ByteRange`.
    pub range: bool,
    /// Devolve digest forte em `BackendInfo`.
    pub digest: bool,
    /// `put` e `promote` garantem a precondição atomicamente sobre o path lógico.
    pub conditional_write: bool,
}

/// Descrição observável de um objeto em uma das áreas físicas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectInfo {
    /// Caminho lógico canônico.
    pub path: ObjectPath,
    /// ETag opaco do backend.
    pub etag: Etag,
    /// Tamanho em bytes da representação completa.
    pub size: u64,
    /// Estado lógico derivado da área física.
    pub state: ObjectState,
    /// Digest forte quando o backend observa ou o wrapper calcula.
    pub digest: Option<Sha256>,
    /// Última modificação observável, quando o mundo fornece.
    pub last_modified: Option<UnixTime>,
    /// Dica declarada de tipo de mídia; não decide headers.
    pub media_type: Option<MediaType>,
    /// Metadata validada do objeto.
    pub metadata: Metadata,
}

#[cfg(test)]
#[path = "meta.test.rs"]
mod tests;
