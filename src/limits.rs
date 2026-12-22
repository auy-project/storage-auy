//! Limites, política de URL e opções explícitas do contrato.

use std::fmt;

use commons_auy::auy_trace_result;

use crate::error::Error;
use crate::meta::{
    Etag, MAX_METADATA_ENTRIES, MAX_METADATA_KEY_BYTES, MAX_METADATA_TOTAL_BYTES,
    MAX_METADATA_VALUE_BYTES, MediaType, Metadata, Sha256,
};
use crate::path::{MAX_PATH_BYTES, ObjectPath};

/// Máximo absoluto de segundos aceito por `Ttl`.
pub const MAX_TTL_SECONDS: u64 = 31_536_000;
/// Máximo absoluto de bytes de token no contrato.
pub const MAX_TOKEN_BYTES: usize = 8192;
/// Máximo absoluto de itens em uma página de listagem.
pub const MAX_LIST_LIMIT: u16 = 1000;

/// Entrada explícita e obrigatória de limites do serviço; sem `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageLimitsInput {
    /// Tamanho máximo de objeto, finito e não-zero.
    pub max_object_size: u64,
    /// Tamanho máximo de path lógico, até [`MAX_PATH_BYTES`].
    pub max_path_bytes: usize,
    /// Quantidade máxima de entradas de metadata.
    pub max_metadata_entries: usize,
    /// Tamanho máximo de chave de metadata.
    pub max_metadata_key_bytes: usize,
    /// Tamanho máximo de valor de metadata.
    pub max_metadata_value_bytes: usize,
    /// Tamanho máximo total somado de metadata.
    pub max_metadata_total_bytes: usize,
    /// Limite máximo de listagem, de 1 a [`MAX_LIST_LIMIT`].
    pub max_list_limit: u16,
    /// Tamanho máximo de token selado, até [`MAX_TOKEN_BYTES`].
    pub max_token_bytes: usize,
    /// TTL máximo de política, de 1 a [`MAX_TTL_SECONDS`].
    pub max_ttl_seconds: u64,
}

/// Limites validados do serviço; campos privados, sem `Default` nem `from_env`.
#[allow(
    clippy::struct_field_names,
    reason = "campos espelham StorageLimitsInput e os getters públicos"
)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageLimits {
    max_object_size: u64,
    max_path_bytes: usize,
    max_metadata_entries: usize,
    max_metadata_key_bytes: usize,
    max_metadata_value_bytes: usize,
    max_metadata_total_bytes: usize,
    max_list_limit: u16,
    max_token_bytes: usize,
    max_ttl_seconds: u64,
}

impl StorageLimits {
    /// Valida todos os tetos e devolve os limites fechados.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para zero, teto acima do canônico ou campo invertido.
    pub fn new(config: StorageLimitsInput) -> Result<Self, Error> {
        traced_sync!(public, "storage", "storage.limits.new", {
            validate_limits(&config)?;
            Ok(Self {
                max_object_size: config.max_object_size,
                max_path_bytes: config.max_path_bytes,
                max_metadata_entries: config.max_metadata_entries,
                max_metadata_key_bytes: config.max_metadata_key_bytes,
                max_metadata_value_bytes: config.max_metadata_value_bytes,
                max_metadata_total_bytes: config.max_metadata_total_bytes,
                max_list_limit: config.max_list_limit,
                max_token_bytes: config.max_token_bytes,
                max_ttl_seconds: config.max_ttl_seconds,
            })
        })
    }

    /// Tamanho máximo de objeto.
    #[must_use]
    pub const fn max_object_size(&self) -> u64 {
        self.max_object_size
    }

    /// Tamanho máximo de path lógico.
    #[must_use]
    pub const fn max_path_bytes(&self) -> usize {
        self.max_path_bytes
    }

    /// Quantidade máxima de entradas de metadata.
    #[must_use]
    pub const fn max_metadata_entries(&self) -> usize {
        self.max_metadata_entries
    }

    /// Tamanho máximo de chave de metadata.
    #[must_use]
    pub const fn max_metadata_key_bytes(&self) -> usize {
        self.max_metadata_key_bytes
    }

    /// Tamanho máximo de valor de metadata.
    #[must_use]
    pub const fn max_metadata_value_bytes(&self) -> usize {
        self.max_metadata_value_bytes
    }

    /// Tamanho máximo total de metadata.
    #[must_use]
    pub const fn max_metadata_total_bytes(&self) -> usize {
        self.max_metadata_total_bytes
    }

    /// Limite máximo de listagem.
    #[must_use]
    pub const fn max_list_limit(&self) -> u16 {
        self.max_list_limit
    }

    /// Tamanho máximo de token selado.
    #[must_use]
    pub const fn max_token_bytes(&self) -> usize {
        self.max_token_bytes
    }

    /// TTL máximo de política em segundos.
    #[must_use]
    pub const fn max_ttl_seconds(&self) -> u64 {
        self.max_ttl_seconds
    }
}

fn validate_limits(config: &StorageLimitsInput) -> Result<(), Error> {
    let valid = config.max_object_size > 0
        && (1..=MAX_PATH_BYTES).contains(&config.max_path_bytes)
        && (1..=MAX_METADATA_ENTRIES).contains(&config.max_metadata_entries)
        && (1..=MAX_METADATA_KEY_BYTES).contains(&config.max_metadata_key_bytes)
        && (1..=MAX_METADATA_VALUE_BYTES).contains(&config.max_metadata_value_bytes)
        && (1..=MAX_METADATA_TOTAL_BYTES).contains(&config.max_metadata_total_bytes)
        && (1..=MAX_LIST_LIMIT).contains(&config.max_list_limit)
        && (1..=MAX_TOKEN_BYTES).contains(&config.max_token_bytes)
        && (1..=MAX_TTL_SECONDS).contains(&config.max_ttl_seconds);
    if valid {
        Ok(())
    } else {
        Err(Error::ConfigInvalid)
    }
}

/// Teto de página de listagem, validado em `1..=1000`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ListLimit(u16);

impl ListLimit {
    /// Valor máximo canônico de uma página.
    pub const MAX: u16 = MAX_LIST_LIMIT;

    /// Valida o limite de página.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para zero ou acima de [`ListLimit::MAX`].
    pub const fn try_new(value: u16) -> Result<Self, Error> {
        if value == 0 || value > Self::MAX {
            return Err(Error::ConfigInvalid);
        }
        Ok(Self(value))
    }

    /// Valor numérico do limite.
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

/// Tempo de vida em segundos, validado em `1..=MAX_TTL_SECONDS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ttl(u64);

impl Ttl {
    /// Valor máximo canônico de TTL.
    pub const MAX_SECONDS: u64 = MAX_TTL_SECONDS;

    /// Valida o TTL.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para zero ou acima de [`Ttl::MAX_SECONDS`].
    pub const fn try_new(seconds: u64) -> Result<Self, Error> {
        if seconds == 0 || seconds > Self::MAX_SECONDS {
            return Err(Error::ConfigInvalid);
        }
        Ok(Self(seconds))
    }

    /// Segundos do TTL.
    #[must_use]
    pub const fn seconds(self) -> u64 {
        self.0
    }
}

/// Base pública HTTPS validada, normalizada com barra final.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicBaseUrl(Box<str>);

impl PublicBaseUrl {
    /// Valida `https://host[:porta]/base/`, sem userinfo, query ou fragmento.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] para esquema, host, path ou tamanho inválido.
    pub fn parse(raw: &str) -> Result<Self, Error> {
        auy_trace_result!(public, "storage", "storage.public_base_url.parse", {
            validate_public_base(raw)
        })
    }

    /// Texto canônico da base, sempre terminado em `/`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PublicBaseUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

fn validate_public_base(raw: &str) -> Result<PublicBaseUrl, Error> {
    if raw.is_empty()
        || raw.len() > 2048
        || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
        || raw.contains(['?', '#', '\\', '@'])
    {
        return Err(Error::ConfigInvalid);
    }
    let Some(rest) = raw.strip_prefix("https://") else {
        return Err(Error::ConfigInvalid);
    };
    let (authority, path) = match rest.split_once('/') {
        Some((authority, path)) => (authority, path),
        None => (rest, ""),
    };
    if !valid_authority(authority) || !valid_base_path(path) {
        return Err(Error::ConfigInvalid);
    }
    let mut normalized = String::with_capacity(raw.len().saturating_add(1));
    normalized.push_str("https://");
    normalized.push_str(authority);
    normalized.push('/');
    normalized.push_str(path);
    if !normalized.ends_with('/') {
        normalized.push('/');
    }
    if normalized.len() > 2048 {
        return Err(Error::ConfigInvalid);
    }
    Ok(PublicBaseUrl(normalized.into_boxed_str()))
}

fn valid_authority(authority: &str) -> bool {
    if authority.is_empty() || authority.len() > 255 {
        return false;
    }
    if authority.contains(':') {
        let Some((host, port)) = authority.rsplit_once(':') else {
            return false;
        };
        return valid_authority(host)
            && !port.is_empty()
            && port.bytes().all(|byte| byte.is_ascii_digit());
    }
    authority
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
}

fn valid_base_path(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return true;
    }
    trimmed.split('/').all(|segment| {
        !segment.is_empty()
            && segment != "."
            && segment != ".."
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    })
}

/// Partes de entrada de `UrlPolicy`; campos nomeados obrigatórios, sem `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlPolicyParts {
    /// TTL de URLs de upload.
    pub upload_ttl: Ttl,
    /// TTL de URLs de download.
    pub download_ttl: Ttl,
    /// Teto comum de TTL.
    pub max_ttl: Ttl,
    /// Base pública HTTPS.
    pub public_base: PublicBaseUrl,
}

/// Política validada de URLs assinadas; campos privados, só `new(parts)` constrói.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlPolicy {
    upload_ttl: Ttl,
    download_ttl: Ttl,
    max_ttl: Ttl,
    public_base: PublicBaseUrl,
}

impl UrlPolicy {
    /// Valida os TTLs contra o teto e guarda a base pública.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::ConfigInvalid`] se algum TTL exceder `max_ttl` ou o teto do contrato.
    pub fn new(parts: UrlPolicyParts) -> Result<Self, Error> {
        traced_sync!(internal, "storage", "storage.urls.policy_validate", {
            if parts.upload_ttl.seconds() > parts.max_ttl.seconds()
                || parts.download_ttl.seconds() > parts.max_ttl.seconds()
                || parts.max_ttl.seconds() > Ttl::MAX_SECONDS
            {
                return Err(Error::ConfigInvalid);
            }
            Ok(Self {
                upload_ttl: parts.upload_ttl,
                download_ttl: parts.download_ttl,
                max_ttl: parts.max_ttl,
                public_base: parts.public_base,
            })
        })
    }

    /// TTL de upload.
    #[must_use]
    pub const fn upload_ttl(&self) -> Ttl {
        self.upload_ttl
    }

    /// TTL de download.
    #[must_use]
    pub const fn download_ttl(&self) -> Ttl {
        self.download_ttl
    }

    /// Teto comum de TTL.
    #[must_use]
    pub const fn max_ttl(&self) -> Ttl {
        self.max_ttl
    }

    /// Base pública validada.
    #[must_use]
    pub const fn public_base(&self) -> &PublicBaseUrl {
        &self.public_base
    }
}

/// Faixa half-open `[start, start + len)` de bytes; `len > 0` e sem overflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ByteRange {
    start: u64,
    len: u64,
    end: u64,
}

impl ByteRange {
    /// Valida a faixa, rejeitando tamanho zero e overflow de `start + len`.
    ///
    /// # Errors
    ///
    /// Devolve [`Error::InvalidRange`] quando a faixa é vazia ou transborda.
    pub const fn new(start: u64, len: u64) -> Result<Self, Error> {
        if len == 0 {
            return Err(Error::InvalidRange);
        }
        let Some(end) = start.checked_add(len) else {
            return Err(Error::InvalidRange);
        };
        Ok(Self { start, len, end })
    }

    /// Início inclusivo.
    #[must_use]
    pub const fn start(self) -> u64 {
        self.start
    }

    /// Tamanho em bytes, sempre maior que zero.
    #[must_use]
    pub const fn len(self) -> u64 {
        self.len
    }

    /// Fim exclusivo, calculado sem overflow na construção.
    #[must_use]
    pub const fn end(self) -> u64 {
        self.end
    }

    /// Faixa vazia nunca existe por construção; companion explícito de `len`.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        false
    }
}

/// Precondição única de `put`; sem flags pareadas ou `Default`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WritePrecondition {
    /// Sobrescreve explicitamente qualquer versão existente.
    Unconditional,
    /// Falha se o path já existir em quarentena ou ready.
    CreateOnly,
    /// Compara o ETag da quarentena atual.
    Match(Etag),
}

/// Opções explícitas de `Storage::put`; sem `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PutOptions {
    /// Dica de tipo de mídia; não autoriza entrega.
    pub media_type: Option<MediaType>,
    /// Metadata validada do objeto.
    pub metadata: Metadata,
    /// Teto de stream específico desta operação.
    pub max_size: Option<u64>,
    /// Precondição única de escrita.
    pub precondition: WritePrecondition,
    /// Tamanho esperado do stream, conferido no EOF.
    pub expected_size: Option<u64>,
    /// Digest forte esperado, conferido no EOF.
    pub expected_digest: Option<Sha256>,
}

/// Opções explícitas de listagem; sem `Default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListOptions {
    /// Prefixo segment-aware opcional.
    pub prefix: Option<ObjectPath>,
    /// Cursor exclusivo de início.
    pub start_after: Option<ObjectPath>,
    /// Limite validado de saída.
    pub limit: ListLimit,
}

/// Opções explícitas de leitura; sem `Default`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GetOptions {
    /// Faixa opcional; `None` lê a representação completa.
    pub range: Option<ByteRange>,
}

impl GetOptions {
    /// Leitura completa explícita.
    #[must_use]
    pub const fn full() -> Self {
        Self { range: None }
    }
}

#[cfg(test)]
#[path = "limits.test.rs"]
mod tests;
