//! Erro estável das extensões de digestão, cifra em repouso e exportação.
//!
//! Nenhum `Debug`, `Display` ou `hint` carrega path, nome de usuário, senha, chave, transcript,
//! stderr de ferramenta ou mensagem de backend. A causa de I/O fica em `source()`.

use std::fmt;

use crate::contract::Error as StorageError;

/// Falha nomeada da superfície `digest.*`.
#[non_exhaustive]
pub enum DigestError {
    /// Configuração ou receita inválida detectada antes de qualquer efeito.
    ConfigInvalid,
    /// Wrapper de sandbox ausente, não executável ou com hash divergente.
    SandboxUnavailable,
    /// Binário de ferramenta ausente, versão divergente ou hash divergente.
    ToolVersionMismatch,
    /// Ferramenta excedeu o prazo explícito; único erro retentável.
    ToolTimeout,
    /// Ferramenta terminou com falha sem expor stderr.
    ToolFailed,
    /// Limite de bytes, pixels, linhas, entradas, profundidade ou tempo excedido.
    LimitExceeded,
    /// A origem mudou entre o claim e a leitura/publicação.
    SourceChanged,
    /// Outro worker publicou saída divergente no mesmo path ou backend sem CAS.
    OutputConflict,
    /// Validação independente do artefato falhou.
    ValidationFailed,
    /// Provider de transcrição falhou sob política `Require`.
    TranscriptionFailed,
    /// Entrada fora da allowlist, malformada, binária ou cifrada sem política explícita.
    InputInvalid,
    /// Operação não suportada pelo formato, receita ou ferramenta configurada.
    UnsupportedInput,
    /// Falha de I/O ou de storage, com causa preservada e redigida.
    Io {
        /// Causa original; o `Display`/`Debug` não a imprime.
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

impl DigestError {
    /// Constrói `DigestError::Io` sem imprimir a causa.
    #[cold]
    #[inline(never)]
    #[must_use]
    pub fn io(source: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Io {
            source: Box::new(source),
        }
    }

    /// Código estável no formato `digest.*`.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ConfigInvalid => "digest.config_invalid",
            Self::SandboxUnavailable => "digest.sandbox_unavailable",
            Self::ToolVersionMismatch => "digest.tool_version_mismatch",
            Self::ToolTimeout => "digest.tool_timeout",
            Self::ToolFailed => "digest.tool_failed",
            Self::LimitExceeded => "digest.limit_exceeded",
            Self::SourceChanged => "digest.source_changed",
            Self::OutputConflict => "digest.output_conflict",
            Self::ValidationFailed => "digest.validation_failed",
            Self::TranscriptionFailed => "digest.transcription_failed",
            Self::InputInvalid => "digest.input_invalid",
            Self::UnsupportedInput => "digest.unsupported",
            Self::Io { .. } => "digest.io",
        }
    }

    /// Código de saída canônico para adaptadores CLI.
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::ConfigInvalid | Self::InputInvalid | Self::UnsupportedInput => 2,
            Self::SandboxUnavailable | Self::ToolVersionMismatch => 7,
            Self::ToolTimeout => 6,
            Self::SourceChanged | Self::OutputConflict | Self::ValidationFailed => 4,
            Self::ToolFailed
            | Self::LimitExceeded
            | Self::TranscriptionFailed
            | Self::Io { .. } => 5,
        }
    }

    /// Se repetir pode resolver; apenas `ToolTimeout` é retentável.
    #[must_use]
    pub const fn retryable(&self) -> bool {
        matches!(self, Self::ToolTimeout)
    }

    /// Comando estático que reproduz a área da falha.
    #[must_use]
    pub const fn reproduce(&self) -> &'static str {
        match self {
            Self::ValidationFailed => {
                "cargo test -p storage-auy --features digest-pdf --test digest_pdf"
            }
            Self::TranscriptionFailed => {
                "cargo test -p storage-auy --features digest-audio,digest-ai-transcribe --test digest_audio"
            }
            _ => "cargo test -p storage-auy --features digest --test digest",
        }
    }

    /// Próximo passo estático, sem repetir valor sensível.
    #[must_use]
    pub const fn hint(&self) -> Option<&'static str> {
        match self {
            Self::ConfigInvalid => Some("construct config, limits and recipes explicitly"),
            Self::SandboxUnavailable => Some("configure an absolute, hashed sandbox wrapper"),
            Self::ToolVersionMismatch => Some("pin binary path, version and SHA-256 in ToolConfig"),
            Self::ToolTimeout => Some("retry only replayable jobs with an explicit deadline"),
            Self::ToolFailed => Some("inspect tool availability without logging stderr or paths"),
            Self::LimitExceeded => Some("raise the explicit limit only in the composition root"),
            Self::SourceChanged => Some("re-read the source and enqueue a new claimed job"),
            Self::OutputConflict => {
                Some("keep the existing output and re-plan from the new source")
            }
            Self::ValidationFailed => Some("keep the artifact quarantined and mark it unverified"),
            Self::TranscriptionFailed => Some("use BestEffort explicitly or fix the provider"),
            Self::InputInvalid => Some("normalize the input to the recipe allowlist"),
            Self::UnsupportedInput => Some("choose a recipe and configured tool for this input"),
            Self::Io { .. } => Some("inspect storage/workspace availability without logging paths"),
        }
    }

    pub(crate) fn from_storage(error: StorageError) -> Self {
        match error {
            StorageError::Timeout => Self::ToolTimeout,
            StorageError::PreconditionFailed | StorageError::StateConflict => Self::OutputConflict,
            StorageError::UnsupportedCapability => Self::UnsupportedInput,
            StorageError::TooLarge => Self::LimitExceeded,
            StorageError::InvalidPath
            | StorageError::InvalidRange
            | StorageError::ConfigInvalid
            | StorageError::TokenInvalid
            | StorageError::TokenExpired
            | StorageError::WrongOperation => Self::ConfigInvalid,
            StorageError::NotFound => Self::InputInvalid,
            StorageError::IntegrityMismatch => Self::SourceChanged,
            StorageError::Io { .. } => Self::Io {
                source: Box::new(error),
            },
        }
    }
}

impl fmt::Debug for DigestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::ConfigInvalid => "ConfigInvalid",
            Self::SandboxUnavailable => "SandboxUnavailable",
            Self::ToolVersionMismatch => "ToolVersionMismatch",
            Self::ToolTimeout => "ToolTimeout",
            Self::ToolFailed => "ToolFailed",
            Self::LimitExceeded => "LimitExceeded",
            Self::SourceChanged => "SourceChanged",
            Self::OutputConflict => "OutputConflict",
            Self::ValidationFailed => "ValidationFailed",
            Self::TranscriptionFailed => "TranscriptionFailed",
            Self::InputInvalid => "InputInvalid",
            Self::UnsupportedInput => "UnsupportedInput",
            Self::Io { .. } => "Io { source: <redacted> }",
        };
        formatter.write_str(name)
    }
}

impl fmt::Display for DigestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl std::error::Error for DigestError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source } => Some(source.as_ref()),
            _ => None,
        }
    }
}

impl From<DigestError> for StorageError {
    fn from(error: DigestError) -> Self {
        match error {
            DigestError::ToolTimeout => Self::Timeout,
            DigestError::LimitExceeded => Self::TooLarge,
            DigestError::OutputConflict => Self::StateConflict,
            DigestError::ConfigInvalid => Self::ConfigInvalid,
            other => Self::io(other),
        }
    }
}
