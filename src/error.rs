//! Erro estável do contrato de armazenamento.
//!
//! O erro não carrega path, token, URL, credencial nem mensagem de backend em `Display`/`Debug`.
//! A causa de I/O continua acessível por [`std::error::Error::source`], sem ser impressa.

use std::fmt;
use std::mem::size_of;

use thiserror::Error;

/// Falha nomeada da superfície de armazenamento.
#[derive(Error)]
#[non_exhaustive]
pub enum Error {
    /// `ObjectPath` ausente, inválido ou acima do limite do contrato.
    #[error("invalid object path")]
    InvalidPath,
    /// O objeto pedido não existe na área consultada.
    #[error("object not found")]
    NotFound,
    /// A transição de estado perdeu a corrida ou o ETag observado divergiu.
    #[error("storage state conflict")]
    StateConflict,
    /// A precondição de escrita não foi satisfeita.
    #[error("storage write precondition failed")]
    PreconditionFailed,
    /// Faixa inválida, vazia ou fora do objeto.
    #[error("invalid byte range")]
    InvalidRange,
    /// Limite de bytes ou de metadados excedido.
    #[error("storage limit exceeded")]
    TooLarge,
    /// Tamanho ou digest declarado divergiu do conteúdo recebido.
    #[error("storage integrity mismatch")]
    IntegrityMismatch,
    /// O backend não declara a capacidade necessária para a operação.
    #[error("storage capability unsupported")]
    UnsupportedCapability,
    /// Configuração inválida detectada no boot.
    #[error("storage configuration invalid")]
    ConfigInvalid,
    /// Falha de I/O ou de backend, com causa preservada e redigida.
    #[error("storage I/O failure")]
    Io {
        /// Causa original; o `Debug`/`Display` do erro não a imprime.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// Prazo de backend ou de sistema excedido; único erro retentável.
    #[error("storage timeout")]
    Timeout,
    /// Token ausente, malformado, adulterado ou com claims inválidos.
    #[error("storage token invalid")]
    TokenInvalid,
    /// Token expirado no instante corrente.
    #[error("storage token expired")]
    TokenExpired,
    /// Token emitido para outra operação.
    #[error("storage token operation mismatch")]
    WrongOperation,
}

impl Error {
    /// Constrói `Error::Io` preservando a causa para `source()`, sem imprimi-la.
    #[cold]
    #[inline(never)]
    #[must_use]
    pub fn io(source: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Io {
            source: Box::new(source),
        }
    }

    /// Código estável no formato `storage.*`.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidPath => "storage.invalid_path",
            Self::NotFound => "storage.not_found",
            Self::StateConflict => "storage.state_conflict",
            Self::PreconditionFailed => "storage.precondition_failed",
            Self::InvalidRange => "storage.invalid_range",
            Self::TooLarge => "storage.too_large",
            Self::IntegrityMismatch => "storage.integrity_mismatch",
            Self::UnsupportedCapability => "storage.unsupported",
            Self::ConfigInvalid => "storage.config_invalid",
            Self::Io { .. } => "storage.io",
            Self::Timeout => "storage.timeout",
            Self::TokenInvalid => "storage.token_invalid",
            Self::TokenExpired => "storage.token_expired",
            Self::WrongOperation => "storage.wrong_operation",
        }
    }

    /// Código de saída canônico para adaptadores CLI.
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::InvalidPath
            | Self::InvalidRange
            | Self::TooLarge
            | Self::TokenInvalid
            | Self::TokenExpired
            | Self::WrongOperation => 2,
            Self::NotFound => 3,
            Self::StateConflict | Self::PreconditionFailed | Self::IntegrityMismatch => 4,
            Self::Io { .. } => 5,
            Self::Timeout => 6,
            Self::UnsupportedCapability | Self::ConfigInvalid => 7,
        }
    }

    /// Se repetir a operação pode resolver; apenas `Timeout` é retentável.
    #[must_use]
    pub const fn retryable(&self) -> bool {
        matches!(self, Self::Timeout)
    }

    /// Comando estático que reproduz a área da falha.
    #[must_use]
    pub const fn reproduce(&self) -> &'static str {
        match self {
            Self::TokenInvalid | Self::TokenExpired | Self::WrongOperation => {
                "cargo test -p storage-auy --test urls"
            }
            _ => "cargo test -p storage-auy --test contract",
        }
    }

    /// Próximo passo estático, sem repetir entrada ou segredo.
    #[must_use]
    pub const fn hint(&self) -> Option<&'static str> {
        match self {
            Self::InvalidPath => Some("use ObjectPath::parse with the canonical ASCII grammar"),
            Self::NotFound => Some("check object state before retrying the operation"),
            Self::StateConflict => Some("re-read the observed ETag before promoting"),
            Self::PreconditionFailed => Some("re-read the current ETag or use CreateOnly"),
            Self::InvalidRange => Some("request a non-empty range within the object size"),
            Self::TooLarge => Some("raise the explicit limit only in the composition root"),
            Self::IntegrityMismatch => Some("verify the declared size and digest of the stream"),
            Self::UnsupportedCapability => Some("choose a backend that declares the capability"),
            Self::ConfigInvalid => Some("validate limits and policy before opening the service"),
            Self::Io { .. } => Some("inspect backend availability without logging the cause value"),
            Self::Timeout => Some("retry only idempotent operations with an explicit deadline"),
            Self::TokenInvalid => Some("request a new signed URL from the server"),
            Self::TokenExpired => Some("request a fresh signed URL from the server"),
            Self::WrongOperation => Some("use the URL with the HTTP method it was issued for"),
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let variant = match self {
            Self::InvalidPath => "InvalidPath",
            Self::NotFound => "NotFound",
            Self::StateConflict => "StateConflict",
            Self::PreconditionFailed => "PreconditionFailed",
            Self::InvalidRange => "InvalidRange",
            Self::TooLarge => "TooLarge",
            Self::IntegrityMismatch => "IntegrityMismatch",
            Self::UnsupportedCapability => "UnsupportedCapability",
            Self::ConfigInvalid => "ConfigInvalid",
            Self::Io { .. } => "Io { source: <redacted> }",
            Self::Timeout => "Timeout",
            Self::TokenInvalid => "TokenInvalid",
            Self::TokenExpired => "TokenExpired",
            Self::WrongOperation => "WrongOperation",
        };
        formatter.write_str(variant)
    }
}

// O orçamento de erro é decisão de API; baixar o limite deve quebrar `cargo check`.
const _: () = assert!(size_of::<Error>() <= 128);

#[cfg(test)]
#[path = "error.test.rs"]
mod tests;
