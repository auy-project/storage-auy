//! Porta de codec de tokens e claims seladas do contrato de URLs.

use std::fmt;

use crate::contract::{
    Error, MediaType, Metadata, ObjectPath, Sha256, UnixTime, WritePrecondition,
};

/// Operação autorizada por um token de capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenOp {
    /// Upload em quarentena.
    Put,
    /// Leitura/entrega de objeto ready.
    Read,
}

/// Precondição de upload de uma capability; não representa `Match(Etag)`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadPrecondition {
    /// Substitui explicitamente um objeto existente.
    Unconditional,
    /// Exige ausência nas duas áreas.
    CreateOnly,
}

impl From<UploadPrecondition> for WritePrecondition {
    fn from(value: UploadPrecondition) -> Self {
        match value {
            UploadPrecondition::Unconditional => Self::Unconditional,
            UploadPrecondition::CreateOnly => Self::CreateOnly,
        }
    }
}

/// Claims trocadas com o codec; a conversão para claims tipadas fica em `StorageUrls`.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenClaims {
    /// Versão do formato; a v1 usa 1.
    pub v: u8,
    /// Operação autorizada.
    pub op: TokenOp,
    /// Path lógico canônico.
    pub path: ObjectPath,
    /// Expiração Unix exclusiva.
    pub exp: UnixTime,
    /// Teto efetivo de upload; `None` em tokens de leitura.
    pub max_size: Option<u64>,
    /// Dica de mídia declarada.
    pub media_type: Option<MediaType>,
    /// Metadata declarada do upload.
    pub metadata: Option<Metadata>,
    /// Precondição de upload; leitura usa `Unconditional`.
    pub precondition: UploadPrecondition,
    /// Tamanho esperado do upload.
    pub expected_size: Option<u64>,
    /// Digest forte esperado do upload.
    pub expected_digest: Option<Sha256>,
}

impl fmt::Debug for TokenClaims {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TokenClaims")
            .field("v", &self.v)
            .field("op", &self.op)
            .field("path", &"<redacted>")
            .field("exp", &self.exp)
            .field("max_size", &self.max_size)
            .field("media_type", &self.media_type)
            .field("metadata", &"<redacted>")
            .field("precondition", &self.precondition)
            .field("expected_size", &self.expected_size)
            .field("expected_digest", &"<redacted>")
            .finish()
    }
}

/// Codec de tokens selados; o root injeta a implementação concreta.
pub trait TokenCodec: Send + Sync {
    /// Sela as claims e devolve o token textual opaco.
    fn seal(&self, claims: &TokenClaims) -> Result<String, Error>;
    /// Abre e valida o envelope, devolvendo as claims.
    fn open(&self, token: &str) -> Result<TokenClaims, Error>;
}
